//! Where tiles, jobs, chunks and regions lie. A hires tile covers 32×32 blocks shifted by 2
//! (BlueMap's grid); a job is a square of 4×4 tiles rendered from one set of chunks.

use std::ops::RangeInclusive;

/// Blocks per side of a hires tile.
pub const TILE: i32 = 32;
/// The block x and z where hires tile 0 starts.
pub const TILE_OFFSET: i32 = 2;
/// Tiles per side of a job.
pub const JOB_TILES: i32 = 4;
/// Blocks per side of a job.
pub const JOB: i32 = TILE * JOB_TILES;
/// Chunks per side a job reads: its blocks and 2 more to every side (colours blend that far).
pub const JOB_CHUNKS: i32 = 9;
/// Blocks per side of a region file.
pub const REGION: i32 = 512;

/// A position in some grid: chunk, tile, job or region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cell {
    /// X in cells.
    pub x: i32,
    /// Z in cells.
    pub z: i32,
}

impl Cell {
    /// A cell.
    pub const fn new(x: i32, z: i32) -> Cell {
        Cell { x, z }
    }

    /// The distance to another cell along the longer axis (rings of a square spiral).
    pub fn ring(self, other: Cell) -> i64 {
        let d = |a: i32, b: i32| (i64::from(a) - i64::from(b)).abs();
        d(self.x, other.x).max(d(self.z, other.z))
    }
}

/// Every cell of two ranges.
pub fn cells(x: RangeInclusive<i32>, z: RangeInclusive<i32>) -> impl Iterator<Item = Cell> {
    x.flat_map(move |x| z.clone().map(move |z| Cell::new(x, z)))
}

/// The tile a block is in.
pub fn tile_of_block(x: i32, z: i32) -> Cell {
    let cell = |v: i32| v.saturating_sub(TILE_OFFSET).div_euclid(TILE);
    Cell::new(cell(x), cell(z))
}

/// The job a tile is in.
pub fn job_of_tile(tile: Cell) -> Cell {
    Cell::new(tile.x.div_euclid(JOB_TILES), tile.z.div_euclid(JOB_TILES))
}

/// The lowest block of a tile.
pub fn tile_origin(tile: Cell) -> (i32, i32) {
    let origin = |v: i32| v.saturating_mul(TILE).saturating_add(TILE_OFFSET);
    (origin(tile.x), origin(tile.z))
}

/// The tiles of a job.
pub fn tiles_of_job(job: Cell) -> impl Iterator<Item = Cell> {
    let range = |v: i32| {
        let first = v.saturating_mul(JOB_TILES);
        first..=first.saturating_add(JOB_TILES - 1)
    };
    cells(range(job.x), range(job.z))
}

/// The lowest chunk a job reads; it reads [`JOB_CHUNKS`] per side.
pub fn job_chunk_origin(job: Cell) -> Cell {
    Cell::new(
        job.x.saturating_mul(JOB / 16),
        job.z.saturating_mul(JOB / 16),
    )
}

/// The jobs whose picture changes when blocks of a square change (2 blocks around it count).
fn jobs_of_blocks(min: (i32, i32), size: i32) -> impl Iterator<Item = Cell> {
    let range = move |from: i32| {
        let job = |v: i32| v.saturating_sub(TILE_OFFSET).div_euclid(JOB);
        job(from.saturating_sub(2))..=job(from.saturating_add(size + 1))
    };
    cells(range(min.0), range(min.1))
}

/// The jobs that show a chunk.
pub fn jobs_of_chunk(chunk: Cell) -> impl Iterator<Item = Cell> {
    jobs_of_blocks((chunk.x.saturating_mul(16), chunk.z.saturating_mul(16)), 16)
}

/// The jobs that show a region file's chunks.
pub fn jobs_of_region(region: Cell) -> impl Iterator<Item = Cell> {
    let min = (
        region.x.saturating_mul(REGION),
        region.z.saturating_mul(REGION),
    );
    jobs_of_blocks(min, REGION)
}

/// The region files a job reads chunks from.
pub fn regions_of_job(job: Cell) -> impl Iterator<Item = Cell> {
    let origin = job_chunk_origin(job);
    let range = |from: i32| {
        from.saturating_sub(1).div_euclid(32)..=from.saturating_add(JOB_CHUNKS).div_euclid(32)
    };
    cells(range(origin.x), range(origin.z))
}

/// The file of a cell below its folder: `x-12z3` becomes `x-1/2/z3`, so no folder gets large
/// (BlueMap's layout, which the web app asks for).
pub fn cell_path(cell: Cell) -> String {
    let name = format!("x{}z{}", cell.x, cell.z);
    let mut path = String::with_capacity(name.len() * 2);
    for c in name.chars() {
        path.push(c);
        if c.is_ascii_digit() {
            path.push('/');
        }
    }
    path.pop();
    path
}

/// The cell of a [`cell_path`] (or the same with any slashes).
pub fn parse_cell_path(path: &str) -> Option<Cell> {
    let name: String = path.chars().filter(|&c| c != '/').collect();
    let (x, z) = name.strip_prefix('x')?.split_once('z')?;
    let number = |text: &str| {
        let digits = text.strip_prefix('-').unwrap_or(text);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<i32>().ok())
            .flatten()
    };
    Some(Cell::new(number(x)?, number(z)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_start_two_blocks_in() {
        assert_eq!(tile_of_block(1, 2), Cell::new(-1, 0));
        assert_eq!(tile_of_block(33, 34), Cell::new(0, 1));
        assert_eq!(tile_origin(Cell::new(-1, 1)), (-30, 34));
    }

    #[test]
    fn a_job_reads_every_chunk_its_tiles_and_their_borders_touch() {
        for job in [Cell::new(0, 0), Cell::new(-3, 7)] {
            let chunks = job_chunk_origin(job);
            for tile in tiles_of_job(job) {
                assert_eq!(job_of_tile(tile), job);
                let (x, z) = tile_origin(tile);
                for (block, first) in [(x, chunks.x), (z, chunks.z)] {
                    assert!((block - 2).div_euclid(16) >= first);
                    assert!((block + TILE + 1).div_euclid(16) < first + JOB_CHUNKS);
                }
            }
        }
    }

    #[test]
    fn a_changed_chunk_reaches_every_tile_that_reads_it() {
        for chunk in cells(-9..=9, -9..=9) {
            let jobs: Vec<Cell> = jobs_of_chunk(chunk).collect();
            // Brute force: the tiles of the blocks of the chunk and 2 around it.
            for x in chunk.x * 16 - 2..=chunk.x * 16 + 17 {
                for z in [chunk.z * 16 - 2, chunk.z * 16 + 17] {
                    assert!(jobs.contains(&job_of_tile(tile_of_block(x, z))));
                }
            }
            assert!(jobs.len() <= 4);
        }
    }

    #[test]
    fn a_region_has_the_jobs_of_all_its_chunks() {
        let jobs: Vec<Cell> = jobs_of_region(Cell::new(-1, 0)).collect();
        assert_eq!(jobs.len(), 25);
        for chunk in cells(-32..=-1, 0..=31) {
            assert!(jobs_of_chunk(chunk).all(|job| jobs.contains(&job)));
        }
    }

    #[test]
    fn paths_split_after_every_digit() {
        assert_eq!(cell_path(Cell::new(-12, 3)), "x-1/2/z3");
        assert_eq!(cell_path(Cell::new(0, -105)), "x0/z-1/0/5");
        for cell in [
            Cell::new(0, 0),
            Cell::new(-120, 99),
            Cell::new(i32::MIN, i32::MAX),
        ] {
            assert_eq!(parse_cell_path(&cell_path(cell)), Some(cell));
        }
    }

    #[test]
    fn strange_paths_are_no_cells() {
        for path in [
            "",
            "x",
            "x1",
            "xz",
            "x1z",
            "z1x2",
            "x+1z2",
            "x1z2z3",
            "x99999999999z0",
            "x--1z0",
        ] {
            assert_eq!(parse_cell_path(path), None, "{path}");
        }
    }

    #[test]
    fn cells_at_the_end_of_the_world_do_not_overflow() {
        for v in [i32::MIN, i32::MAX] {
            assert!(jobs_of_chunk(Cell::new(v, v)).count() >= 1);
            assert!(jobs_of_region(Cell::new(v, v)).count() >= 1);
            assert!(tiles_of_job(Cell::new(v, v)).next().is_some());
        }
    }

    #[test]
    fn every_job_of_a_region_knows_the_region() {
        for region in cells(-2..=1, -2..=1) {
            for job in jobs_of_region(region) {
                assert!(
                    regions_of_job(job).any(|r| r == region),
                    "{job:?} {region:?}"
                );
            }
        }
    }
}
