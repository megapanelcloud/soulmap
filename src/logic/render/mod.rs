//! Drawing tiles: from decoded chunks to faces and to the colours of the far view.

mod block;
mod liquid;
pub mod mask;
pub mod mesh;

use std::sync::Arc;

use crate::logic::chunk::{Block, Chunk};
use crate::logic::color::Color;
use crate::logic::grid::{Cell, JOB_CHUNKS, TILE, tile_origin};
use crate::logic::resources::biome::Biome;
use crate::logic::resources::{BlockInfo, Resources, Tint};
use mask::Mask;
use mesh::Mesh;

/// What a map's config says about drawing.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Light every block gets, 0 to 1.
    pub ambient_light: f32,
    /// Below this height faces without sky light are left out.
    pub remove_caves_below_y: i32,
    /// Only faces this far below the sea floor count as caves.
    pub cave_detection_ocean_floor: i32,
    /// Lit caves stay.
    pub cave_detection_uses_block_light: bool,
    /// Which blocks are drawn.
    pub mask: Mask,
    /// Draws the cut at the mask's edge as if there was air behind it.
    pub render_edges: bool,
    /// The sky light of that air.
    pub edge_light: u8,
    /// Whether the dimension has sky light.
    pub has_skylight: bool,
    /// Only what is seen from straight above.
    pub top_only: bool,
}

/// The chunks a job reads.
#[derive(Debug)]
pub struct Area<'a> {
    /// The lowest chunk.
    origin: Cell,
    /// [`JOB_CHUNKS`]² chunks, by x, then z.
    chunks: Vec<Option<Arc<Chunk>>>,
    resources: &'a Resources,
    settings: &'a Settings,
}

/// A column of a tile, for the far view.
#[derive(Clone, Copy, Debug)]
pub struct Column {
    /// Its colour from above.
    pub color: Color,
    /// The height of its highest visible block.
    pub height: i32,
    /// The block light that is seen.
    pub light: u8,
}

/// A drawn tile.
#[derive(Debug)]
pub struct Tile {
    /// Its faces.
    pub mesh: Mesh,
    /// Its columns, by z, then x.
    pub columns: Vec<Column>,
}

impl<'a> Area<'a> {
    /// The chunks from `origin`, by x, then z; `None` for missing ones.
    pub fn new(
        origin: Cell,
        chunks: Vec<Option<Arc<Chunk>>>,
        resources: &'a Resources,
        settings: &'a Settings,
    ) -> Area<'a> {
        Area {
            origin,
            chunks,
            resources,
            settings,
        }
    }

    fn chunk(&self, x: i32, z: i32) -> Option<&Chunk> {
        let (dx, dz) = ((x >> 4) - self.origin.x, (z >> 4) - self.origin.z);
        if !(0..JOB_CHUNKS).contains(&dx) || !(0..JOB_CHUNKS).contains(&dz) {
            return None;
        }
        self.chunks.get((dx * JOB_CHUNKS + dz) as usize)?.as_deref()
    }

    /// The block at a position, as the map shows it.
    fn block(&self, x: i32, y: i32, z: i32) -> Block<'_> {
        let air = &self.resources.air;
        let block = self.chunk(x, z).map(|chunk| {
            chunk.block(x, y, z).unwrap_or(Block {
                info: air,
                // Above the chunk is the sky, below it nothing.
                sky: if y > chunk.max_y() && self.settings.has_skylight {
                    15
                } else {
                    0
                },
                light: 0,
            })
        });
        let block = block.unwrap_or(Block {
            info: air,
            sky: 0,
            light: 0,
        });
        if self.settings.render_edges && !self.settings.mask.shows(x, y, z) {
            let sky = if self.settings.has_skylight {
                self.settings.edge_light
            } else {
                0
            };
            return Block {
                info: air,
                sky,
                light: block.light,
            };
        }
        block
    }

    fn biome(&self, x: i32, y: i32, z: i32) -> Option<&Arc<Biome>> {
        self.chunk(x, z)?.biome(x, y, z)
    }

    /// The colour a block's tinted faces have at a position.
    fn tint(&self, info: &BlockInfo, x: i32, y: i32, z: i32) -> Color {
        let color = |biome: &Biome, x: i32, z: i32| match &info.tint {
            Tint::Fixed(color) => *color,
            Tint::Water => biome.water,
            Tint::Grass => biome.grass_at(x, z, &self.resources.noise),
            Tint::Foliage => biome.foliage,
            Tint::DryFoliage => biome.dry_foliage,
            Tint::Map(map) => map
                .color(biome.temperature, biome.downfall)
                .unwrap_or(Color::WHITE),
        };
        if let Tint::Fixed(color) = info.tint {
            return color;
        }
        // Colours blend into the next biome: the average of 5×3×5 blocks. Most of the world is
        // far from a border, where every one of them has the same colour.
        let corners = [
            (x - 2, z - 2),
            (x + 2, z - 2),
            (x - 2, z + 2),
            (x + 2, z + 2),
        ];
        let mut same: Option<&Arc<Biome>> = None;
        let uniform = [y - 1, y + 1].iter().all(|&y| {
            corners.iter().all(|&(x, z)| {
                let found = self.chunk(x, z).and_then(|chunk| chunk.uniform_biome(y));
                let equal = found.is_some_and(|b| same.is_none_or(|s| Arc::ptr_eq(s, b)));
                same = same.or(found);
                equal
            })
        });
        if let (true, Some(biome)) = (uniform, same)
            && (biome.modifier == crate::logic::resources::biome::GrassModifier::None
                || !matches!(info.tint, Tint::Grass))
        {
            return color(biome, x, z).flatten();
        }
        let mut sum = Color::NONE;
        for dy in -1..=1 {
            for dx in -2..=2 {
                for dz in -2..=2 {
                    if let Some(biome) = self.biome(x + dx, y + dy, z + dz) {
                        sum = sum.plus(color(biome, x + dx, z + dz));
                    }
                }
            }
        }
        if sum.a > 0.0 {
            sum.flatten()
        } else {
            Color::WHITE
        }
    }

    /// Whether faces without light are left out at a position.
    fn is_cave(&self, chunk: &Chunk, x: i32, y: i32, z: i32) -> bool {
        y < self.settings.remove_caves_below_y
            && chunk.ocean_floor(x, z).is_none_or(|floor| {
                y < floor.saturating_add(self.settings.cave_detection_ocean_floor)
            })
    }

    /// Draws a tile.
    pub fn render(&self, tile: Cell) -> Tile {
        let (x0, z0) = tile_origin(tile);
        let mut out = Tile {
            mesh: Mesh::default(),
            columns: Vec::with_capacity((TILE * TILE) as usize),
        };
        for z in z0..z0 + TILE {
            for x in x0..x0 + TILE {
                let column = self.render_column(x, z, (x0, z0), &mut out.mesh);
                out.columns.push(column);
            }
        }
        out
    }

    /// Draws a column from the top down, so its colour is known where nothing below shows.
    fn render_column(&self, x: i32, z: i32, tile: (i32, i32), mesh: &mut Mesh) -> Column {
        let mut column = Column {
            color: Color::NONE,
            height: 0,
            light: 0,
        };
        let Some(chunk) = self.chunk(x, z) else {
            return column;
        };
        let mut light = 0f32;
        let mut top = None;
        let mut y = chunk.max_y();
        while y >= chunk.min_y {
            if chunk.is_empty_section(y) {
                y = (y & !15) - 1;
                continue;
            }
            if self.settings.mask.shows(x, y, z) {
                let block = self.block(x, y, z);
                let offset = [(x - tile.0) as f32, y as f32, (z - tile.1) as f32];
                let color = self.render_block(chunk, block, [x, y, z], offset, mesh);
                light = light.max(f32::from(block.light) * (1.0 - column.color.a));
                if color.a > 0.0 {
                    top = top.or(Some(y));
                    column.color = color.overlay(column.color);
                }
                if self.settings.top_only && color.a > 0.999 && block.info.props.culling {
                    break;
                }
            }
            y -= 1;
        }
        column.height = top.unwrap_or(0);
        column.light = light as u8;
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::chunk::ChunkRules;
    use crate::logic::chunk::tests::{encode, test_chunk};
    use crate::logic::grid::{cells, job_chunk_origin, job_of_tile};
    use crate::logic::resources::tests::test_resources;

    fn settings() -> Settings {
        Settings {
            ambient_light: 0.0,
            remove_caves_below_y: -10_000,
            cave_detection_ocean_floor: 10_000,
            cave_detection_uses_block_light: false,
            mask: Mask::default(),
            render_edges: true,
            edge_light: 8,
            has_skylight: true,
            top_only: false,
        }
    }

    /// Draws tile 0 of a world where every chunk is the same.
    fn render(settings: &Settings, block: impl Fn(i32, i32, i32) -> &'static str) -> Tile {
        let resources = test_resources();
        let rules = ChunkRules {
            has_skylight: true,
            ..ChunkRules::default()
        };
        let nbt = encode(&test_chunk(block));
        let chunk = Arc::new(Chunk::decode(&nbt, &resources, rules).unwrap());
        let origin = job_chunk_origin(job_of_tile(Cell::new(0, 0)));
        let chunks = vec![Some(chunk); (JOB_CHUNKS * JOB_CHUNKS) as usize];
        Area::new(origin, chunks, &resources, settings).render(Cell::new(0, 0))
    }

    fn column(tile: &Tile, x: i32, z: i32) -> Column {
        tile.columns[((z - 2) * TILE + x - 2) as usize]
    }

    #[test]
    fn only_faces_that_can_be_seen_are_drawn() {
        let flat = render(&settings(), |_, y, _| if y <= 9 { "stone" } else { "air" });
        // The top of 32×32 blocks and the bottom of the world.
        assert_eq!(flat.mesh.quads.len(), 2 * 32 * 32);
        let top = flat
            .mesh
            .quads
            .iter()
            .find(|q| q.positions[0][1] == 10.0)
            .unwrap();
        assert_eq!((top.sun_light, top.ao), (15, [1.0; 4]));
        let c = column(&flat, 5, 5);
        assert_eq!((c.height, c.color.straight().to_argb()), (9, 0xFF64_6464));
    }

    #[test]
    fn caves_are_removed_below_the_limit() {
        let world = |_: i32, y: i32, _: i32| if y == 5 || y > 9 { "air" } else { "stone" };
        assert_eq!(render(&settings(), world).mesh.quads.len(), 4 * 32 * 32);
        let caves = Settings {
            remove_caves_below_y: 55,
            ..settings()
        };
        assert_eq!(render(&caves, world).mesh.quads.len(), 32 * 32);
    }

    #[test]
    fn corners_are_darkened_by_blocks_beside_them() {
        let tile = render(&settings(), |x, y, z| match (x, y, z) {
            (_, 0, _) | (5, 1, 5) => "stone",
            // An inner corner: walls to the east and south of block (10, 10).
            (11, 1, 10 | 11) | (10, 1, 11) => "stone",
            _ => "air",
        });
        let floor = |x: f32, z: f32| {
            let found = tile.mesh.quads.iter().find(|q| {
                q.positions.iter().all(|p| p[1] == 1.0)
                    && q.positions.iter().any(|p| (p[0], p[2]) == (x, z))
                    && q.positions
                        .iter()
                        .any(|p| (p[0], p[2]) == (x + 1.0, z + 1.0))
            });
            found.unwrap().ao
        };
        // Block (4, 5) lies west of the pillar at (5, 5): its two eastern corners are darker.
        let mut beside = floor(4.0 - 2.0, 5.0 - 2.0).to_vec();
        beside.sort_by(f32::total_cmp);
        assert_eq!(beside, [0.75, 0.75, 1.0, 1.0]);
        let darkest = floor(10.0 - 2.0, 10.0 - 2.0)
            .into_iter()
            .fold(1.0, f32::min);
        assert_eq!(darkest, 0.25);
        assert_eq!(floor(8.0 - 2.0, 5.0 - 2.0), [1.0; 4]);
    }

    #[test]
    fn glass_shows_what_is_below_it() {
        let tile = render(&settings(), |_, y, _| match y {
            0 => "stone",
            3 => "glass",
            _ => "air",
        });
        let c = column(&tile, 2, 2);
        let mixed = c.color.straight();
        // A fifth of the glass's colour over the stone, which gets no light below the glass here.
        assert_eq!(c.height, 3);
        assert!((mixed.a - 1.0).abs() < 1e-5 && (mixed.r - 0.2 * 200.0 / 255.0).abs() < 1e-3);
        // Glass hides its faces to other glass: only top and bottom are left.
        let glass = tile
            .mesh
            .quads
            .iter()
            .filter(|q| q.positions.iter().all(|p| p[1] >= 3.0));
        assert_eq!(glass.count(), 2 * 32 * 32);
    }

    #[test]
    fn grass_has_the_colour_of_its_biome() {
        let tile = render(
            &settings(),
            |_, y, _| if y == 0 { "grass_block" } else { "air" },
        );
        assert_eq!(tile.mesh.quads[0].color, [0.0, 1.0, 0.0]);
        assert_eq!(column(&tile, 9, 9).color.straight().to_argb(), 0xFF00_6400);
    }

    #[test]
    fn water_surfaces_lie_lower_and_have_no_inner_faces() {
        let tile = render(&settings(), |_, y, _| match y {
            0 => "stone",
            1..=3 => "water[level=0]",
            _ => "air",
        });
        let water: Vec<_> = tile
            .mesh
            .quads
            .iter()
            .filter(|q| q.positions[0][1] > 1.0)
            .collect();
        assert_eq!(water.len(), 32 * 32);
        assert!((water[0].positions[0][1] - (3.0 + (14.0 - 0.016) / 16.0)).abs() < 1e-5);
        assert_eq!(water[0].color, [0.0, 0.0, 1.0]);
        assert_eq!(column(&tile, 2, 2).height, 3);
    }

    #[test]
    fn plants_in_water_are_drawn_with_the_water() {
        let tile = render(&settings(), |_, y, _| match y {
            0 => "stone",
            1 => "kelp",
            2 => "water[level=0]",
            _ => "air",
        });
        // One face of the plant per block; the water around it joins the water above.
        let plants = tile
            .mesh
            .quads
            .iter()
            .filter(|q| q.positions[2][1] == 2.0)
            .count();
        assert_eq!(plants, 32 * 32);
        let surface = tile
            .mesh
            .quads
            .iter()
            .filter(|q| q.positions.iter().all(|p| p[1] > 2.5));
        assert_eq!(surface.count(), 32 * 32);
    }

    #[test]
    fn flowing_water_slopes() {
        let tile = render(&settings(), |x, y, _| match (x, y) {
            (_, 0) => "stone",
            (4, 1) => "water[level=0]",
            (5, 1) => "water[level=4]",
            _ => "air",
        });
        let slope = tile.mesh.quads.iter().find(|q| {
            q.positions
                .iter()
                .all(|p| p[1] > 1.0 && (3.0..=4.0).contains(&p[0]))
                && q.positions.iter().any(|p| p[0] == 3.0)
                && q.positions.iter().any(|p| p[0] == 4.0)
        });
        let heights = slope.unwrap().positions.map(|p| (p[0], p[1]));
        let at = |x: f32| heights.iter().find(|(px, _)| *px == x).unwrap().1;
        assert!(at(3.0) > at(4.0), "{heights:?}");
    }

    #[test]
    fn a_mask_cuts_the_world_and_lights_the_cut() {
        let layer = mask::MaskEntry {
            max_x: Some(9),
            max_y: Some(5),
            ..Default::default()
        };
        let settings = Settings {
            mask: Mask::new(vec![layer]),
            ..settings()
        };
        let tile = render(&settings, |_, _, _| "stone");
        // Blocks 2 to 9 by 32: tops at the cut and the bottom of the world, and a side.
        assert_eq!(tile.mesh.quads.len(), 2 * 8 * 32 + 6 * 32);
        assert!(
            tile.mesh
                .quads
                .iter()
                .all(|q| q.positions[0][1] == 0.0 || q.sun_light == 8 || q.positions[0][1] < 6.0)
        );
        assert_eq!(column(&tile, 9, 2).height, 5);
        assert_eq!(column(&tile, 10, 2).color, Color::NONE);
    }

    #[test]
    fn maps_for_the_flat_view_only_have_tops() {
        let flat = Settings {
            top_only: true,
            ..settings()
        };
        let tile = render(&flat, |x, y, _| if y < 4 + x { "stone" } else { "air" });
        assert!(
            tile.mesh
                .quads
                .iter()
                .all(|q| q.positions.iter().all(|p| p[1] == q.positions[0][1]))
        );
        assert_eq!(tile.mesh.quads.len(), 32 * 32);
    }

    #[test]
    fn light_of_lamps_is_seen_from_far() {
        let tile = render(
            &settings(),
            |_, y, _| if y == 0 { "lamp[lit=true]" } else { "air" },
        );
        assert!(tile.mesh.quads.iter().all(|q| q.block_light == 15));
    }

    #[test]
    fn missing_chunks_are_empty() {
        let resources = test_resources();
        let settings = settings();
        let none = vec![None; (JOB_CHUNKS * JOB_CHUNKS) as usize];
        let area = Area::new(Cell::new(0, 0), none, &resources, &settings);
        for tile in cells(0..=1, 0..=1) {
            let tile = area.render(tile);
            assert!(tile.mesh.quads.is_empty());
            assert!(tile.columns.iter().all(|c| c.color == Color::NONE));
        }
    }
}
