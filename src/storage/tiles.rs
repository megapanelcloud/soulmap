//! What a map remembers about its tiles between runs: a hash of what each tile was drawn
//! from, and when each region file was last looked at.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::logic::grid::{Cell, cell_path};
use crate::storage::files;

/// Tiles per side of a saved block.
const SIDE: i32 = 32;
const COUNT: usize = (SIDE * SIDE) as usize;

/// The hashes of a map's tiles. 0: not on the map.
#[derive(Debug)]
pub struct TileStates {
    folder: PathBuf,
    blocks: HashMap<Cell, Block>,
}

#[derive(Debug)]
struct Block {
    hashes: Vec<u64>,
    changed: bool,
}

fn split(tile: Cell) -> (Cell, usize) {
    let block = Cell::new(tile.x.div_euclid(SIDE), tile.z.div_euclid(SIDE));
    let index = tile.z.rem_euclid(SIDE) * SIDE + tile.x.rem_euclid(SIDE);
    (block, index as usize)
}

impl TileStates {
    /// The states saved in a folder.
    pub fn new(folder: PathBuf) -> TileStates {
        TileStates {
            folder,
            blocks: HashMap::new(),
        }
    }

    fn path(&self, block: Cell) -> PathBuf {
        self.folder.join(cell_path(block) + ".tiles")
    }

    fn block(&mut self, cell: Cell) -> &mut Block {
        let path = self.path(cell);
        self.blocks.entry(cell).or_insert_with(|| {
            // A missing or damaged file only means that its tiles are drawn again.
            let hashes: Vec<u64> = std::fs::read(path)
                .unwrap_or_default()
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&bytes| u64::from_le_bytes(bytes))
                .collect();
            let hashes = if hashes.len() == COUNT {
                hashes
            } else {
                vec![0; COUNT]
            };
            Block {
                hashes,
                changed: false,
            }
        })
    }

    /// The hash a tile was drawn from.
    pub fn get(&mut self, tile: Cell) -> u64 {
        let (block, index) = split(tile);
        self.block(block).hashes[index]
    }

    /// Remembers what a tile was drawn from.
    pub fn set(&mut self, tile: Cell, hash: u64) {
        let (block, index) = split(tile);
        let block = self.block(block);
        if block.hashes[index] != hash {
            block.hashes[index] = hash;
            block.changed = true;
        }
    }

    /// Writes what changed.
    pub fn flush(&mut self) -> io::Result<()> {
        for cell in self.blocks.keys().copied().collect::<Vec<_>>() {
            let path = self.path(cell);
            let Some(block) = self.blocks.get_mut(&cell).filter(|b| b.changed) else {
                continue;
            };
            let bytes: Vec<u8> = block.hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
            files::write(&path, &bytes)?;
            block.changed = false;
        }
        // 8 KB each: only a huge render needs many at once.
        if self.blocks.len() > 512 {
            self.blocks.clear();
        }
        Ok(())
    }

    /// Forgets everything that is not saved.
    pub fn discard(&mut self) {
        self.blocks.clear();
    }
}

/// When region files were last completely on the map.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Regions {
    /// What the tiles were drawn with ([`crate::map_config::MapConfig::render_hash`]).
    pub render_hash: u64,
    /// The render mask they were drawn with; 0: everything was shown.
    #[serde(default)]
    pub mask_hash: u64,
    /// The modification time of each region file, by `x,z`.
    times: HashMap<String, u64>,
    #[serde(skip)]
    changed: bool,
    /// Set when saved tiles may show what the mask leaves out.
    #[serde(skip)]
    stale: bool,
}

fn region_key(region: Cell) -> String {
    format!("{},{}", region.x, region.z)
}

impl Regions {
    /// Reads the file; a damaged one means that everything is looked at again.
    pub fn load(path: &std::path::Path, render_hash: u64, mask_hash: u64) -> Regions {
        let saved: Option<Regions> = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let stale = mask_hash != 0 && saved.as_ref().is_none_or(|r| r.mask_hash != mask_hash);
        match saved {
            Some(saved) if saved.render_hash == render_hash && !stale => saved,
            saved => {
                // Known regions stay, so that deleted ones are noticed; none is up to date.
                let known = saved.into_iter().flat_map(|r| r.times.into_keys());
                Regions {
                    render_hash,
                    mask_hash,
                    times: known.map(|region| (region, 0)).collect(),
                    changed: true,
                    stale,
                }
            }
        }
    }

    /// Whether the mask changed and what was drawn before may show what it leaves out.
    pub fn may_show_hidden(&self) -> bool {
        self.stale
    }

    /// Whether a region file changed since it was on the map.
    pub fn is_new(&self, region: Cell, time: u64) -> bool {
        self.times.get(&region_key(region)) != Some(&time)
    }

    /// The region is on the map as of this time.
    pub fn done(&mut self, region: Cell, time: u64) {
        self.times.insert(region_key(region), time);
        self.changed = true;
    }

    /// Every region is looked at again.
    pub fn reset(&mut self) {
        self.times.clear();
        self.changed = true;
        self.stale = false;
    }

    /// The regions that were on the map but have no file any more.
    pub fn gone(&self, exist: &[(Cell, u64)]) -> Vec<Cell> {
        let known = self.times.keys().filter_map(|key| {
            let (x, z) = key.split_once(',')?;
            Some(Cell::new(x.parse().ok()?, z.parse().ok()?))
        });
        let exist: HashSet<Cell> = exist.iter().map(|&(region, _)| region).collect();
        known.filter(|region| !exist.contains(region)).collect()
    }

    /// Forgets a region.
    pub fn remove(&mut self, region: Cell) {
        self.times.remove(&region_key(region));
        self.changed = true;
    }

    /// The file's new content when it changed. Taken before the tiles are saved: a region that is
    /// done in between is written the next time, never before its tiles.
    pub fn take_changed(&mut self) -> Option<Vec<u8>> {
        std::mem::take(&mut self.changed).then(|| serde_json::to_vec(self).unwrap_or_default())
    }

    /// The content could not be written.
    pub fn keep_changed(&mut self) {
        self.changed = true;
    }
}

/// Reads the generated regions of a world from its folder: `r.<x>.<z>.vwr` (Soulshale's own
/// format) or `.mca`, with their modification times.
pub fn list_regions(folder: &std::path::Path) -> io::Result<Vec<(Cell, u64)>> {
    let entries = match std::fs::read_dir(folder) {
        // A world nobody was in has no folder yet.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(region) = name.to_str().and_then(parse_region_name) else {
            continue;
        };
        let metadata = entry.metadata()?;
        if metadata.len() == 0 {
            continue;
        }
        let time = metadata.modified()?.duration_since(std::time::UNIX_EPOCH);
        found.push((region, time.map_or(1, |t| t.as_millis() as u64)));
    }
    found.sort_unstable();
    found.dedup_by_key(|(region, _)| *region);
    Ok(found)
}

fn parse_region_name(name: &str) -> Option<Cell> {
    let rest = name.strip_prefix("r.")?;
    let rest = rest
        .strip_suffix(".vwr")
        .or_else(|| rest.strip_suffix(".mca"))?;
    let (x, z) = rest.split_once('.')?;
    let region = Cell::new(x.parse().ok()?, z.parse().ok()?);
    // The world ends at 30 million blocks.
    (region.x.abs() <= 60_000 && region.z.abs() <= 60_000).then_some(region)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::files::tests::TempDir;

    #[test]
    fn tile_states_survive_a_restart() {
        let dir = TempDir::new("states");
        let mut states = TileStates::new(dir.path().to_owned());
        let tiles = [Cell::new(0, 0), Cell::new(-1, 31), Cell::new(32, -33)];
        for (tile, hash) in tiles.into_iter().zip(1..) {
            assert_eq!(states.get(tile), 0);
            states.set(tile, hash);
        }
        states.flush().unwrap();
        states.set(tiles[0], 99);
        states.discard();
        let mut again = TileStates::new(dir.path().to_owned());
        assert_eq!(tiles.map(|tile| again.get(tile)), [1, 2, 3]);
        assert_eq!(states.get(tiles[0]), 1);
    }

    #[test]
    fn damaged_states_mean_drawing_again() {
        let dir = TempDir::new("states-damaged");
        files::write(&dir.path().join("x0/z0.tiles"), b"short").unwrap();
        assert_eq!(
            TileStates::new(dir.path().to_owned()).get(Cell::new(1, 1)),
            0
        );
    }

    #[test]
    fn regions_are_new_when_their_file_changed() {
        let dir = TempDir::new("regions");
        let path = dir.path().join("regions.json");
        let region = Cell::new(-1, 2);
        let mut regions = Regions::load(&path, 7, 0);
        assert!(regions.is_new(region, 100));
        regions.done(region, 100);
        files::write(&path, &regions.take_changed().unwrap()).unwrap();
        assert!(regions.take_changed().is_none());
        let again = Regions::load(&path, 7, 0);
        assert!(!again.is_new(region, 100) && again.is_new(region, 101));
        assert_eq!(again.gone(&[]), [region]);
        assert!(again.gone(&[(region, 1)]).is_empty());
        // Other settings: everything is looked at again, and deleted files are still noticed.
        let other = Regions::load(&path, 8, 0);
        assert!(other.is_new(region, 100) && !other.may_show_hidden());
        assert_eq!(other.gone(&[]), [region]);
        assert!(Regions::load(&path, 8, 3).may_show_hidden());
    }

    #[test]
    fn region_files_of_both_formats_are_found() {
        let dir = TempDir::new("region-files");
        for name in [
            "r.0.-1.vwr",
            "r.3.4.mca",
            "r.0.0.mcc",
            "r.x.0.vwr",
            "r.99999999.0.vwr",
            "c.1.2.vwr",
        ] {
            files::write(&dir.path().join(name), b"data").unwrap();
        }
        files::write(&dir.path().join("r.5.5.mca"), b"").unwrap();
        let found: Vec<Cell> = list_regions(dir.path())
            .unwrap()
            .into_iter()
            .map(|(r, _)| r)
            .collect();
        assert_eq!(found, [Cell::new(0, -1), Cell::new(3, 4)]);
        assert!(
            list_regions(&dir.path().join("missing"))
                .unwrap()
                .is_empty()
        );
    }
}
