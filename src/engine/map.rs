//! A map at run time: drawing its jobs and saving the tiles.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::engine::lowres::{self, Lowres};
use crate::logic::chunk::{Chunk, ChunkRules, Hasher, Skip};
use crate::logic::color::Color;
use crate::logic::grid::{
    Cell, JOB_CHUNKS, TILE, TILE_OFFSET, cell_path, cells, job_chunk_origin, tile_origin,
    tiles_of_job,
};
use crate::logic::render::{Area, Column, Settings};
use crate::logic::resources::Resources;
use crate::map_config::MapConfig;
use crate::storage::files;
use crate::storage::tiles::{Regions, TileStates};

/// Where a map's chunks come from: the server, or a test.
pub trait World: Send + Sync {
    /// The NBT of chunks, `None` for those that were never generated. Called from render
    /// threads; may wait.
    fn chunks(&self, chunks: &[Cell]) -> Result<Vec<Option<Vec<u8>>>, String>;
    /// The region files and their modification times.
    fn regions(&self) -> io::Result<Vec<(Cell, u64)>>;
}

/// A tile that has new content, for the web app: its level (0 for the near view) and cell.
pub type TileUpdate = (usize, Cell);

/// Locks; a thread that died with the lock left whole values behind (they are replaced, never
/// half changed).
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The world a map shows.
pub struct Source {
    /// Its chunks.
    pub world: Arc<dyn World>,
    /// Where the map opens unless its file says so.
    pub start: [i32; 2],
    /// Whether it has a sky.
    pub has_skylight: bool,
}

/// A map.
pub struct Map {
    /// Its id: its file's name, its folder and its part of the web address.
    pub id: String,
    /// Its file.
    pub config: MapConfig,
    /// Where it opens.
    pub start: [i32; 2],
    /// Where its chunks come from.
    pub world: Arc<dyn World>,
    settings: Settings,
    rules: ChunkRules,
    render_hash: u64,
    resources: Arc<Resources>,
    folder: PathBuf,
    lowres: Mutex<Lowres>,
    states: Mutex<TileStates>,
    /// Held while saving.
    saving: Mutex<()>,
    /// Which region files are on the map.
    pub regions: Mutex<Regions>,
    /// Whether an admin stopped its updates.
    pub frozen: AtomicBool,
    /// Tiles drawn since the start.
    pub drawn: AtomicU64,
    /// When a tile last changed, in seconds since 1970.
    pub updated: AtomicU64,
}

impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Map({})", self.id)
    }
}

/// What a job did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct JobResult {
    /// The tiles with new content.
    pub drawn: Vec<Cell>,
    /// Those of them that look different now. The others changed where nobody sees it, like in a
    /// cave.
    pub changed: Vec<Cell>,
    /// Whether a tile had more faces than fit.
    pub too_complex: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

impl Map {
    /// A map with its folder `maps/<id>` below `root`. `fingerprint` stands for the
    /// resource packs in use.
    pub fn new(
        id: &str,
        config: MapConfig,
        source: Source,
        resources: Arc<Resources>,
        fingerprint: u64,
        root: &Path,
    ) -> Map {
        let folder = root.join(id);
        let Source {
            world,
            start,
            has_skylight,
        } = source;
        let render_hash = config.render_hash(has_skylight, fingerprint);
        let regions = Regions::load(
            &folder.join("regions.json"),
            render_hash,
            config.mask_hash(),
        );
        Map {
            id: id.to_owned(),
            settings: config.settings(has_skylight),
            rules: config.rules(has_skylight),
            render_hash,
            start: config.start_pos.unwrap_or(start),
            world,
            resources,
            lowres: Mutex::new(Lowres::new(folder.join("tiles"))),
            states: Mutex::new(TileStates::new(folder.join("state"))),
            saving: Mutex::new(()),
            regions: Mutex::new(regions),
            frozen: AtomicBool::new(false),
            drawn: AtomicU64::new(0),
            updated: AtomicU64::new(0),
            folder,
            config,
        }
    }

    /// The folder with its tiles.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The file of a near tile.
    pub fn hires_path(&self, tile: Cell) -> PathBuf {
        self.folder
            .join("tiles/0")
            .join(cell_path(tile) + ".prbm.gz")
    }

    /// Whether nothing of a job is inside the mask.
    pub fn hides_job(&self, job: Cell) -> bool {
        tiles_of_job(job).all(|tile| self.hides_tile(tile))
    }

    fn hides_tile(&self, tile: Cell) -> bool {
        let (x, z) = tile_origin(tile);
        self.settings
            .mask
            .hides_area((x, z), (x + TILE - 1, z + TILE - 1))
    }

    /// Draws the tiles of a job whose chunks changed (`force`: all of them).
    pub fn render_job(&self, job: Cell, force: bool) -> Result<JobResult, String> {
        let origin = job_chunk_origin(job);
        let last = JOB_CHUNKS - 1;
        let wanted: Vec<Cell> =
            cells(origin.x..=origin.x + last, origin.z..=origin.z + last).collect();
        let nbt = self.world.chunks(&wanted)?;
        let chunks: Vec<Option<Arc<Chunk>>> = nbt
            .into_iter()
            .map(|nbt| {
                let chunk = Chunk::decode(&nbt?, &self.resources, self.rules);
                match chunk {
                    Ok(chunk) => Some(Arc::new(chunk)),
                    Err(Skip::Broken | Skip::NotFull | Skip::NoLight | Skip::NotInhabited) => None,
                }
            })
            .collect();

        let mut result = JobResult::default();
        let area = Area::new(origin, chunks.clone(), &self.resources, &self.settings);
        for tile in tiles_of_job(job) {
            let hash = self.tile_hash(tile, origin, &chunks);
            let before = lock(&self.states).get(tile);
            if hash == before && (!force || hash == 0) {
                continue;
            }
            let columns = if hash == 0 {
                if files::remove(&self.hires_path(tile)).map_err(|e| e.to_string())? {
                    result.changed.push(tile);
                }
                Vec::new()
            } else {
                let mut drawn = area.render(tile);
                result.too_complex |= drawn.mesh.full;
                if self.config.enable_hires {
                    let path = self.hires_path(tile);
                    let saved = if drawn.mesh.quads.is_empty() {
                        files::remove(&path)
                    } else {
                        files::write_changed(&path, &files::gzip(&drawn.mesh.to_prbm()))
                    };
                    if saved.map_err(|e| format!("cannot write {}: {e}", path.display()))? {
                        result.changed.push(tile);
                    }
                }
                drawn.columns
            };
            let (x0, z0) = tile_origin(tile);
            let empty = Column {
                color: Color::NONE,
                height: 0,
                light: 0,
            };
            {
                let mut lowres = lock(&self.lowres);
                for i in 0..TILE * TILE {
                    let column = columns.get(i as usize).copied().unwrap_or(empty);
                    lowres.set(x0 + i % TILE, z0 + i / TILE, column);
                }
            }
            lock(&self.states).set(tile, hash);
            result.drawn.push(tile);
        }
        if !result.drawn.is_empty() {
            self.drawn
                .fetch_add(result.drawn.len() as u64, Ordering::Relaxed);
            self.updated.store(now(), Ordering::Relaxed);
        }
        Ok(result)
    }

    /// The hash of everything a tile is drawn from; 0 when nothing of it is on the map.
    fn tile_hash(&self, tile: Cell, origin: Cell, chunks: &[Option<Arc<Chunk>>]) -> u64 {
        if self.hides_tile(tile) {
            return 0;
        }
        let (x, z) = tile_origin(tile);
        let chunk_at = |cx: i32, cz: i32| {
            let index = (cx - origin.x) * JOB_CHUNKS + (cz - origin.z);
            chunks.get(index as usize)?.as_ref()
        };
        let inside = |v: i32| (v >> 4)..=((v + TILE - 1) >> 4);
        if cells(inside(x), inside(z)).all(|c| chunk_at(c.x, c.z).is_none()) {
            return 0;
        }
        let mut hash = Hasher::default();
        hash.write(self.render_hash);
        let around = |v: i32| ((v - TILE_OFFSET) >> 4)..=((v + TILE + 1) >> 4);
        for cell in cells(around(x), around(z)) {
            hash.write(chunk_at(cell.x, cell.z).map_or(0, |chunk| chunk.hash));
        }
        hash.finish()
    }

    /// Saves the far view, then what is known about tiles, then about regions: a crash in
    /// between draws tiles again and never leaves old ones.
    pub fn flush(&self) -> io::Result<Vec<TileUpdate>> {
        // One at a time: whoever returns knows that everything from before is on disk.
        let _saving = lock(&self.saving);
        let regions = lock(&self.regions).take_changed();
        let written = self.flush_tiles().and_then(|written| {
            if let Some(regions) = &regions {
                files::write_durably(&self.folder.join("regions.json"), regions)?;
            }
            Ok(written)
        });
        if written.is_err() && regions.is_some() {
            lock(&self.regions).keep_changed();
        }
        written
    }

    fn flush_tiles(&self) -> io::Result<Vec<TileUpdate>> {
        // Render threads set the far view first and the state second. The states are held
        // here before the pictures are written, so every tile in them is in the pictures.
        let mut states = lock(&self.states);
        let written = lock(&self.lowres).flush()?;
        states.flush()?;
        Ok(written)
    }

    /// Deletes what was drawn when it may show what the settings now leave out: places outside
    /// a new render mask, or the near view once it is turned off. Called before the map is
    /// served; says whether something was deleted.
    pub fn remove_outdated(&self) -> io::Result<bool> {
        let new_mask = lock(&self.regions).may_show_hidden();
        let near_off = !self.config.enable_hires && self.folder.join("tiles/0").exists();
        if !new_mask && !near_off {
            return Ok(false);
        }
        let drawn = self.folder.join("tiles").exists();
        self.purge()?;
        Ok(drawn)
    }

    /// Deletes everything that was drawn. No job of this map may run.
    pub fn purge(&self) -> io::Result<()> {
        lock(&self.states).discard();
        lock(&self.lowres).discard();
        lock(&self.regions).reset();
        match std::fs::remove_dir_all(&self.folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// `settings.json` of the map.
    pub fn settings_json(&self) -> Value {
        let color = |text: &str| {
            let c = Color::parse(text).unwrap_or(Color::WHITE);
            json!([c.r, c.g, c.b, c.a])
        };
        let c = &self.config;
        json!({
            "name": c.name,
            "sorting": c.sorting,
            "hires": {
                "tileSize": [TILE, TILE],
                "scale": [1, 1],
                "translate": [TILE_OFFSET, TILE_OFFSET],
            },
            "lowres": {
                "tileSize": [lowres::SIZE, lowres::SIZE],
                "lodFactor": lowres::FACTOR,
                "lodCount": lowres::LODS,
            },
            "startPos": self.start,
            "skyColor": color(&c.sky_color),
            "voidColor": color(&c.void_color),
            "ambientLight": c.ambient_light,
            "skyLight": c.sky_light,
            "perspectiveView": c.enable_perspective_view,
            "flatView": c.enable_flat_view,
            "freeFlightView": c.enable_free_flight_view,
        })
    }
}

/// Chunks in memory, for tests.
#[derive(Debug, Default)]
pub struct MemoryWorld {
    /// The NBT by chunk.
    pub chunks: Mutex<HashMap<Cell, Vec<u8>>>,
    /// The region files.
    pub regions: Mutex<Vec<(Cell, u64)>>,
    /// Whether reading fails.
    pub broken: AtomicBool,
}

impl World for MemoryWorld {
    fn chunks(&self, wanted: &[Cell]) -> Result<Vec<Option<Vec<u8>>>, String> {
        if self.broken.load(Ordering::Relaxed) {
            return Err("the world is not loaded".to_owned());
        }
        let chunks = lock(&self.chunks);
        Ok(wanted
            .iter()
            .map(|cell| chunks.get(cell).cloned())
            .collect())
    }

    fn regions(&self) -> io::Result<Vec<(Cell, u64)>> {
        Ok(lock(&self.regions).clone())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::logic::chunk::tests::{encode, test_chunk};
    use crate::logic::render::mesh::tests::decode;
    use crate::logic::resources::tests::test_resources;
    use crate::map_config::{Environment, template};
    use crate::storage::files::tests::TempDir;

    pub(crate) fn flat(block: &'static str) -> Vec<u8> {
        encode(&test_chunk(
            move |_, y, _| if y < 5 { block } else { "air" },
        ))
    }

    /// A world of 8×8 chunks of stone, all in region 0,0.
    pub(crate) fn test_world() -> Arc<MemoryWorld> {
        let world = MemoryWorld::default();
        *lock(&world.chunks) = cells(0..=7, 0..=7).map(|c| (c, flat("stone"))).collect();
        *lock(&world.regions) = vec![(Cell::new(0, 0), 1)];
        Arc::new(world)
    }

    pub(crate) fn test_map(dir: &TempDir, world: Arc<MemoryWorld>, extra: &str) -> Map {
        let text = template("minecraft:overworld", Environment::Normal, 0);
        let text = text.replace(
            "render-mask = []",
            if extra.is_empty() {
                "render-mask = []"
            } else {
                extra
            },
        );
        let config = MapConfig::parse(&text).unwrap();
        let resources = Arc::new(test_resources());
        {
            let source = Source {
                world,
                start: [8, 9],
                has_skylight: true,
            };
            Map::new("test", config, source, resources, 1, dir.path())
        }
    }

    #[test]
    fn a_job_draws_its_tiles_once() {
        let dir = TempDir::new("map-once");
        let map = test_map(&dir, test_world(), "");
        let first = map.render_job(Cell::new(0, 0), false).unwrap();
        assert_eq!(first.drawn.len(), 16);
        assert_eq!(first.changed, first.drawn);
        assert_eq!(
            map.render_job(Cell::new(0, 0), false).unwrap(),
            JobResult::default()
        );
        let again = map.render_job(Cell::new(0, 0), true).unwrap();
        assert_eq!((again.drawn.len(), again.changed.len()), (16, 0));
        // A tile in the middle is 32×32 tops: caves and the bottom are left out.
        let file = std::fs::read(map.hires_path(Cell::new(1, 1))).unwrap();
        assert_eq!(
            decode(&files::gunzip(&file, 1 << 24).unwrap()).vertices,
            32 * 32 * 6
        );
        // Nothing is generated further away.
        assert!(
            map.render_job(Cell::new(5, 5), false)
                .unwrap()
                .drawn
                .is_empty()
        );
        assert!(!map.hires_path(Cell::new(20, 20)).exists());
    }

    #[test]
    fn only_tiles_that_show_a_changed_chunk_are_drawn_again() {
        let dir = TempDir::new("map-change");
        let world = test_world();
        let map = test_map(&dir, world.clone(), "");
        map.render_job(Cell::new(0, 0), false).unwrap();
        lock(&world.chunks).insert(Cell::new(3, 3), flat("glass"));
        // Chunk 3 has the blocks 48 to 63: tile 1 (34 to 65) and no other within 2 blocks.
        let result = map.render_job(Cell::new(0, 0), false).unwrap();
        assert_eq!(result.drawn, [Cell::new(1, 1)]);
        assert_eq!(result.changed, [Cell::new(1, 1)]);
        lock(&world.chunks).insert(Cell::new(4, 3), flat("glass"));
        // Chunk 4 starts at 64: two blocks of it are in tile 1.
        let drawn = map.render_job(Cell::new(0, 0), false).unwrap().drawn;
        assert_eq!(drawn, [Cell::new(1, 1), Cell::new(2, 1)]);
    }

    #[test]
    fn a_new_mask_or_no_near_view_deletes_what_was_drawn() {
        let dir = TempDir::new("map-outdated");
        let world = test_world();
        let draw = |extra: &str, near: bool| {
            let mut map = test_map(&dir, world.clone(), extra);
            map.config.enable_hires = near;
            let deleted = map.remove_outdated().unwrap();
            let near_tile = map.hires_path(Cell::new(1, 1));
            let far_tile = map.folder().join("tiles/1/x0/z0.png");
            let kept = (near_tile.exists(), far_tile.exists());
            map.render_job(Cell::new(0, 0), false).unwrap();
            map.flush().unwrap();
            (deleted, kept)
        };
        let far_away = "render-mask = [{ min-x = 5000, max-x = 6000 }]";
        assert_eq!(draw("", true), (false, (false, false)));
        assert_eq!(draw("", true), (false, (true, true)));
        // The mask leaves out what was drawn: it must not be served any more.
        assert_eq!(draw(far_away, true), (true, (false, false)));
        assert!(!draw(far_away, true).0);
        assert!(!draw("", true).0);
        assert_eq!(draw("", false), (true, (false, false)));
        assert!(!draw("", false).0);
    }

    #[test]
    fn what_was_saved_is_not_drawn_again_after_a_restart() {
        let dir = TempDir::new("map-restart");
        let world = test_world();
        let map = test_map(&dir, world.clone(), "");
        map.render_job(Cell::new(0, 0), false).unwrap();
        let written = map.flush().unwrap();
        assert!(written.contains(&(1, Cell::new(0, 0))));
        let again = test_map(&dir, world.clone(), "");
        assert!(
            again
                .render_job(Cell::new(0, 0), false)
                .unwrap()
                .drawn
                .is_empty()
        );
        // With another mask everything is.
        let masked = test_map(&dir, world, "render-mask = [{ max-x = 40 }]");
        let drawn = masked.render_job(Cell::new(0, 0), false).unwrap().drawn;
        assert_eq!(drawn.len(), 16);
        assert!(!masked.hires_path(Cell::new(2, 0)).exists());
        assert!(masked.hires_path(Cell::new(1, 0)).exists());
    }

    #[test]
    fn deleted_chunks_leave_the_map() {
        let dir = TempDir::new("map-deleted");
        let world = test_world();
        let map = test_map(&dir, world.clone(), "");
        map.render_job(Cell::new(0, 0), false).unwrap();
        lock(&world.chunks).clear();
        assert_eq!(
            map.render_job(Cell::new(0, 0), false).unwrap().drawn.len(),
            16
        );
        assert!(!map.hires_path(Cell::new(1, 1)).exists());
    }

    #[test]
    fn a_world_that_cannot_be_read_changes_nothing() {
        let dir = TempDir::new("map-broken");
        let world = test_world();
        let map = test_map(&dir, world.clone(), "");
        map.render_job(Cell::new(0, 0), false).unwrap();
        world.broken.store(true, Ordering::Relaxed);
        assert!(map.render_job(Cell::new(0, 0), true).is_err());
        assert!(map.hires_path(Cell::new(1, 1)).exists());
    }

    #[test]
    fn purging_deletes_everything_and_starts_again() {
        let dir = TempDir::new("map-purge");
        let map = test_map(&dir, test_world(), "");
        map.render_job(Cell::new(0, 0), false).unwrap();
        map.flush().unwrap();
        lock(&map.regions).done(Cell::new(0, 0), 1);
        map.purge().unwrap();
        map.purge().unwrap();
        assert!(!map.folder().exists());
        assert!(lock(&map.regions).is_new(Cell::new(0, 0), 1));
        assert_eq!(
            map.render_job(Cell::new(0, 0), false).unwrap().drawn.len(),
            16
        );
    }

    #[test]
    fn settings_have_what_the_web_app_reads() {
        let dir = TempDir::new("map-settings");
        let settings = test_map(&dir, test_world(), "").settings_json();
        assert_eq!(settings["name"], "Overworld");
        assert_eq!(settings["startPos"], json!([8, 9]));
        assert_eq!(settings["hires"]["translate"], json!([2, 2]));
        assert_eq!(settings["lowres"]["lodCount"], 3);
        assert_eq!(settings["skyColor"][3], 1.0);
    }
}
