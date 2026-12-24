//! Decides what is drawn when: changed parts first, then everything that is new, from the
//! middle of the map outwards; on a few threads of its own, less of them while the server is
//! busy.

mod membership;
mod queue;
mod worker;

use queue::Queue;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::engine::map::{Map, TileUpdate, lock};
use crate::logic::grid::{
    Cell, JOB, TILE, TILE_OFFSET, jobs_of_chunk, jobs_of_region, regions_of_job,
};
use crate::storage::tiles::Regions;

/// How often a job is tried before it is left for the next full update.
const ATTEMPTS: u32 = 5;

/// What the manager may use.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Render threads.
    pub threads: usize,
    /// How long a changed part waits, so building does not draw it over and over.
    pub cooldown: Duration,
    /// How often all region files are compared with the map; zero: only at the start.
    pub full_update: Duration,
    /// Milliseconds per tick above which render threads take breaks; 0: never.
    pub max_mspt: f64,
    /// Players online from which rendering stops; 0: never.
    pub max_players: u32,
    /// How often progress is saved.
    pub save: Duration,
}

/// What the manager needs from its surroundings.
pub trait Host: Send + Sync + 'static {
    /// Milliseconds per tick and players online.
    fn load(&self) -> (f64, u32);
    /// A tile has new content.
    fn tile_changed(&self, map: &str, update: TileUpdate);
    /// Something an admin should know.
    fn warn(&self, message: &str);
    /// Something worth a line in the log.
    fn info(&self, message: &str);
}

/// Work for the coordinator thread: it reads folders or waits.
enum Task {
    /// Compares region files with the map.
    Scan { map: Arc<Map>, force: bool },
    /// Deletes a map's tiles and draws it again.
    Purge { map: Arc<Map> },
}

impl Task {
    fn map(&self) -> &Arc<Map> {
        match self {
            Task::Scan { map, .. } | Task::Purge { map } => map,
        }
    }
}

struct State {
    queues: Vec<Queue>,
    tasks: VecDeque<Task>,
    /// A task is off the list and not done: its jobs may not be queued yet.
    working: bool,
    paused: bool,
    stopping: bool,
    /// How many threads may draw now.
    allowed: usize,
    drawing: usize,
    crowded: bool,
    /// The last save failed: drawing on would fill memory with what cannot be written.
    unsaved: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    limits: Limits,
    host: Arc<dyn Host>,
}

/// The render threads and their queue.
pub struct Manager {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl std::fmt::Debug for Manager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Manager")
    }
}

/// What a map is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// Jobs waiting or running.
    pub queued: usize,
    /// The jobs of the running full update that are done, and all of them.
    pub jobs: Option<(usize, usize)>,
    /// How long it still takes.
    pub eta: Option<Duration>,
    /// Whether an admin stopped its updates.
    pub frozen: bool,
}

impl Progress {
    /// How far the full update is, 0 to 1; 1 when none runs.
    pub fn done(&self) -> f64 {
        self.jobs
            .map_or(1.0, |(done, total)| done as f64 / total.max(1) as f64)
    }
}

/// What everything is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Stopped by an admin.
    Paused,
    /// Too many players are online.
    Crowded,
    /// Drawing.
    Rendering,
    /// Nothing to do.
    Idle,
}

impl Manager {
    /// Starts the threads and a first full update of every map.
    pub fn start(
        maps: Vec<Arc<Map>>,
        limits: Limits,
        paused: bool,
        host: Arc<dyn Host>,
    ) -> std::io::Result<Manager> {
        let tasks = maps
            .iter()
            .map(|map| Task::Scan {
                map: Arc::clone(map),
                force: false,
            })
            .collect();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queues: maps.into_iter().map(Queue::new).collect(),
                tasks,
                working: false,
                paused,
                stopping: false,
                allowed: limits.threads.max(1),
                drawing: 0,
                crowded: false,
                unsaved: false,
            }),
            wake: Condvar::new(),
            limits,
            host,
        });
        let manager = Manager {
            shared,
            threads: Mutex::new(Vec::new()),
        };
        let spawn = |name: String, run: fn(&Shared)| {
            let shared = Arc::clone(&manager.shared);
            let thread = std::thread::Builder::new()
                .name(name)
                .spawn(move || run(&shared));
            thread.map(|thread| lock(&manager.threads).push(thread))
        };
        spawn("soulmap".to_owned(), Shared::coordinate)?;
        for i in 0..limits.threads.max(1) {
            spawn(format!("soulmap-render-{i}"), Shared::draw)?;
        }
        Ok(manager)
    }

    /// The maps in their order.
    pub fn maps(&self) -> Vec<Arc<Map>> {
        self.shared
            .lock()
            .queues
            .iter()
            .map(|queue| Arc::clone(&queue.map))
            .collect()
    }

    /// Chunks changed: the maps for which `shows` says yes draw them again.
    pub fn chunks_changed(&self, shows: impl Fn(&Map) -> bool, chunks: &[Cell]) {
        let ready = Instant::now() + self.shared.limits.cooldown;
        let mut state = self.shared.lock();
        for queue in state.queues.iter_mut().filter(|queue| shows(&queue.map)) {
            for &chunk in chunks {
                for job in jobs_of_chunk(chunk) {
                    queue.mark(job, ready);
                }
            }
        }
    }

    fn find(&self, id: &str) -> Option<Arc<Map>> {
        self.shared
            .lock()
            .queues
            .iter()
            .find(|queue| queue.map.id == id)
            .map(|queue| Arc::clone(&queue.map))
    }

    fn task(&self, task: Task) {
        self.shared.lock().tasks.push_back(task);
        self.shared.wake.notify_all();
    }

    /// Starts a full update of a map. `force`: draws every tile again.
    pub fn update(&self, id: &str, force: bool) -> bool {
        let map = self.find(id);
        map.map(|map| self.task(Task::Scan { map, force }))
            .is_some()
    }

    /// Draws the tiles within `radius` blocks around a place again. Returns how many.
    pub fn update_around(
        &self,
        id: &str,
        x: i32,
        z: i32,
        radius: i32,
        force: bool,
    ) -> Option<usize> {
        let shown = self.find(id)?;
        let range = |v: i32| {
            let job = |v: i32| v.saturating_sub(TILE_OFFSET).div_euclid(JOB);
            job(v.saturating_sub(radius))..=job(v.saturating_add(radius))
        };
        let jobs: Vec<Cell> = crate::logic::grid::cells(range(x), range(z))
            .filter(|&job| !shown.hides_job(job))
            .collect();
        let count = jobs.len();
        self.shared.lock().queue_mut(&shown)?.enqueue(jobs, force);
        self.shared.wake.notify_all();
        Some(count * (JOB / TILE * (JOB / TILE)) as usize)
    }

    /// Deletes a map's tiles and draws it again.
    pub fn purge(&self, id: &str) -> bool {
        self.find(id)
            .map(|map| self.task(Task::Purge { map }))
            .is_some()
    }

    /// Stops or continues the updates of a map.
    pub fn freeze(&self, id: &str, frozen: bool) -> bool {
        let state = self.shared.lock();
        let Some(queue) = state.queues.iter().find(|queue| queue.map.id == id) else {
            return false;
        };
        queue.map.frozen.store(frozen, Ordering::Relaxed);
        drop(state);
        self.shared.wake.notify_all();
        true
    }

    /// Stops or continues all drawing.
    pub fn pause(&self, paused: bool) {
        self.shared.lock().paused = paused;
        self.shared.wake.notify_all();
    }

    /// Whether drawing is stopped.
    pub fn is_paused(&self) -> bool {
        self.shared.lock().paused
    }

    /// What everything is doing, and the threads that draw.
    pub fn activity(&self) -> (Activity, usize) {
        let state = self.shared.lock();
        let busy = !state.tasks.is_empty()
            || state.working
            || state
                .queues
                .iter()
                .any(|q| q.is_open() && !(q.scanned.is_empty() && q.dirty.is_empty()))
            || state.drawing > 0;
        let activity = match (state.paused, state.crowded, busy) {
            (true, ..) => Activity::Paused,
            (_, true, _) => Activity::Crowded,
            (.., true) => Activity::Rendering,
            _ => Activity::Idle,
        };
        (activity, state.drawing)
    }

    /// How many threads there are.
    pub fn threads(&self) -> usize {
        self.shared.limits.threads.max(1)
    }

    /// What a map is doing.
    pub fn progress(&self, id: &str) -> Option<Progress> {
        let state = self.shared.lock();
        state
            .queues
            .iter()
            .find(|queue| queue.map.id == id)
            .map(Queue::progress)
    }

    /// Stops the threads, waiting at most `patience` for running jobs, and saves.
    pub fn stop(&self, patience: Duration) {
        self.shared.lock().stopping = true;
        self.shared.wake.notify_all();
        let end = Instant::now() + patience;
        for thread in std::mem::take(&mut *lock(&self.threads)) {
            // A thread that waits for a world that is stopping too must not hold up the server.
            while !thread.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
        self.shared.save();
    }
}

#[cfg(test)]
mod tests {
    use super::queue::plan;
    use super::*;
    use crate::engine::map::MemoryWorld;
    use crate::engine::map::tests::{flat, test_map, test_world};
    use crate::storage::files::tests::TempDir;

    #[derive(Default)]
    struct TestHost {
        load: Mutex<(f64, u32)>,
        tiles: Mutex<Vec<TileUpdate>>,
        warnings: Mutex<Vec<String>>,
    }

    impl Host for TestHost {
        fn load(&self) -> (f64, u32) {
            *lock(&self.load)
        }
        fn tile_changed(&self, _: &str, update: TileUpdate) {
            lock(&self.tiles).push(update);
        }
        fn warn(&self, message: &str) {
            lock(&self.warnings).push(message.to_owned());
        }
        fn info(&self, _: &str) {}
    }

    const LIMITS: Limits = Limits {
        threads: 3,
        cooldown: Duration::from_millis(20),
        full_update: Duration::ZERO,
        max_mspt: 40.0,
        max_players: 0,
        save: Duration::from_millis(100),
    };

    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    struct Setup {
        dir: TempDir,
        world: Arc<MemoryWorld>,
        host: Arc<TestHost>,
        manager: Manager,
    }

    fn setup(name: &str, limits: Limits, paused: bool) -> Setup {
        let dir = TempDir::new(name);
        let world = test_world();
        let host = Arc::new(TestHost::default());
        let map = Arc::new(test_map(&dir, world.clone(), ""));
        let manager = Manager::start(vec![map], limits, paused, host.clone()).unwrap();
        Setup {
            dir,
            world,
            host,
            manager,
        }
    }

    impl Setup {
        fn idle(&self) {
            until("idle", || self.manager.activity() == (Activity::Idle, 0));
        }
        fn near_tiles(&self) -> Vec<Cell> {
            let mut tiles: Vec<Cell> = lock(&self.host.tiles)
                .drain(..)
                .filter(|t| t.0 == 0)
                .map(|t| t.1)
                .collect();
            tiles.sort_unstable();
            tiles
        }
        fn drawn(&self) -> u64 {
            let map = &self.manager.maps()[0];
            map.drawn.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn a_new_world_is_drawn_and_saved() {
        let s = setup("manager-new", LIMITS, false);
        s.idle();
        // 8×8 chunks are 128 blocks: tiles 0 to 3, and -1 with the blocks 0 and 1.
        assert_eq!(s.near_tiles().len(), 25);
        // The far view is written shortly after the last job.
        let far = s.dir.path().join("test/tiles/1/x0/z0.png");
        until("saved", || far.exists());
        assert_eq!(s.manager.progress("test").unwrap().done(), 1.0);
        s.manager.stop(Duration::from_secs(5));

        // After a restart nothing is drawn, unless forced.
        let host = Arc::new(TestHost::default());
        let map = Arc::new(test_map(&s.dir, s.world.clone(), ""));
        let again = Setup {
            manager: Manager::start(vec![map], LIMITS, false, host.clone()).unwrap(),
            host,
            world: s.world.clone(),
            dir: s.dir,
        };
        again.idle();
        assert_eq!(again.drawn(), 0);
        assert!(again.manager.update("test", true));
        again.idle();
        assert_eq!(again.drawn(), 25);
        // Nobody has to load again what looks the same.
        assert_eq!(again.near_tiles(), []);
        again.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn changes_are_drawn_after_the_cooldown() {
        let s = setup("manager-change", LIMITS, false);
        s.idle();
        s.near_tiles();
        lock(&s.world.chunks).insert(Cell::new(3, 3), flat("glass"));
        s.manager
            .chunks_changed(|map| map.id == "other", &[Cell::new(3, 3)]);
        s.idle();
        assert_eq!(s.near_tiles(), []);
        s.manager.chunks_changed(|_| true, &[Cell::new(3, 3)]);
        s.idle();
        assert_eq!(s.near_tiles(), [Cell::new(1, 1)]);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn pausing_and_freezing_hold_changes_back() {
        let s = setup("manager-pause", LIMITS, true);
        until("scanned", || s.manager.progress("test").unwrap().queued > 0);
        assert_eq!(s.manager.activity(), (Activity::Paused, 0));
        assert_eq!(s.near_tiles(), []);
        assert!(s.manager.freeze("test", true) && !s.manager.freeze("other", true));
        s.manager.pause(false);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.near_tiles(), []);
        assert!(s.manager.progress("test").unwrap().frozen);
        s.manager.freeze("test", false);
        s.idle();
        assert_eq!(s.near_tiles().len(), 25);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn rendering_stops_while_many_players_are_online() {
        let s = setup(
            "manager-players",
            Limits {
                max_players: 10,
                ..LIMITS
            },
            true,
        );
        *lock(&s.host.load) = (10.0, 10);
        until("crowded", || s.manager.shared.lock().crowded);
        s.manager.pause(false);
        assert_eq!(s.manager.activity().0, Activity::Crowded);
        assert_eq!(s.near_tiles(), []);
        *lock(&s.host.load) = (10.0, 9);
        s.idle();
        assert_eq!(s.near_tiles().len(), 25);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_busy_server_gets_its_threads_back() {
        let s = setup("manager-load", LIMITS, true);
        *lock(&s.host.load) = (60.0, 0);
        until("fewer threads", || s.manager.shared.lock().allowed == 1);
        *lock(&s.host.load) = (10.0, 0);
        until("all threads", || s.manager.shared.lock().allowed == 3);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_world_that_cannot_be_read_is_tried_again() {
        let s = setup("manager-broken", LIMITS, true);
        s.world.broken.store(true, Ordering::Relaxed);
        s.manager.pause(false);
        until("warned", || !lock(&s.host.warnings).is_empty());
        s.world.broken.store(false, Ordering::Relaxed);
        s.idle();
        assert_eq!(s.near_tiles().len(), 25);
        let map = &s.manager.maps()[0];
        assert!(!lock(&map.regions).is_new(Cell::new(0, 0), 1));
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_job_that_never_works_leaves_its_region_open() {
        let dir = TempDir::new("manager-given-up");
        let mut queue = Queue::new(Arc::new(test_map(&dir, test_world(), "")));
        let found = plan(&queue.map, &[(Cell::new(0, 0), 7)], false);
        assert_eq!(queue.take(found, false), 25);
        let jobs: Vec<Cell> = queue.scan.iter().copied().collect();
        for (i, job) in jobs.into_iter().enumerate() {
            queue.finish(job, i != 3);
        }
        assert!(queue.pass.is_none() && queue.open.is_empty());
        assert!(lock(&queue.map.regions).is_new(Cell::new(0, 0), 7));
    }

    #[test]
    fn the_middle_is_drawn_first() {
        let dir = TempDir::new("manager-order");
        let mut queue = Queue::new(Arc::new(test_map(&dir, test_world(), "")));
        let files = [(Cell::new(0, 0), 1), (Cell::new(-1, -1), 1)];
        let found = plan(&queue.map, &files, false);
        queue.take(found, false);
        // It opens at 8, 9.
        assert_eq!(queue.next_scan(), Some(Cell::new(0, 0)));
        let rings: Vec<i64> = queue
            .scan
            .iter()
            .map(|job| job.ring(Cell::new(0, 0)))
            .collect();
        assert!(rings.is_sorted());
    }

    #[test]
    fn purging_draws_everything_again() {
        let s = setup("manager-purge", LIMITS, false);
        s.idle();
        s.near_tiles();
        assert!(s.manager.purge("test") && !s.manager.purge("other"));
        until("drawn again", || {
            lock(&s.host.tiles).iter().filter(|t| t.0 == 0).count() == 25
        });
        s.idle();
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn drawing_waits_while_nothing_can_be_saved() {
        let s = setup("manager-full", LIMITS, true);
        // A file where the folder of the states belongs, like a full disk.
        let states = s.dir.path().join("test/state");
        crate::storage::files::write(&states, b"").unwrap();
        s.manager.pause(false);
        until("noticed", || s.manager.shared.lock().unsaved);
        let drawn = s.drawn();
        assert!(s.manager.update("test", true));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.drawn(), drawn);
        assert_eq!(lock(&s.host.warnings).len(), 1);
        std::fs::remove_file(&states).unwrap();
        s.idle();
        assert!(s.drawn() > drawn);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_map_comes_and_goes_while_the_others_go_on() {
        let s = setup("manager-worlds", LIMITS, false);
        s.idle();
        s.near_tiles();
        let dir = TempDir::new("manager-worlds-new");
        let mut map = test_map(&dir, test_world(), "");
        map.id = "second".to_owned();
        let second = Arc::new(map);
        s.manager.add(Arc::clone(&second));
        until("drawn", || second.drawn.load(Ordering::Relaxed) == 25);
        s.idle();
        assert_eq!(s.manager.maps().len(), 2);
        assert_eq!(s.drawn(), 25);

        assert!(s.manager.remove("second", Duration::from_secs(5)));
        assert!(!s.manager.remove("second", Duration::ZERO));
        assert!(s.manager.progress("second").is_none());
        // Saved on the way out.
        assert!(dir.path().join("test/regions.json").exists());
        // The first one goes on.
        lock(&s.world.chunks).insert(Cell::new(3, 3), flat("glass"));
        s.manager.chunks_changed(|_| true, &[Cell::new(3, 3)]);
        s.idle();
        assert_eq!(s.drawn(), 26);
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_map_can_go_in_the_middle_of_its_drawing() {
        let s = setup("manager-gone", LIMITS, true);
        until("scanned", || s.manager.progress("test").unwrap().queued > 0);
        s.manager.pause(false);
        assert!(s.manager.remove("test", Duration::from_secs(5)));
        s.idle();
        assert!(s.manager.maps().is_empty());
        s.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn a_part_can_be_drawn_again() {
        let s = setup("manager-part", LIMITS, false);
        s.idle();
        let before = s.drawn();
        s.near_tiles();
        assert_eq!(s.manager.update_around("test", 60, 60, 10, true), Some(16));
        s.idle();
        assert_eq!(s.drawn() - before, 16);
        assert_eq!(s.near_tiles(), []);
        assert_eq!(s.manager.update_around("other", 0, 0, 1, true), None);
        s.manager.stop(Duration::from_secs(5));
    }
}
