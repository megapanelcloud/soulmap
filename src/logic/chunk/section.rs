//! One cube of 16 blocks of a chunk.

use super::*;

/// Values of a section's cells: one for all, or indices into a palette.
#[derive(Debug)]
pub(super) struct Cells<T> {
    pub(super) palette: Vec<T>,
    /// Empty when every cell has the first value.
    pub(super) indices: Vec<u16>,
}

impl<T> Cells<T> {
    pub(super) fn get(&self, i: usize) -> Option<&T> {
        let index = self.indices.get(i).copied().unwrap_or(0);
        self.palette.get(usize::from(index))
    }

    pub(super) fn uniform(&self) -> Option<&T> {
        if self.indices.is_empty() {
            self.palette.first()
        } else {
            None
        }
    }

    /// Reads `{palette, data}`; `sizes` are the cell counts the data may have.
    pub(super) fn read(
        tag: &Tag,
        sizes: &[usize],
        min_bits: u32,
        hash: &mut Hasher,
        entry: impl Fn(&Tag, &mut Hasher) -> Option<T>,
    ) -> Option<Cells<T>> {
        let compound = tag.as_compound()?;
        let Some(Tag::List(list)) = compound.get("palette") else {
            return None;
        };
        let palette: Vec<T> = list
            .0
            .iter()
            .map(|t| entry(t, hash))
            .collect::<Option<_>>()?;
        if palette.len() <= 1 {
            return Some(Cells {
                palette,
                indices: Vec::new(),
            });
        }
        let Some(Tag::LongArray(data)) = compound.get("data") else {
            return None;
        };
        for &long in data {
            hash.write(long.cast_unsigned());
        }
        let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(min_bits);
        let per_long = 64 / bits as usize;
        let &cells = sizes
            .iter()
            .find(|&&cells| data.len() >= cells.div_ceil(per_long))?;
        let mask = (1u64 << bits) - 1;
        let mut indices = Vec::with_capacity(cells);
        'longs: for &long in data {
            let mut long = long.cast_unsigned();
            for _ in 0..per_long {
                if indices.len() == cells {
                    break 'longs;
                }
                let index = (long & mask) as usize;
                indices.push(if index < palette.len() {
                    index as u16
                } else {
                    0
                });
                long >>= bits;
            }
        }
        Some(Cells { palette, indices })
    }
}

/// Light levels of a section.
#[derive(Debug)]
pub(super) enum Light {
    Uniform(u8),
    Nibbles(Vec<i8>),
}

impl Light {
    pub(super) fn read(tag: Option<&Tag>, missing: u8, hash: &mut Hasher) -> Light {
        match tag {
            Some(Tag::ByteArray(bytes)) if bytes.len() == VOLUME / 2 => {
                for part in bytes.as_chunks::<8>().0 {
                    let part: [u8; 8] = std::array::from_fn(|i| part[i].cast_unsigned());
                    hash.write(u64::from_le_bytes(part));
                }
                Light::Nibbles(bytes.clone())
            }
            _ => {
                hash.write(u64::from(missing));
                Light::Uniform(missing)
            }
        }
    }

    /// Makes a cell at least this bright.
    pub(super) fn raise(&mut self, i: usize, level: u8) {
        if self.get(i) >= level {
            return;
        }
        if let Light::Uniform(all) = *self {
            *self = Light::Nibbles(vec![(all | all << 4).cast_signed(); VOLUME / 2]);
        }
        if let Light::Nibbles(bytes) = self
            && let Some(byte) = bytes.get_mut(i / 2)
        {
            let shift = if i.is_multiple_of(2) { 0 } else { 4 };
            let kept = byte.cast_unsigned() & !(15 << shift);
            *byte = (kept | level << shift).cast_signed();
        }
    }

    pub(super) fn get(&self, i: usize) -> u8 {
        match self {
            Light::Uniform(level) => *level,
            Light::Nibbles(bytes) => {
                let byte = bytes.get(i / 2).map_or(0, |b| b.cast_unsigned());
                if i.is_multiple_of(2) {
                    byte & 15
                } else {
                    byte >> 4
                }
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct Section {
    pub(super) blocks: Cells<Arc<BlockInfo>>,
    pub(super) biomes: Cells<Arc<Biome>>,
    pub(super) sky: Light,
    pub(super) block: Light,
}

impl Section {
    pub(super) fn read(
        section: Option<&Compound>,
        resources: &Resources,
        missing_sky: u8,
        hash: &mut Hasher,
    ) -> Result<Section, Skip> {
        let get = |name: &str| section.and_then(|s| s.get(name));
        let blocks = match get("block_states") {
            Some(tag) => Cells::read(tag, &[VOLUME], 4, hash, |tag, hash| {
                let state = palette_block(tag, resources)?;
                hash.write_str(&state.id);
                for (name, value) in &state.properties {
                    hash.write_str(name);
                    hash.write_str(value);
                }
                Some(resources.block(&state))
            })
            .ok_or(Skip::Broken)?,
            None => {
                hash.write(0);
                Cells {
                    palette: vec![resources.air.clone()],
                    indices: Vec::new(),
                }
            }
        };
        let biomes = match get("biomes") {
            Some(tag) => Cells::read(tag, &[VOLUME, BIOME_CELLS], 1, hash, |tag, hash| {
                let name = tag.as_str()?;
                hash.write_str(name);
                Some(resources.biome(name))
            })
            .ok_or(Skip::Broken)?,
            None => Cells {
                palette: vec![resources.biome("minecraft:plains")],
                indices: Vec::new(),
            },
        };
        Ok(Section {
            blocks,
            biomes,
            sky: Light::read(get("SkyLight"), missing_sky, hash),
            block: Light::read(get("BlockLight"), 0, hash),
        })
    }
}

/// A palette entry: the name of a block in its default state (since 26.1), a compound with one
/// empty key around it in mixed lists, `{id, properties}`, or before 26.1 `{Name, Properties}`.
pub(super) fn palette_block(tag: &Tag, resources: &Resources) -> Option<BlockState> {
    let compound = match tag {
        Tag::String(name) => return Some(resources.default_state(name)),
        Tag::Compound(compound) => compound,
        _ => return None,
    };
    if let Some(name) = compound.get("").and_then(Tag::as_str) {
        return Some(resources.default_state(name));
    }
    let (name, named_alone) = match (compound.get("id"), compound.get("Name")) {
        (Some(id), _) => (id.as_str()?, true),
        (None, Some(name)) => (name.as_str()?, false),
        (None, None) => return None,
    };
    let properties = compound
        .get("properties")
        .or_else(|| compound.get("Properties"));
    match properties.and_then(Tag::as_compound) {
        Some(properties) => {
            let properties = properties
                .iter()
                .filter_map(|(name, value)| Some((name.to_owned(), value.as_str()?.to_owned())))
                .collect();
            Some(BlockState::new(name, properties))
        }
        None if named_alone => Some(resources.default_state(name)),
        None => Some(BlockState::new(name, Vec::new())),
    }
}
