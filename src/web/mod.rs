//! What the web server answers: the web app, tiles and live data.

pub mod http;
mod responses;
mod viewers;

use responses::{embedded, from_disk, gzipped, is_known, json_response, own_file, tile_response};
use viewers::Viewer;

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{
    Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak,
};
use std::time::{Duration, UNIX_EPOCH};

use http::{Body, Handler, Request, Response};

use crate::assets::WEB;
use crate::engine::lowres::LODS;
use crate::engine::map::{TileUpdate, lock};
use crate::logic::grid::{cell_path, parse_cell_path};
use crate::storage::files;
/// Viewers with live events, over all maps.
const MAX_VIEWERS: usize = 4096;

type Shared = Arc<Vec<u8>>;

/// A map as the web server sees it.
#[derive(Debug)]
struct SiteMap {
    folder: PathBuf,
    settings: Vec<u8>,
    players: Mutex<Shared>,
    markers: Mutex<Shared>,
    viewers: Mutex<Vec<Viewer>>,
}

/// Everything that is served; replaced as a whole on a reload. Maps of worlds that come and go
/// are added and taken out while it runs.
#[derive(Debug, Default)]
pub struct Site {
    settings: Mutex<Shared>,
    /// `textures.json`, gzipped; the same for every map.
    textures: Arc<Vec<u8>>,
    /// Its ETag.
    textures_tag: String,
    /// The same unpacked, for the first client that cannot read gzip.
    plain_textures: OnceLock<Arc<Vec<u8>>>,
    /// The folder with an admin's own files.
    own_files: PathBuf,
    /// The folder with players' faces.
    heads: PathBuf,
    maps: RwLock<HashMap<String, Arc<SiteMap>>>,
}

impl Site {
    /// A site with the web app's settings, the textures and folders.
    pub fn new(settings: Vec<u8>, textures: &[u8], own_files: PathBuf, heads: PathBuf) -> Site {
        let textures = Arc::new(files::gzip(textures));
        let mut checksum = flate2::Crc::new();
        checksum.update(&textures);
        let textures_tag = format!("\"{:x}-{:x}\"", checksum.sum(), textures.len());
        Site {
            settings: Mutex::new(Arc::new(settings)),
            textures,
            textures_tag,
            plain_textures: OnceLock::new(),
            own_files,
            heads,
            maps: RwLock::default(),
        }
    }

    /// Replaces the web app's settings, which name the maps.
    pub fn set_settings(&self, settings: Vec<u8>) {
        *lock(&self.settings) = Arc::new(settings);
    }

    /// Adds a map: its folder and its settings.
    pub fn add_map(&self, id: &str, folder: &Path, settings: Vec<u8>) {
        let map = SiteMap {
            folder: folder.to_owned(),
            settings,
            players: Mutex::new(Arc::new(br#"{"players":[]}"#.to_vec())),
            markers: Mutex::new(Arc::new(b"{}".to_vec())),
            viewers: Mutex::new(Vec::new()),
        };
        self.maps_mut().insert(id.to_owned(), Arc::new(map));
    }

    /// Takes a map out: nothing of it is served any more, and its viewers' streams end.
    pub fn remove_map(&self, id: &str) {
        self.maps_mut().remove(id);
    }

    fn maps_mut(&self) -> RwLockWriteGuard<'_, HashMap<String, Arc<SiteMap>>> {
        self.maps.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn maps(&self) -> RwLockReadGuard<'_, HashMap<String, Arc<SiteMap>>> {
        self.maps.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, id: &str) -> Option<Arc<SiteMap>> {
        self.maps().get(id).map(Arc::clone)
    }

    /// Tells viewers of a map that a tile has new content.
    pub fn tile_changed(&self, map: &str, (level, cell): TileUpdate) {
        if let Some(map) = self.find(map) {
            let (x, z) = (cell.x, cell.z);
            map.send("tile", &format!(r#"{{"x":{x},"y":{z},"lod":{level}}}"#));
        }
    }

    /// Sets the players of a map.
    pub fn set_players(&self, map: &str, json: String) {
        if let Some(map) = self.find(map) {
            map.set(&map.players, "player", json);
        }
    }

    /// Sets the markers of a map.
    pub fn set_markers(&self, map: &str, json: String) {
        if let Some(map) = self.find(map) {
            map.set(&map.markers, "marker", json);
        }
    }

    /// Viewers that get live events.
    pub fn viewers(&self) -> usize {
        let here = |viewer: &&Viewer| viewer.connection.strong_count() > 0;
        self.maps()
            .values()
            .map(|map| lock(&map.viewers).iter().filter(here).count())
            .sum()
    }

    fn map(&self, map: &SiteMap, path: &str, request: &Request) -> Option<Response> {
        if let Some(tile) = path.strip_prefix("tiles/") {
            return Some(tile_response(map, tile, request));
        }
        if let Some(head) = path.strip_prefix("assets/playerheads/") {
            let is_uuid =
                |id: &str| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
            let id = head.strip_suffix(".png").filter(|id| is_uuid(id))?;
            return from_disk(
                &self.heads.join(format!("{id}.png")),
                "image/png",
                false,
                request,
            );
        }
        let live = |json: &Mutex<Shared>| {
            let json = Vec::clone(&lock(json));
            json_response(json, request).with("Cache-Control", "no-store")
        };
        match path {
            "settings.json" => {
                Some(json_response(map.settings.clone(), request).with("Cache-Control", "no-cache"))
            }
            "textures.json" => Some(self.textures(request)),
            "live/players.json" => Some(live(&map.players)),
            "live/markers.json" => Some(live(&map.markers)),
            "live/sse" => Some(if self.viewers() < MAX_VIEWERS {
                map.stream()
            } else {
                Response::status(503)
            }),
            _ => None,
        }
    }

    fn textures(&self, request: &Request) -> Response {
        let response = if is_known(request, &self.textures_tag) {
            Response::status(304)
        } else {
            let textures = gzipped(&self.textures, &self.plain_textures, request);
            textures.with("Content-Type", JSON)
        };
        response
            .with("ETag", self.textures_tag.as_str())
            .with("Cache-Control", "no-cache")
    }

    fn respond(&self, request: &Request) -> Response {
        let path = request.path.trim_start_matches('/');
        if path == "settings.json" {
            let settings = Vec::clone(&lock(&self.settings));
            let response = json_response(settings, request);
            return response.with("Cache-Control", "no-cache");
        }
        if let Some((id, rest)) = path.strip_prefix("maps/").and_then(|p| p.split_once('/'))
            && let Some(map) = self.find(id)
            && let Some(response) = self.map(&map, rest, request)
        {
            return response;
        }
        let path = if path.is_empty() { "index.html" } else { path };
        own_file(&self.own_files, path, request)
            .or_else(|| embedded(path, request))
            .unwrap_or_else(|| Response::status(404))
    }
}

const JSON: &str = "application/json";

/// The site that is served now.
#[derive(Debug, Default)]
pub struct Host(RwLock<Arc<Site>>);

impl Host {
    /// The site that is served now.
    pub fn site(&self) -> Arc<Site> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Serves another site. Streams of the old one end once nothing uses it.
    pub fn replace(&self, site: Site) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(site);
    }
}

impl Handler for Host {
    fn handle(&self, request: &Request) -> Response {
        self.site().respond(request)
    }
}

#[cfg(test)]
mod tests {
    use super::viewers::{BACKLOG, stream};
    use super::*;
    use crate::logic::grid::Cell;
    use crate::storage::files::tests::TempDir;

    fn site(dir: &TempDir) -> Site {
        let root = dir.path();
        let site = Site::new(
            b"{\"maps\":[\"a\"]}".to_vec(),
            b"[]",
            root.join("web"),
            root.join("heads"),
        );
        site.add_map("a", &root.join("maps/a"), b"{\"name\":\"A\"}".to_vec());
        files::write(
            &root.join("maps/a/tiles/0/x-1/2/z3.prbm.gz"),
            &files::gzip(b"tile"),
        )
        .unwrap();
        files::write(&root.join("maps/a/tiles/1/x0/z0.png"), b"png").unwrap();
        files::write(&root.join("secret.txt"), b"secret").unwrap();
        files::write(&root.join("web/custom.css"), b"body{}").unwrap();
        site
    }

    fn get(site: &Site, path: &str) -> Response {
        site.respond(&Request {
            path: path.to_owned(),
            gzip: true,
            ..Request::default()
        })
    }

    fn bytes(response: Response) -> Vec<u8> {
        match response.body {
            Body::Bytes(bytes) => bytes,
            Body::Static(bytes) => bytes.to_vec(),
            Body::Shared(bytes) => bytes.to_vec(),
            Body::File(mut file, _) => {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
                bytes
            }
            Body::Stream(_) => panic!("a stream"),
        }
    }

    #[test]
    fn tiles_are_served_packed_or_not() {
        let dir = TempDir::new("web-tiles");
        let site = site(&dir);
        let path = "/maps/a/tiles/0/x-1/2/z3.prbm";
        let packed = get(&site, path);
        assert_eq!(packed.header("Content-Encoding"), Some("gzip"));
        assert_eq!(files::gunzip(&bytes(packed), 100).unwrap(), b"tile");
        let plain = site.respond(&Request {
            path: path.to_owned(),
            ..Request::default()
        });
        assert!(plain.header("Content-Encoding").is_none());
        assert_eq!(bytes(plain), b"tile");
        assert_eq!(bytes(get(&site, "/maps/a/tiles/1/x0/z0.png")), b"png");
    }

    #[test]
    fn known_tiles_are_not_sent_again() {
        let dir = TempDir::new("web-etag");
        let site = site(&dir);
        let path = "/maps/a/tiles/1/x0/z0.png".to_owned();
        let tag = get(&site, &path).header("ETag").unwrap().to_owned();
        let again = Request {
            path,
            known: Some(format!("W/{tag}")),
            ..Request::default()
        };
        assert_eq!(site.respond(&again).status, 304);
    }

    #[test]
    fn missing_tiles_are_empty_and_other_paths_unknown() {
        let dir = TempDir::new("web-missing");
        let site = site(&dir);
        for (path, status) in [
            ("/maps/a/tiles/0/x5/z5.prbm", 204),
            ("/maps/a/tiles/2/x5/z5.png", 204),
            ("/maps/a/tiles/4/x5/z5.png", 404),
            ("/maps/a/tiles/0/x5/z5.png", 404),
            ("/maps/a/tiles/0/../../../secret.txt", 404),
            ("/maps/b/settings.json", 404),
            ("/maps/a/assets/playerheads/../../secret.png", 404),
            ("/maps/a/regions.json", 404),
            ("/secret.txt", 404),
            ("/../secret.txt", 404),
            ("/..\\secret.txt", 404),
            ("//etc/passwd", 404),
        ] {
            assert_eq!(get(&site, path).status, status, "{path}");
        }
    }

    #[test]
    fn the_web_app_is_inside_and_own_files_come_first() {
        let dir = TempDir::new("web-app");
        let site = site(&dir);
        let index = get(&site, "/");
        assert_eq!(
            index.header("Content-Type"),
            Some("text/html; charset=utf-8")
        );
        let html = files::gunzip(&bytes(index), 1 << 20).unwrap();
        let html = String::from_utf8(html).unwrap();
        assert!(html.contains("<title>SoulMap</title>"));
        // Everything the page names is there.
        for name in html.split(['"']).filter_map(|part| part.strip_prefix("./")) {
            assert_eq!(get(&site, &format!("/{name}")).status, 200, "{name}");
        }
        assert_eq!(bytes(get(&site, "/custom.css")), b"body{}");
        files::write(&dir.path().join("web/index.html"), b"mine").unwrap();
        assert_eq!(bytes(get(&site, "/")), b"mine");
    }

    #[test]
    fn the_embedded_files_are_sorted() {
        assert!(WEB.is_sorted_by_key(|(name, ..)| *name));
        assert!(WEB.iter().any(|(name, ..)| *name == "assets/steve.png"));
    }

    #[test]
    fn settings_and_live_data() {
        let dir = TempDir::new("web-live");
        let site = site(&dir);
        assert_eq!(bytes(get(&site, "/settings.json")), b"{\"maps\":[\"a\"]}");
        assert_eq!(
            bytes(get(&site, "/maps/a/settings.json")),
            b"{\"name\":\"A\"}"
        );
        assert_eq!(
            files::gunzip(&bytes(get(&site, "/maps/a/textures.json")), 99).unwrap(),
            b"[]"
        );
        assert_eq!(
            bytes(get(&site, "/maps/a/live/players.json")),
            b"{\"players\":[]}"
        );
        site.set_players("a", "{\"players\":[1]}".to_owned());
        assert_eq!(
            bytes(get(&site, "/maps/a/live/players.json")),
            b"{\"players\":[1]}"
        );
    }

    #[test]
    fn viewers_get_events_until_the_site_is_replaced() {
        let dir = TempDir::new("web-sse");
        let host = Host::default();
        host.replace(site(&dir));
        let request = Request {
            path: "/maps/a/live/sse".to_owned(),
            ..Request::default()
        };
        let response = host.handle(&request);
        assert_eq!(response.header("Content-Type"), Some("text/event-stream"));
        assert_eq!(host.site().viewers(), 1);
        host.site().tile_changed("a", (2, Cell::new(-1, 5)));
        host.site().set_players("a", "[1]".to_owned());
        host.site().set_players("a", "[1]".to_owned());
        host.replace(Site::default());
        let Body::Stream(run) = response.body else {
            panic!("no stream")
        };
        let mut out = Vec::new();
        run(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("event: tile\ndata: {\"x\":-1,\"y\":5,\"lod\":2}\n\n"));
        assert_eq!(text.matches("event: player\ndata: [1]\n\n").count(), 1);
        assert_eq!(host.site().viewers(), 0);
    }

    #[test]
    fn a_map_comes_and_goes_without_the_others_noticing() {
        let dir = TempDir::new("web-worlds");
        let host = Host::default();
        host.replace(site(&dir));
        let stream = |map: &str| {
            host.handle(&Request {
                path: format!("/maps/{map}/live/sse"),
                ..Request::default()
            })
        };
        let first = stream("a");
        let site = host.site();
        site.add_map("b", &dir.path().join("maps/b"), b"{}".to_vec());
        site.set_settings(b"{\"maps\":[\"a\",\"b\"]}".to_vec());
        assert_eq!(
            bytes(get(&site, "/settings.json")),
            b"{\"maps\":[\"a\",\"b\"]}"
        );
        let second = stream("b");
        assert_eq!(site.viewers(), 2);

        site.remove_map("b");
        assert_eq!(get(&site, "/maps/b/settings.json").status, 404);
        assert_eq!(site.viewers(), 1);
        // The stream of the map that is gone ends; the other one still hears.
        let Body::Stream(run) = second.body else {
            panic!("no stream")
        };
        run(&mut Vec::new()).unwrap();
        site.set_players("a", "[1]".to_owned());
        host.replace(Site::default());
        drop(site);
        let Body::Stream(run) = first.body else {
            panic!("no stream")
        };
        let mut out = Vec::new();
        run(&mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("data: [1]"));
    }

    #[test]
    fn viewers_who_left_are_not_counted() {
        let dir = TempDir::new("web-left");
        let site = site(&dir);
        let (first, second) = (
            get(&site, "/maps/a/live/sse"),
            get(&site, "/maps/a/live/sse"),
        );
        assert_eq!(site.viewers(), 2);
        drop(first);
        assert_eq!(site.viewers(), 1);
        drop(second);
        let _third = get(&site, "/maps/a/live/sse");
        assert_eq!(lock(&site.maps()["a"].viewers).len(), 1);
    }

    #[test]
    fn slow_viewers_are_dropped() {
        let dir = TempDir::new("web-slow");
        let site = site(&dir);
        let _response = get(&site, "/maps/a/live/sse");
        for i in 0..=BACKLOG as i32 {
            site.tile_changed("a", (0, Cell::new(i, 0)));
        }
        assert_eq!(site.viewers(), 0);
    }

    #[test]
    fn quiet_streams_stay_alive() {
        let (sender, receiver) = sync_channel::<Arc<str>>(1);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(sender);
        });
        let mut out = Vec::new();
        stream(&mut out, &receiver, Duration::from_millis(10)).unwrap();
        thread.join().unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\n:\n\n"));
    }
}
