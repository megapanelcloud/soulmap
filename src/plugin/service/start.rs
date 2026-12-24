//! Reads all files and starts maps, web server and live data.

use super::*;
use crate::config::WebServer;
use crate::web::http::Limits;

/// Where the faces of players are saved, below the folder of the plugin.
const HEADS: &str = "data/playerheads";

/// What the render threads tell.
pub(super) struct RenderHost {
    pub(super) web: Arc<web::Host>,
}

impl Host for RenderHost {
    fn load(&self) -> (f64, u32) {
        server::stats().map_or((0.0, 0), |stats| (stats.mspt, stats.online))
    }
    fn tile_changed(&self, map: &str, update: TileUpdate) {
        self.web.site().tile_changed(map, update);
    }
    fn warn(&self, message: &str) {
        soulshale_plugin::warn!("{message}");
    }
    fn info(&self, message: &str) {
        soulshale_plugin::info!("{message}");
    }
}

/// The spawns of worlds. The global owner answers: an empty server that is paused still runs
/// its tasks, but none of the worlds'.
pub(super) fn spawns_of<W: std::borrow::Borrow<Facts>>(worlds: &[W]) -> HashMap<String, [f64; 3]> {
    let handles: Vec<_> = worlds
        .iter()
        .map(|w| (w.borrow().key.clone(), w.borrow().handle))
        .collect();
    let (sender, answer) = channel();
    let task = scheduler::run_on(Owner::Global, 0, move |ctx| {
        let spawns = handles.into_iter().filter_map(|(key, world)| {
            let at = ctx.world(world).spawn_point().ok()?.pos;
            Some((key, [at.x, at.y, at.z]))
        });
        let _ = sender.send(spawns.collect());
        Ok(())
    });
    if task.is_err() {
        return HashMap::new();
    }
    let spawns = answer.recv_timeout(Duration::from_secs(5));
    if spawns.is_err() {
        soulshale_plugin::warn!("the server did not say where its worlds' spawns are");
    }
    spawns.unwrap_or_default()
}

/// The keys of worlds by their handles.
pub(super) fn handles(worlds: &[Facts]) -> Vec<(WorldHandle, String)> {
    let handle = |world: &Facts| (world.handle, world.key.clone());
    worlds.iter().map(handle).collect()
}

/// Tells worlds apart, also one that was unloaded from the same one loaded again: the handles of
/// the first are of no use any more.
pub(super) fn identities(worlds: &[Facts]) -> HashSet<(String, u32, u32)> {
    let identity = |w: &Facts| (w.key.clone(), w.handle.index, w.handle.generation);
    worlds.iter().map(identity).collect()
}

impl Core {
    /// Reads everything first, so that a mistake in a file leaves the running maps alone.
    pub(super) fn build(self: &Arc<Self>) -> std::result::Result<usize, Phase> {
        let failed = Phase::Failed;
        self.step("reading the configuration");
        // First of all: commands change the state as soon as it is read, and a damaged file
        // must leave what runs alone.
        at(&self.folder.join("state.json"), self.saved.load()).map_err(failed)?;
        let path = self.folder.join("config.toml");
        let text = match std::fs::read_to_string(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                at(&path, files::write(&path, config::DEFAULTS.as_bytes())).map_err(failed)?;
                config::DEFAULTS.to_owned()
            }
            text => at(&path, text).map_err(failed)?,
        };
        let config = Config::parse(&text).map_err(|e| failed(format!("config.toml: {e}")))?;
        let worlds = loaded().map_err(|e| failed(format!("cannot list the worlds: {e}")))?;
        let keys: Vec<(String, Environment)> = worlds
            .iter()
            .map(|w| (w.key.clone(), w.environment))
            .collect();
        let maps = read_maps(&self.folder.join("maps"), &keys, &config.maps.ignore_worlds)
            .map_err(failed)?;

        let version = server::version().map_err(|e| failed(e.to_string()))?.game;
        let data = self.folder.join("data");
        let client = download::client_path(&data, &version);
        if !download::is_whole(&client) {
            if !config.accept_download {
                return Err(Phase::NeedsConsent);
            }
            self.step("downloading the Minecraft client");
            soulshale_plugin::info!("downloading the Minecraft {version} client from Mojang");
            download::download_client(&data, &version, &download::fetch).map_err(failed)?;
        }
        self.step("loading models and textures");
        let started = Instant::now();
        let assets = load_resources(&self.folder, &client).map_err(failed)?;
        let [blocks, models, textures, biomes] = assets.resources.counts();
        soulshale_plugin::info!(
            "loaded {blocks} blocks, {models} models, {textures} textures and {biomes} biomes in {} ms",
            started.elapsed().as_millis(),
        );

        if self.stopping.load(Ordering::SeqCst) {
            return Err(failed("the plugin is stopping".to_owned()));
        }

        // From here on the old maps make way for the new ones.
        if let Some(old) = self.replace(None) {
            old.shut_down();
        }
        self.step("starting the maps");
        let running = self
            .run_maps(config, maps, &worlds, assets)
            .map_err(failed)?;
        let count = running.manager.maps().len();
        self.publish(Arc::new(running));
        Ok(count)
    }
}

impl Core {
    fn run_maps(
        self: &Arc<Self>,
        config: Config,
        files: Vec<(String, MapConfig)>,
        worlds: &[Facts],
        assets: Loaded,
    ) -> std::result::Result<Running, String> {
        let spawns = spawns_of(worlds);
        let mut maps = Vec::new();
        let mut live_maps = Vec::new();
        for (id, file) in files {
            let Some(world) = worlds.iter().find(|world| world.key == file.world) else {
                soulshale_plugin::warn!(
                    "map {id} is not shown: the world {} is not loaded",
                    file.world
                );
                continue;
            };
            let spawn = spawns.get(&world.key).copied();
            if let Some((map, live_map)) = self.open_map(&assets, id, file, world, spawn) {
                maps.push(map);
                live_maps.push(live_map);
            }
        }

        let web = self.site(&config, &maps, &assets.resources);
        let server = start_server(&config.web_server, &web);
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let host = Arc::new(RenderHost {
            web: Arc::clone(&web),
        });
        let paused = self.saved.get().unwrap_or_default().paused;
        let manager = Manager::start(maps, config.limits(cores), paused, host)
            .map_err(|e| format!("cannot start the render threads: {e}"))?;
        let live = self
            .start_live(&config, live_maps, worlds, Arc::clone(&web))
            .map_err(|e| format!("cannot start the live thread: {e}"))?;
        Ok(Running {
            config,
            manager,
            web,
            server,
            live,
            assets,
            known: Mutex::new(identities(worlds)),
        })
    }

    /// A map of a loaded world; `None` when it must not be shown.
    pub(super) fn open_map(
        &self,
        assets: &Loaded,
        id: String,
        file: MapConfig,
        world: &Facts,
        spawn: Option<[f64; 3]>,
    ) -> Option<(Arc<Map>, LiveMap)> {
        for problem in markers::problems(&file.marker_sets) {
            soulshale_plugin::warn!("map {id}: {problem}");
        }
        let [x, _, z] = spawn.unwrap_or_default().map(|v| v.floor() as i32);
        // A data pack's own type is not in the client.
        let skylight = assets.skylight.get(&world.kind).copied();
        let source = Source {
            world: Arc::new(ServerWorld::new(world)),
            start: [x, z],
            has_skylight: skylight.unwrap_or(world.environment != Environment::Nether),
        };
        let print = assets.fingerprint;
        let resources = Arc::clone(&assets.resources);
        let root = self.folder.join("data/maps");
        let map = Map::new(&id, file.clone(), source, resources, print, &root);
        if !is_fit_to_serve(&map) {
            return None;
        }
        let frozen = self.saved.get().unwrap_or_default().frozen.contains(&id);
        map.frozen.store(frozen, Ordering::Relaxed);
        let live_map = LiveMap {
            id,
            config: file,
            spawn,
        };
        Some((Arc::new(map), live_map))
    }

    /// What the web server serves: the web app's settings, the textures and the maps.
    fn site(&self, config: &Config, maps: &[Arc<Map>], resources: &Resources) -> Arc<web::Host> {
        let ids: Vec<&str> = maps.iter().map(|map| map.id.as_str()).collect();
        let site = Site::new(
            config.web_app.settings_json(&ids).to_string().into_bytes(),
            &resources.gallery.to_json(),
            self.folder.join("web"),
            self.folder.join(HEADS),
        );
        for map in maps {
            let settings = map.settings_json().to_string().into_bytes();
            site.add_map(&map.id, map.folder(), settings);
        }
        let web = Arc::new(web::Host::default());
        web.replace(site);
        web
    }

    fn start_live(
        self: &Arc<Self>,
        config: &Config,
        maps: Vec<LiveMap>,
        worlds: &[Facts],
        web: Arc<web::Host>,
    ) -> io::Result<Live> {
        let core = Arc::downgrade(self);
        let hidden = move |uuid: &str| {
            // Without a core nobody is shown any more.
            core.upgrade().is_none_or(|core| core.saved.hides(uuid))
        };
        Live::start(Setup {
            players: config.players.clone(),
            markers: config.markers,
            scope: Scope {
                maps,
                worlds: handles(worlds),
            },
            heads: self.folder.join(HEADS),
            web,
            hidden: Arc::new(hidden),
        })
    }
}

/// Deletes tiles that show more than the settings allow; a map that keeps them is not shown.
fn is_fit_to_serve(map: &Map) -> bool {
    let id = &map.id;
    match map.remove_outdated() {
        Ok(false) => true,
        Ok(true) => {
            soulshale_plugin::info!(
                "map {id} leaves out more than before: its tiles are deleted and drawn again"
            );
            true
        }
        Err(error) => {
            soulshale_plugin::warn!("map {id} is not shown: cannot delete its old tiles: {error}");
            false
        }
    }
}

/// The web server, when it is on; why it does not run otherwise.
fn start_server(
    c: &WebServer,
    web: &Arc<web::Host>,
) -> Option<std::result::Result<Server, String>> {
    if !c.enabled {
        return None;
    }
    let limits = Limits {
        all: c.max_connections,
        per_address: c.max_connections_per_address,
        requests: c.max_requests_per_second,
        requests_per_address: c.max_requests_per_second_per_address,
    };
    let start = || Server::start(c.ip, c.port, limits, web.clone());
    // A reload just gave the port back; the system may need a moment.
    let mut started = start();
    for _ in 0..10 {
        if !matches!(&started, Err(e) if e.kind() == io::ErrorKind::AddrInUse) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        started = start();
    }
    let started = started.map_err(|e| format!("cannot use {}:{}: {e}", c.ip, c.port));
    match &started {
        Ok(server) => soulshale_plugin::info!(
            "web server on {}, for players: {}",
            server.address(),
            c.url()
        ),
        // The maps are still drawn; the port can be changed with a reload.
        Err(error) => soulshale_plugin::error!("the web server {error}"),
    }
    Some(started)
}
