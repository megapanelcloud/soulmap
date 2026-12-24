//! Chunks as the renderer reads them: decoded from Vanilla's chunk NBT, which the server hands
//! out for any world format.

mod hasher;
mod section;
mod sky;

pub use hasher::Hasher;
use section::{Light, Section};

use std::sync::Arc;

use soulshale_nbt::{Budget, Compound, Tag};

use crate::logic::resources::biome::Biome;
use crate::logic::resources::state::BlockState;
use crate::logic::resources::{BlockInfo, Resources};

/// Blocks per section.
const VOLUME: usize = 4096;
/// Biome cells of a section before 26.4 (4×4×4); since then a biome per block.
const BIOME_CELLS: usize = 64;

/// Why a chunk is not on the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The data does not decode.
    Broken,
    /// Not generated to the end yet.
    NotFull,
    /// Its light is not computed yet.
    NoLight,
    /// Players were not there for long enough (`min-inhabited-time`).
    NotInhabited,
}

/// What a map asks of chunks.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChunkRules {
    /// The least `InhabitedTime` in ticks.
    pub min_inhabited_time: i64,
    /// Whether chunks without light are drawn fully lit.
    pub ignore_missing_light: bool,
    /// Whether the dimension has sky light.
    pub has_skylight: bool,
}

/// A decoded chunk.
#[derive(Debug)]
pub struct Chunk {
    /// The lowest block Y.
    pub min_y: i32,
    sections: Vec<Section>,
    /// The Y of the first block above the sea floor by column.
    ocean_floor: Option<Vec<i32>>,
    /// Of everything that is drawn: equal hashes give equal tiles.
    pub hash: u64,
}

/// Light and block at a position.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// The block state.
    pub info: &'a Arc<BlockInfo>,
    /// Sky light, 0 to 15.
    pub sky: u8,
    /// Block light, 0 to 15.
    pub light: u8,
}

fn cell(x: i32, y: i32, z: i32) -> usize {
    ((y & 15) << 8 | (z & 15) << 4 | (x & 15)) as usize
}

impl Chunk {
    /// Decodes a chunk (a named root, uncompressed).
    pub fn decode(nbt: &[u8], resources: &Resources, rules: ChunkRules) -> Result<Chunk, Skip> {
        let mut input = nbt;
        let root = soulshale_nbt::read::read_named(&mut input, &mut Budget::record(nbt.len()))
            .map_err(|_| Skip::Broken)?;
        // `status` since 26.1, `Status` before.
        let status = root
            .get("status")
            .or_else(|| root.get("Status"))
            .and_then(Tag::as_str);
        if status.unwrap_or("").trim_start_matches("minecraft:") != "full" {
            return Err(Skip::NotFull);
        }
        let inhabited = root.get("InhabitedTime").and_then(Tag::as_i64).unwrap_or(0);
        if inhabited < rules.min_inhabited_time {
            return Err(Skip::NotInhabited);
        }
        let Some(Tag::List(list)) = root.get("sections") else {
            return Err(Skip::Broken);
        };
        let mut found: Vec<(i32, &Compound)> = list
            .0
            .iter()
            .filter_map(|t| {
                let section = t.as_compound()?;
                Some((i32::try_from(section.get("Y")?.as_i64()?).ok()?, section))
            })
            // Sections far outside every possible world would cost memory for nothing.
            .filter(|(y, _)| (-256..256).contains(y))
            .collect();
        found.sort_by_key(|&(y, _)| y);
        let (Some(&(bottom, _)), Some(&(top, _))) = (found.first(), found.last()) else {
            return Err(Skip::Broken);
        };
        // Only set for light the server computed to the end; chunks without it hold either
        // good light (worlds from Paper) or unfinished light.
        let light_on = root.get("isLightOn").and_then(Tag::as_i64);
        let lit = light_on.is_none_or(|v| v != 0)
            && found
                .iter()
                .any(|(_, s)| s.get("SkyLight").is_some() || s.get("BlockLight").is_some());
        if !lit && !rules.ignore_missing_light && rules.has_skylight {
            return Err(Skip::NoLight);
        }

        let mut hash = Hasher::default();
        hash.write(bottom as u64);
        let mut sections = Vec::with_capacity(found.len());
        // From the top: above the highest stored light every block sees the sky.
        let mut missing_sky = if rules.has_skylight { 15 } else { 0 };
        for y in (bottom..=top).rev() {
            let section = found
                .iter()
                .find(|&&(sy, _)| sy == y)
                .map(|&(_, section)| section);
            let section = Section::read(section, resources, missing_sky, &mut hash)?;
            if matches!(section.sky, Light::Nibbles(_)) && lit {
                missing_sky = 0;
            }
            sections.push(section);
        }
        sections.reverse();
        let unfinished = light_on.is_none() && rules.has_skylight;
        if unfinished {
            sky::open(&mut sections);
        }
        hash.write(u64::from(unfinished));
        let min_y = bottom * 16;
        let height = sections.len() as i32 * 16;
        let ocean_floor = read_heightmap(&root, "OCEAN_FLOOR", min_y, height, &mut hash);
        Ok(Chunk {
            min_y,
            sections,
            ocean_floor,
            hash: hash.finish(),
        })
    }

    /// The highest block Y.
    pub fn max_y(&self) -> i32 {
        self.min_y + self.sections.len() as i32 * 16 - 1
    }

    fn section(&self, y: i32) -> Option<&Section> {
        self.sections
            .get(usize::try_from((y - self.min_y).div_euclid(16)).ok()?)
    }

    /// The block at a position (x and z of the world); `None` above and below the chunk.
    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<Block<'_>> {
        let section = self.section(y)?;
        let i = cell(x, y, z);
        Some(Block {
            info: section.blocks.get(i)?,
            sky: section.sky.get(i),
            light: section.block.get(i),
        })
    }

    /// The biome at a position; above and below the chunk the nearest one.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<&Arc<Biome>> {
        let y = y.clamp(self.min_y, self.max_y());
        let biomes = &self.section(y)?.biomes;
        let i = if biomes.indices.len() == BIOME_CELLS {
            ((y & 15) >> 2 << 4 | (z & 15) >> 2 << 2 | (x & 15) >> 2) as usize
        } else {
            cell(x, y, z)
        };
        biomes.get(i)
    }

    /// The biome of the whole section around `y`, when it has only one.
    pub fn uniform_biome(&self, y: i32) -> Option<&Arc<Biome>> {
        self.section(y.clamp(self.min_y, self.max_y()))?
            .biomes
            .uniform()
    }

    /// Whether the section around `y` has only air and no block light.
    pub fn is_empty_section(&self, y: i32) -> bool {
        self.section(y).is_some_and(|s| {
            s.blocks.uniform().is_some_and(|b| b.is_air) && matches!(s.block, Light::Uniform(0))
        })
    }

    /// The first Y above the sea floor of a column.
    pub fn ocean_floor(&self, x: i32, z: i32) -> Option<i32> {
        self.ocean_floor
            .as_ref()?
            .get(((z & 15) << 4 | (x & 15)) as usize)
            .copied()
    }
}

fn read_heightmap(
    root: &Compound,
    name: &str,
    min_y: i32,
    height: i32,
    hash: &mut Hasher,
) -> Option<Vec<i32>> {
    let Tag::LongArray(data) = root.get("Heightmaps")?.as_compound()?.get(name)? else {
        return None;
    };
    // Values from 0 to the world's height, both included; longs are not spanned.
    let bits = (0..=16).find(|&bits| {
        data.len() == 256usize.div_ceil(64 / (bits as usize).max(1)) && 1 << bits > height
    })?;
    let per_long = 64 / bits as usize;
    let mask = (1u64 << bits) - 1;
    let heights = (0..256)
        .map(|i| {
            let long = data[i / per_long].cast_unsigned();
            (long >> (i % per_long * bits as usize) & mask) as i32 + min_y
        })
        .collect();
    for &long in data {
        hash.write(long.cast_unsigned());
    }
    Some(heights)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::logic::chunk::section::palette_block;
    use crate::logic::resources::tests::test_resources;
    use soulshale_nbt::List;

    /// Packs indices as chunks store them.
    fn pack(indices: &[usize], bits: usize) -> Vec<i64> {
        indices
            .chunks(64 / bits)
            .map(|part| {
                let long = part
                    .iter()
                    .rev()
                    .fold(0u64, |long, &i| long << bits | i as u64);
                long.cast_signed()
            })
            .collect()
    }

    pub(crate) fn encode(chunk: &Compound) -> Vec<u8> {
        let mut out = Vec::new();
        soulshale_nbt::write::write_named("", chunk, &mut out).unwrap();
        out
    }

    /// The NBT of a chunk with two sections (Y 0 to 31): `block` gives the block of a position,
    /// everything from its highest block up sees the sky.
    pub(crate) fn test_chunk(block: impl Fn(i32, i32, i32) -> &'static str) -> Compound {
        let top = |x: i32, z: i32| {
            (0..32)
                .rev()
                .find(|&y| block(x, y, z) != "air")
                .unwrap_or(-1)
        };
        let sections: Vec<Tag> = (0..2)
            .map(|section: i32| {
                let mut palette: Vec<&str> = Vec::new();
                let mut indices = Vec::new();
                let mut sky = vec![0i8; 2048];
                for i in 0..4096i32 {
                    let (x, y, z) = (i & 15, section * 16 + (i >> 8), i >> 4 & 15);
                    let name = block(x, y, z);
                    let index = palette
                        .iter()
                        .position(|p| *p == name)
                        .unwrap_or(palette.len());
                    if index == palette.len() {
                        palette.push(name);
                    }
                    indices.push(index);
                    if y > top(x, z) {
                        sky[i as usize / 2] |= (15 << (i % 2 * 4)) as i8;
                    }
                }
                let palette: Vec<Tag> = palette
                    .into_iter()
                    .map(|name| {
                        let state = BlockState::parse(name).unwrap();
                        let mut properties = Compound::default();
                        for (name, value) in state.properties {
                            properties.insert(name, Tag::String(value));
                        }
                        let entry = Compound::default().with("id", Tag::String(state.id));
                        Tag::Compound(entry.with("properties", Tag::Compound(properties)))
                    })
                    .collect();
                let states = Compound::default()
                    .with("palette", Tag::List(List(palette)))
                    .with("data", Tag::LongArray(pack(&indices, 4)));
                let biomes = Compound::default().with(
                    "palette",
                    Tag::List(List(vec![Tag::String("minecraft:plains".to_owned())])),
                );
                Tag::Compound(
                    Compound::default()
                        .with("Y", Tag::Byte(section as i8))
                        .with("block_states", Tag::Compound(states))
                        .with("biomes", Tag::Compound(biomes))
                        .with("SkyLight", Tag::ByteArray(sky)),
                )
            })
            .collect();
        Compound::default()
            .with("status", Tag::String("minecraft:full".to_owned()))
            .with("isLightOn", Tag::Byte(1))
            .with("InhabitedTime", Tag::Long(100))
            .with("sections", Tag::List(List(sections)))
    }

    const RULES: ChunkRules = ChunkRules {
        min_inhabited_time: 0,
        ignore_missing_light: false,
        has_skylight: true,
    };

    #[test]
    fn blocks_light_and_biomes_are_where_the_chunk_has_them() {
        let resources = test_resources();
        let nbt = encode(&test_chunk(|x, y, z| match (x, y, z) {
            (3, 20, 5) => "lamp[lit=true]",
            (_, 0..=9, _) => "stone",
            _ => "air",
        }));
        let chunk = Chunk::decode(&nbt, &resources, RULES).unwrap();
        assert_eq!((chunk.min_y, chunk.max_y()), (0, 31));
        let id = |x, y, z| chunk.block(x, y, z).unwrap().info.state.to_string();
        assert_eq!(id(3, 20, 5), "minecraft:lamp[lit=true]");
        assert_eq!(id(16 + 3, 20, -16 + 5), "minecraft:lamp[lit=true]");
        assert_eq!(id(5, 20, 3), "minecraft:air");
        assert_eq!(id(0, 9, 0), "minecraft:stone");
        let sky = |x, y, z| chunk.block(x, y, z).unwrap().sky;
        assert_eq!(
            (sky(0, 9, 0), sky(0, 10, 0), sky(3, 15, 5), sky(3, 21, 5)),
            (0, 15, 0, 15)
        );
        assert!(chunk.block(0, 32, 0).is_none() && chunk.block(0, -1, 0).is_none());
        assert_eq!(chunk.biome(0, 500, 0).unwrap().water.to_argb(), 0xFF00_00FF);
        assert!(chunk.uniform_biome(3).is_some());
    }

    #[test]
    fn a_chunk_saved_before_its_light_was_computed_is_not_black() {
        let resources = test_resources();
        let mut chunk = test_chunk(|_, y, _| match y {
            0..=9 => "stone",
            12 => "glass",
            _ => "air",
        });
        // As the server saves it: no `isLightOn`, sky light all dark.
        chunk.remove("isLightOn");
        let Some(Tag::List(sections)) = chunk.get("sections") else {
            panic!("no sections");
        };
        let mut sections = sections.clone();
        for section in &mut sections.0 {
            let Tag::Compound(section) = section else {
                panic!("not a section");
            };
            section.insert("SkyLight", Tag::ByteArray(vec![0; 2048]));
        }
        chunk.insert("sections", Tag::List(sections));
        let decoded = Chunk::decode(&encode(&chunk), &resources, RULES).unwrap();
        let sky = |y| decoded.block(3, y, 5).unwrap().sky;
        assert_eq!(
            (sky(31), sky(13), sky(12), sky(10), sky(9)),
            (15, 15, 14, 14, 0)
        );
        // Light the server says it computed stays as it is.
        chunk.insert("isLightOn", Tag::Byte(1));
        let trusted = Chunk::decode(&encode(&chunk), &resources, RULES).unwrap();
        assert_eq!(trusted.block(3, 31, 5).unwrap().sky, 0);
        assert_ne!(trusted.hash, decoded.hash);
    }

    #[test]
    fn default_states_by_name_in_every_form() {
        let resources = test_resources();
        let state = |tag: Tag| palette_block(&tag, &resources).map(|s| s.to_string());
        let lamp = || Tag::String("minecraft:lamp".to_owned());
        let default = Some("minecraft:lamp[lit=false]".to_owned());
        assert_eq!(state(lamp()), default);
        assert_eq!(
            state(Tag::Compound(Compound::default().with("", lamp()))),
            default
        );
        assert_eq!(
            state(Tag::Compound(Compound::default().with("id", lamp()))),
            default
        );
        let old = Compound::default().with("Name", lamp());
        assert_eq!(state(Tag::Compound(old)), Some("minecraft:lamp".to_owned()));
        assert_eq!(state(Tag::Int(1)), None);
    }

    #[test]
    fn unfinished_chunks_are_skipped_with_the_reason() {
        let resources = test_resources();
        let decode = |chunk: &Compound, rules| {
            Chunk::decode(&encode(chunk), &resources, rules)
                .map(|c| c.hash)
                .err()
        };
        let chunk = test_chunk(|_, _, _| "stone");
        let mut unfinished = chunk.clone();
        unfinished.insert("status", Tag::String("minecraft:noise".to_owned()));
        assert_eq!(decode(&unfinished, RULES), Some(Skip::NotFull));
        let visited = ChunkRules {
            min_inhabited_time: 101,
            ..RULES
        };
        assert_eq!(decode(&chunk, visited), Some(Skip::NotInhabited));
        let mut dark = chunk.clone();
        dark.insert("isLightOn", Tag::Byte(0));
        assert_eq!(decode(&dark, RULES), Some(Skip::NoLight));
        assert_eq!(
            decode(
                &dark,
                ChunkRules {
                    ignore_missing_light: true,
                    ..RULES
                }
            ),
            None
        );
        assert_eq!(decode(&Compound::default(), RULES), Some(Skip::NotFull));
        assert_eq!(
            Chunk::decode(b"\x0a\x00", &resources, RULES).err(),
            Some(Skip::Broken)
        );
    }

    #[test]
    fn the_hash_changes_with_what_is_drawn_only() {
        let resources = test_resources();
        let hash = |chunk: &Compound| {
            Chunk::decode(&encode(chunk), &resources, RULES)
                .unwrap()
                .hash
        };
        let base = test_chunk(|_, y, _| if y < 4 { "stone" } else { "air" });
        let mut older = base.clone();
        older.insert("InhabitedTime", Tag::Long(5000));
        older.insert("LastUpdate", Tag::Long(77));
        assert_eq!(hash(&base), hash(&older));
        let changed = test_chunk(|x, y, z| match (x, y, z) {
            (15, 3, 15) => "glass",
            (_, 0..4, _) => "stone",
            _ => "air",
        });
        assert_ne!(hash(&base), hash(&changed));
    }

    #[test]
    fn heightmaps_unpack_with_the_bits_of_the_world_height() {
        let heights: Vec<usize> = (0..256).collect();
        let root = |bits| {
            let maps =
                Compound::default().with("OCEAN_FLOOR", Tag::LongArray(pack(&heights, bits)));
            Compound::default().with("Heightmaps", Tag::Compound(maps))
        };
        let read = |bits, height| {
            read_heightmap(
                &root(bits),
                "OCEAN_FLOOR",
                -64,
                height,
                &mut Hasher::default(),
            )
        };
        let map = read(9, 384).unwrap();
        assert_eq!((map[0], map[255]), (-64, 191));
        assert_eq!(read(4, 384), None);
    }

    #[test]
    fn biomes_come_per_block_or_per_cell() {
        let resources = test_resources();
        for (cells, side) in [(4096usize, 16usize), (64, 4)] {
            // Desert in the highest cell only.
            let indices: Vec<usize> = (0..cells).map(|i| usize::from(i == cells - 1)).collect();
            let names = ["minecraft:plains", "minecraft:desert"].map(|n| Tag::String(n.to_owned()));
            let biomes = Compound::default()
                .with("palette", Tag::List(List(names.to_vec())))
                .with("data", Tag::LongArray(pack(&indices, 1)));
            let mut chunk = test_chunk(|_, _, _| "air");
            let Some(Tag::List(sections)) = chunk.get_mut("sections") else {
                panic!()
            };
            let Tag::Compound(section) = &mut sections.0[0] else {
                panic!()
            };
            section.insert("biomes", Tag::Compound(biomes));
            let chunk = Chunk::decode(&encode(&chunk), &resources, RULES).unwrap();
            let red = |v: i32| chunk.biome(v, v, v).unwrap().water.r == 1.0;
            assert!(red(15));
            assert!(!red(15 - 16 / side as i32));
        }
    }
}
