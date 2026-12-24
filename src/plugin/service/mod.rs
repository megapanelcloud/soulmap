//! Starts, replaces and stops everything that runs: reading the configuration, loading
//! textures, maps, render threads, web server and live data. One thread does it, so nothing
//! of it blocks the server.

mod inputs;
mod start;
mod view;

use inputs::{Loaded, at, load_resources, read_maps};
use start::identities;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender as Channel, channel};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Sender, server};

use crate::assets::EXTENSIONS;
use crate::config::{self, Config};
use crate::download;
use crate::engine::manager::{Activity, Host, Manager};
use crate::engine::map::{Map, Source, TileUpdate, lock};
use crate::logic::chunk::Hasher;
use crate::logic::grid::Cell;
use crate::logic::markers;
use crate::logic::resources::Resources;
use crate::logic::resources::pack::{Pack, Packs, key_path, parse_json};
use crate::logic::resources::texture::Gallery;
use crate::map_config::{Environment, MapConfig, id_for_world, is_map_id, template};
use crate::placeholders::{MapView, View};
use crate::plugin::live::{Live, LiveMap, Setup};
use crate::plugin::messages::{Message, message, problem};
use crate::plugin::world::{Facts, ServerWorld, loaded};
use crate::storage::files;
use crate::storage::saved::Keeper;
use crate::web::http::Server;
use crate::web::{self, Site};

/// How long running tiles may take when the server stops or reloads.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long a view for placeholders is used again.
const VIEW_AGE: Duration = Duration::from_millis(250);

/// What the plugin is doing as a whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Not yet running, with the current step.
    Starting(&'static str),
    /// `accept-download` is false.
    NeedsConsent,
    /// It cannot run; why.
    Failed(String),
    /// Everything runs.
    Running,
}

/// Everything that runs.
#[derive(Debug)]
pub struct Running {
    /// The configuration it was started with.
    pub config: Config,
    /// The render threads.
    pub manager: Manager,
    /// The maps in their order.
    pub maps: Vec<Arc<Map>>,
    /// What the web server serves.
    pub web: Arc<web::Host>,
    /// The web server; why it does not run; `None` when it is off.
    pub server: Option<Result<Server, String>>,
    /// Players and markers.
    pub live: Live,
    /// The worlds that were loaded when it started ([`identities`]).
    known: HashSet<(String, u32, u32)>,
}

impl Running {
    /// Ends the live data and the render threads, saves, and closes the viewers' streams: the
    /// threads that serve them would hold the site and go on for ever.
    fn shut_down(&self) {
        self.live.stop();
        self.manager.stop(PATIENCE);
        self.web.replace(Site::default());
    }
}

/// Work for the thread.
enum Task {
    /// Starts, or starts again with the files as they are now, and tells somebody.
    Reload(Option<Sender>),
    /// A world came or went.
    Worlds,
    Stop,
}

/// What lives as long as the plugin.
pub struct Core {
    folder: PathBuf,
    phase: RwLock<Phase>,
    running: RwLock<Option<Arc<Running>>>,
    /// What commands change and `state.json` keeps.
    pub saved: Keeper,
    tasks: Mutex<Option<Channel<Task>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    view: Mutex<Option<(Instant, Arc<View>)>>,
    /// Set by [`Core::stop`]: a start that is under way must not leave anything running.
    stopping: AtomicBool,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Core")
    }
}

impl Core {
    /// The core with its folder. Nothing runs yet.
    pub fn new(folder: PathBuf) -> Core {
        Core {
            saved: Keeper::new(folder.join("state.json")),
            folder,
            phase: RwLock::new(Phase::Starting("reading the configuration")),
            running: RwLock::new(None),
            tasks: Mutex::new(None),
            thread: Mutex::new(None),
            view: Mutex::new(None),
            stopping: AtomicBool::new(false),
        }
    }

    /// Starts the thread, which starts everything else.
    pub fn start(self: &Arc<Self>) -> io::Result<()> {
        let (sender, tasks) = channel();
        let _ = sender.send(Task::Reload(None));
        *lock(&self.tasks) = Some(sender);
        let core = Arc::clone(self);
        let thread = std::thread::Builder::new()
            .name("soulmap-service".to_owned())
            .spawn(move || core.run(&tasks))?;
        *lock(&self.thread) = Some(thread);
        let core = Arc::clone(self);
        std::thread::Builder::new()
            .name("soulmap-state".to_owned())
            .spawn(move || {
                let warn = |error| soulshale_plugin::warn!("cannot save state.json: {error}");
                core.saved.keep(warn);
            })?;
        Ok(())
    }

    fn task(&self, task: Task) {
        if let Some(tasks) = &*lock(&self.tasks) {
            let _ = tasks.send(task);
        }
    }

    /// Reads all files again and tells `sender` how it went.
    pub fn reload(&self, sender: Sender) {
        self.task(Task::Reload(Some(sender)));
    }

    /// A world was loaded or unloaded.
    pub fn worlds_changed(&self) {
        self.task(Task::Worlds);
    }

    /// Stops everything and saves.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.task(Task::Stop);
        if let Some(running) = self.replace(None) {
            running.shut_down();
        }
        // The server is stopping: this time it waits for the disk.
        self.saved.close();
        if let Err(error) = self.saved.write() {
            soulshale_plugin::warn!("cannot save state.json: {error}");
        }
        if let Some(thread) = lock(&self.thread).take() {
            // It may be in the middle of a download; the server does not wait for that.
            let end = Instant::now() + PATIENCE;
            while !thread.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn run(self: &Arc<Self>, tasks: &Receiver<Task>) {
        let mut looked = false;
        let mut awake = false;
        loop {
            // Several worlds in a row are one change.
            let task = if looked {
                match tasks.recv_timeout(Duration::from_secs(2)) {
                    Ok(Task::Worlds) => continue,
                    Err(RecvTimeoutError::Timeout) => {
                        looked = false;
                        if !self.has_other_worlds() {
                            continue;
                        }
                        Ok(Task::Reload(None))
                    }
                    Err(RecvTimeoutError::Disconnected) => Err(()),
                    Ok(task) => Ok(task),
                }
            } else {
                match tasks.recv_timeout(Duration::from_secs(5)) {
                    Ok(task) => Ok(task),
                    Err(RecvTimeoutError::Timeout) => {
                        self.keep_awake(&mut awake);
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => Err(()),
                }
            };
            match task {
                Ok(Task::Worlds) => looked = true,
                Ok(Task::Reload(sender)) => self.reload_now(sender),
                Ok(Task::Stop) | Err(()) => return,
            }
        }
    }

    /// Tells the server when it may go to sleep and when not.
    fn keep_awake(&self, awake: &mut bool) {
        let needed = self.needs_server();
        if needed != *awake && soulshale_plugin::keep_awake(needed).is_ok() {
            *awake = needed;
        }
    }

    /// Whether other worlds are loaded than at the start.
    fn has_other_worlds(&self) -> bool {
        let (Some(running), Ok(worlds)) = (self.running(), loaded()) else {
            return false;
        };
        identities(&worlds) != running.known
    }

    fn reload_now(self: &Arc<Self>, sender: Option<Sender>) {
        let was_running = self.running().is_some();
        let tell = |message: Message| {
            if let Some(sender) = sender {
                let _ = message.send(sender);
            }
        };
        // A broken resource pack or world must not end the thread that reloads and stops.
        let built = catch_unwind(AssertUnwindSafe(|| self.build())).unwrap_or_else(|_| {
            Err(Phase::Failed(
                "loading failed unexpectedly, see the log above".to_owned(),
            ))
        });
        match built {
            Ok(maps) => {
                self.set_phase(Phase::Running);
                tell(message("soulmap.reloaded").arg(maps));
                if let Some(running) = self.running()
                    && let Some(Err(error)) = &running.server
                {
                    tell(problem("soulmap.status.web-failed").arg(error));
                }
            }
            Err(Phase::Failed(error)) if was_running && self.running().is_some() => {
                self.set_phase(Phase::Running);
                soulshale_plugin::error!("not reloaded, everything goes on as before: {error}");
                if matches!(sender, Some(Sender::Player(_))) {
                    tell(problem("soulmap.reload-failed").arg(error));
                }
            }
            Err(phase) => {
                match &phase {
                    Phase::Failed(error) => soulshale_plugin::error!("SoulMap is off: {error}"),
                    _ => soulshale_plugin::warn!("{}", problem("soulmap.consent").plain()),
                }
                self.set_phase(phase);
                if let (Some(Sender::Player(_)), Some(problem)) = (sender, self.trouble(true)) {
                    tell(problem);
                }
            }
        }
    }

    fn set_phase(&self, phase: Phase) {
        *self.phase.write().unwrap_or_else(PoisonError::into_inner) = phase;
        *lock(&self.view) = None;
    }

    /// Shows a step unless maps are running while it happens.
    fn step(&self, step: &'static str) {
        if self.running().is_none() {
            self.set_phase(Phase::Starting(step));
        }
    }

    /// Makes new maps the running ones, unless the plugin stopped while they started.
    fn publish(&self, running: Arc<Running>) {
        let mut place = self.running.write().unwrap_or_else(PoisonError::into_inner);
        if self.stopping.load(Ordering::SeqCst) {
            drop(place);
            running.shut_down();
            return;
        }
        *place = Some(running);
        drop(place);
        *lock(&self.view) = None;
    }

    fn replace(&self, running: Option<Arc<Running>>) -> Option<Arc<Running>> {
        let mut place = self.running.write().unwrap_or_else(PoisonError::into_inner);
        let old = std::mem::replace(&mut *place, running);
        drop(place);
        *lock(&self.view) = None;
        old
    }

    /// Everything that runs, if it does.
    pub fn running(&self) -> Option<Arc<Running>> {
        self.running
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Why nothing runs; `details`: with paths of the server and what is wrong in which file.
    pub fn trouble(&self, details: bool) -> Option<Message> {
        match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Starting(step) => Some(message("soulmap.starting").arg(step)),
            Phase::Running => None,
            _ if !details => Some(problem("soulmap.off.ask")),
            Phase::NeedsConsent => Some(problem("soulmap.consent")),
            Phase::Failed(error) => Some(problem("soulmap.off").arg(error)),
        }
    }

    /// What placeholders and commands show.
    pub fn view(&self) -> Arc<View> {
        if let Some((at, view)) = &*lock(&self.view)
            && at.elapsed() < VIEW_AGE
        {
            return Arc::clone(view);
        }
        let view = Arc::new(self.look());
        *lock(&self.view) = Some((Instant::now(), Arc::clone(&view)));
        view
    }

    /// Chunks of a world changed.
    pub fn chunks_changed(&self, world: WorldHandle, chunks: &[Cell]) {
        let Some(running) = self.running() else {
            return;
        };
        let Some(key) = running.live.world(world) else {
            return;
        };
        running
            .manager
            .chunks_changed(|map| map.config.world == key, chunks);
    }
}

#[cfg(test)]
mod tests {
    use super::inputs::{files_in, fingerprint};
    use super::*;
    use crate::storage::files::tests::TempDir;

    fn worlds() -> Vec<(String, Environment)> {
        vec![
            ("minecraft:overworld".to_owned(), Environment::Normal),
            ("minecraft:the_nether".to_owned(), Environment::Nether),
        ]
    }

    #[test]
    fn a_world_loaded_again_is_another_one() {
        let world = |key: &str, index, generation| Facts {
            handle: soulshale_plugin::WorldHandle { index, generation },
            key: key.to_owned(),
            kind: key.to_owned(),
            environment: Environment::Normal,
            folder: PathBuf::new(),
        };
        let before = identities(&[world("a:a", 0, 0), world("a:b", 1, 0)]);
        assert_eq!(
            before,
            identities(&[world("a:b", 1, 0), world("a:a", 0, 0)])
        );
        assert_ne!(before, identities(&[world("a:a", 0, 0)]));
        assert_ne!(
            before,
            identities(&[world("a:a", 0, 0), world("a:b", 1, 1)])
        );
    }

    #[test]
    fn every_world_gets_a_map_once() {
        let dir = TempDir::new("read-maps");
        let ids = |maps: &[(String, MapConfig)]| {
            maps.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()
        };
        let first = read_maps(dir.path(), &worlds(), &[]).unwrap();
        assert_eq!(ids(&first), ["overworld", "the_nether"]);
        // Renamed: the world still has its map.
        std::fs::rename(
            dir.path().join("overworld.toml"),
            dir.path().join("main.toml"),
        )
        .unwrap();
        let second = read_maps(dir.path(), &worlds(), &[]).unwrap();
        assert_eq!(ids(&second), ["main", "the_nether"]);
        assert_eq!(files_in(dir.path(), "toml").len(), 2);
    }

    #[test]
    fn worlds_can_be_left_out_and_names_do_not_clash() {
        let dir = TempDir::new("read-maps-clash");
        let worlds = [
            ("minecraft:overworld".to_owned(), Environment::Normal),
            ("plugin:a/b".to_owned(), Environment::Normal),
            ("plugin:a_b".to_owned(), Environment::Normal),
        ];
        let maps = read_maps(dir.path(), &worlds, &["minecraft:overworld".to_owned()]).unwrap();
        let ids: Vec<&str> = maps.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["plugin_a_b", "plugin_a_b-2"]);
    }

    #[test]
    fn mistakes_name_the_file() {
        let dir = TempDir::new("read-maps-bad");
        files::write(&dir.path().join("a.toml"), b"world = 3").unwrap();
        assert!(
            read_maps(dir.path(), &[], &[])
                .unwrap_err()
                .contains("a.toml")
        );
        std::fs::rename(dir.path().join("a.toml"), dir.path().join("A b.toml")).unwrap();
        assert!(read_maps(dir.path(), &[], &[]).unwrap_err().contains("a-z"));
    }

    #[test]
    fn a_change_deep_in_a_pack_changes_the_fingerprint() {
        let dir = TempDir::new("service-deep");
        let deep = dir.path().join("pack/assets/minecraft/textures/a.png");
        files::write(&deep, b"1").unwrap();
        let packs = [dir.path().join("pack")];
        let before = fingerprint(&packs);
        assert_eq!(fingerprint(&packs), before);
        files::write(&deep, b"12").unwrap();
        assert_ne!(fingerprint(&packs), before);
    }

    #[test]
    fn other_packs_have_another_fingerprint() {
        let dir = TempDir::new("fingerprint");
        let path = dir.path().join("a.zip");
        files::write(&path, b"one").unwrap();
        let before = fingerprint(std::slice::from_ref(&path));
        assert_eq!(before, fingerprint(std::slice::from_ref(&path)));
        files::write(&path, b"three").unwrap();
        assert_ne!(before, fingerprint(std::slice::from_ref(&path)));
        assert_ne!(before, fingerprint(&[]));
    }

    #[test]
    fn a_file_that_is_no_client_is_refused() {
        let dir = TempDir::new("no-client");
        let path = dir.path().join("client.jar");
        files::write(&path, b"no zip").unwrap();
        assert!(
            load_resources(dir.path(), &path)
                .err()
                .unwrap()
                .contains("client.jar")
        );
    }
}
