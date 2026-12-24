//! Players and markers on the open maps: a thread that asks the server for positions and tells
//! the web server.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{WorldHandle, raw, services};

use crate::config::{Markers, Players};
use crate::engine::map::lock;
use crate::logic::players::{
    Details, OnlinePlayer, Shows, is_shown, needs_details, plain, to_json, uuid_text,
};
use crate::logic::render::mask::Mask;
use crate::logic::{heads, markers, permissions};
use crate::map_config::MapConfig;
use crate::placeholders::PlayerView;
use crate::plugin::faces::fetch_heads;
use crate::web;

/// What the thread needs to know about a map.
#[derive(Clone, Debug)]
pub struct LiveMap {
    /// Its id.
    pub id: String,
    /// Its file.
    pub config: MapConfig,
    /// The spawn of its world.
    pub spawn: Option<[f64; 3]>,
}

/// The maps and worlds the thread looks at; replaced as a whole when a world comes or goes.
#[derive(Debug)]
pub struct Scope {
    /// The maps.
    pub maps: Vec<LiveMap>,
    /// World keys by handle.
    pub worlds: Vec<(WorldHandle, String)>,
}

/// What the thread is given.
pub struct Setup {
    /// `[players]`.
    pub players: Players,
    /// `[markers]`.
    pub markers: Markers,
    /// What it looks at first.
    pub scope: Scope,
    /// Where faces are saved.
    pub heads: PathBuf,
    /// Who is told.
    pub web: Arc<web::Host>,
    /// UUIDs of players who hid themselves.
    pub hidden: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

/// A player's UUID as a key (the SDK's type has no hash).
type Id = u128;

/// What is known about somebody's surroundings, and when it was asked.
type Asked = HashMap<Id, (Details, Instant)>;

fn same(a: WorldHandle, b: WorldHandle) -> bool {
    (a.index, a.generation) == (b.index, b.generation)
}

/// The running thread.
pub struct Live {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// Everybody online as placeholders see them.
    players: Arc<Mutex<HashMap<Id, PlayerView>>>,
    scope: Arc<Mutex<Arc<Scope>>>,
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Live")
    }
}

/// Fills in other plugins' placeholders; colours are removed.
pub fn resolve(player: Option<Uuid>, text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    services::resolve_placeholders(player, text).map_or_else(|_| text.to_owned(), |t| plain(&t))
}

impl Live {
    /// Starts the threads.
    pub fn start(setup: Setup) -> std::io::Result<Live> {
        let stop = Arc::new(AtomicBool::new(false));
        let players = Arc::new(Mutex::new(HashMap::new()));
        let mut threads = Vec::new();
        let (skins, wanted) = channel();
        if setup.players.enabled && setup.players.skin_download {
            let folder = setup.heads.clone();
            let thread = std::thread::Builder::new().name("soulmap-skins".to_owned());
            threads.push(thread.spawn(move || fetch_heads(&folder, &wanted))?);
        }
        let scope = Arc::new(setup.scope);
        let shared = Arc::new(Mutex::new(Arc::clone(&scope)));
        let mut worker = Worker {
            scope,
            shared: Arc::clone(&shared),
            players_rules: setup.players,
            marker_rules: setup.markers,
            web: setup.web,
            hidden: setup.hidden,
            stop: Arc::clone(&stop),
            players: Arc::clone(&players),
            asked: Arc::default(),
            seen: HashMap::new(),
            skins,
        };
        let thread = std::thread::Builder::new().name("soulmap-live".to_owned());
        threads.push(thread.spawn(move || worker.run())?);
        Ok(Live {
            stop,
            threads,
            players,
            scope: shared,
        })
    }

    /// The maps and worlds it looks at.
    pub fn scope(&self) -> Arc<Scope> {
        Arc::clone(&lock(&self.scope))
    }

    /// Looks at other maps and worlds from now on.
    pub fn replace(&self, scope: Scope) {
        *lock(&self.scope) = Arc::new(scope);
        for thread in &self.threads {
            thread.thread().unpark();
        }
    }

    /// Somebody online as placeholders see them.
    pub fn player(&self, player: Uuid) -> Option<PlayerView> {
        lock(&self.players).get(&player.to_u128()).cloned()
    }

    /// The key of a world.
    pub fn world(&self, handle: WorldHandle) -> Option<String> {
        self.scope()
            .worlds
            .iter()
            .find(|(h, _)| same(*h, handle))
            .map(|(_, key)| key.clone())
    }

    /// How many visible players there are, in total and by world.
    pub fn visible(&self) -> (usize, HashMap<String, usize>) {
        let mut worlds: HashMap<String, usize> = HashMap::new();
        for player in lock(&self.players).values().filter(|p| p.visible) {
            *worlds.entry(player.world.clone()).or_default() += 1;
        }
        (worlds.values().sum(), worlds)
    }

    /// Ends the threads. They may wait for the server for a moment, so nobody waits for them.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        for thread in &self.threads {
            thread.thread().unpark();
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    scope: Arc<Scope>,
    shared: Arc<Mutex<Arc<Scope>>>,
    players_rules: Players,
    marker_rules: Markers,
    web: Arc<web::Host>,
    hidden: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    stop: Arc<AtomicBool>,
    players: Arc<Mutex<HashMap<Id, PlayerView>>>,
    asked: Arc<Mutex<Asked>>,
    /// The skin each player was last seen with.
    seen: HashMap<Id, String>,
    skins: Sender<(String, String)>,
}

impl Worker {
    fn run(&mut self) {
        let mut marked: Option<Instant> = None;
        let mut warned = false;
        while !self.stop.load(Ordering::Acquire) {
            let started = Instant::now();
            let scope = Arc::clone(&lock(&self.shared));
            if !Arc::ptr_eq(&scope, &self.scope) {
                self.scope = scope;
                // A new map has its markers at once.
                marked = None;
            }
            if marked.is_none_or(|at| at.elapsed() >= self.marker_rules.interval()) {
                marked = Some(started);
                self.markers();
            }
            if self.players_rules.enabled
                && let Err(error) = self.update()
                && !warned
            {
                // Once: it would come every second.
                warned = true;
                soulshale_plugin::warn!("cannot read the players for the map: {error}");
            }
            std::thread::park_timeout(
                self.players_rules
                    .interval()
                    .saturating_sub(started.elapsed()),
            );
        }
    }

    fn markers(&self) {
        for map in &self.scope.maps {
            let sets = &map.config.marker_sets;
            let mut json = markers::to_json(sets, &|text| resolve(None, text));
            if let (true, Some(spawn)) = (self.marker_rules.spawn, map.spawn)
                && !sets.contains_key("spawn")
                && let Some(json) = json.as_object_mut()
            {
                json.insert("spawn".to_owned(), markers::spawn_set("Spawn", spawn));
            }
            self.web.site().set_markers(&map.id, json.to_string());
        }
    }

    fn update(&mut self) -> Result<()> {
        let positions = Player::positions()?;
        let vanished = raw::values(raw::players::hidden_by_default)?;
        let vanished: HashSet<Id> = vanished.into_iter().map(Uuid::to_u128).collect();
        let mut online: Vec<(Id, OnlinePlayer)> = Vec::new();
        let mut by_world: BTreeMap<u32, (WorldHandle, Vec<(Uuid, Vec3)>)> = BTreeMap::new();
        for place in positions {
            let player = Player::new(place.player);
            // Somebody who left in between.
            let (Ok(name), Ok(info)) = (player.name(), player.info()) else {
                continue;
            };
            let Some((_, world)) = self
                .scope
                .worlds
                .iter()
                .find(|(h, _)| same(*h, place.world))
            else {
                continue;
            };
            let id = place.player.to_u128();
            let uuid = uuid_text(id);
            let hidden =
                (self.hidden)(&uuid) || player.has_permission(permissions::HIDDEN).unwrap_or(true);
            let label = resolve(
                Some(place.player),
                &self.players_rules.name_format.replace("{name}", &name),
            );
            by_world
                .entry(place.world.index)
                .or_insert_with(|| (place.world, Vec::new()))
                .1
                .push((place.player, place.eye));
            online.push((
                id,
                OnlinePlayer {
                    label: if label.trim().is_empty() { name } else { label },
                    world: world.clone(),
                    position: [place.pos.x, place.pos.y, place.pos.z],
                    rotation: [place.yaw, place.pitch],
                    game_mode: info.game_mode,
                    hidden,
                    vanished: vanished.contains(&id),
                    details: self.details(id),
                    uuid,
                },
            ));
        }
        if needs_details(&self.players_rules) {
            self.ask(by_world);
        }
        self.seen
            .retain(|uuid, _| online.iter().any(|(player, _)| player == uuid));
        self.publish(&online);
        Ok(())
    }

    fn publish(&mut self, online: &[(Id, OnlinePlayer)]) {
        let rules = &self.players_rules;
        let scope = Arc::clone(&self.scope);
        let masks: Vec<Mask> = scope
            .maps
            .iter()
            .map(|map| Mask::new(map.config.render_mask.clone()))
            .collect();
        let shows: Vec<Shows<'_>> = scope
            .maps
            .iter()
            .zip(&masks)
            .map(|(map, mask)| Shows {
                world: &map.config.world,
                mask,
            })
            .collect();
        let shown = |player: &OnlinePlayer| is_shown(rules, player, &shows);
        let visible: Vec<&OnlinePlayer> =
            online.iter().map(|(_, p)| p).filter(|p| shown(p)).collect();
        let site = self.web.site();
        for (map, &shows) in scope.maps.iter().zip(&shows) {
            site.set_players(&map.id, to_json(rules, shows, &visible));
        }
        let views = online.iter().map(|(uuid, p)| {
            let visible = shown(p);
            (
                *uuid,
                PlayerView {
                    world: p.world.clone(),
                    position: p.position,
                    visible,
                },
            )
        });
        *lock(&self.players) = views.collect();
        let new: Vec<(Id, String)> = online
            .iter()
            .filter(|(uuid, p)| shown(p) && !self.seen.contains_key(uuid))
            .map(|(uuid, p)| (*uuid, p.uuid.clone()))
            .collect();
        for (player, uuid) in new {
            let url = raw::players::profile_properties(Uuid::from_u128(player))
                .ok()
                .and_then(|p| heads::skin_url(&p));
            if let Some(url) = &url {
                let _ = self.skins.send((uuid, url.clone()));
            }
            self.seen.insert(player, url.unwrap_or_default());
        }
    }

    /// What was asked last, if that is not too long ago.
    fn details(&self, player: Id) -> Option<Details> {
        let asked = lock(&self.asked);
        let limit = self.players_rules.interval() * 5 + Duration::from_secs(5);
        asked
            .get(&player)
            .filter(|(_, at)| at.elapsed() < limit)
            .map(|(details, _)| *details)
    }

    /// Asks the owner of each world about its players; the answers are for the next update.
    fn ask(&self, worlds: BTreeMap<u32, (WorldHandle, Vec<(Uuid, Vec3)>)>) {
        lock(&self.asked).retain(|_, (_, at)| at.elapsed() < Duration::from_secs(600));
        for (world, players) in worlds.into_values() {
            let asked = Arc::clone(&self.asked);
            let task = scheduler::run_on(Owner::World(world), 0, move |ctx| {
                for (player, eye) in players {
                    let entity = ctx.entity(player);
                    // Somebody who left or changed worlds in between.
                    let (Ok(sneaking), Ok(invisible)) = (entity.sneaking(), entity.invisible())
                    else {
                        continue;
                    };
                    let block = |v: f64| v.floor() as i32;
                    let place = BlockPos {
                        x: block(eye.x),
                        y: block(eye.y),
                        z: block(eye.z),
                    };
                    let light = ctx.world(world).light(place).ok();
                    let details = Details {
                        sneaking,
                        invisible,
                        sky_light: light.as_ref().map_or(15, |l| l.sky.min(15) as u8),
                        block_light: light.as_ref().map_or(15, |l| l.block.min(15) as u8),
                    };
                    lock(&asked).insert(player.to_u128(), (details, Instant::now()));
                }
                Ok(())
            });
            // The world is being unloaded.
            let _ = task;
        }
    }
}
