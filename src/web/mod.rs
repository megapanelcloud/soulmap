//! What the web server answers: the web app, settings and live data. Soul2Web listens,
//! counts the requests and sends the tiles from their folders.

mod answer;
mod responses;

pub use answer::{Body, Request, Response, accepts_gzip};
use responses::{embedded, gzipped, is_known, json_response, own_file};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::UNIX_EPOCH;

use soul2web_api::{Folder, Missing};

use crate::assets::WEB;
use crate::engine::map::{TileUpdate, lock};
use crate::storage::files;

type Shared = Arc<Vec<u8>>;

/// Those who have a map open. Each map has a channel of its own.
pub trait Audience: std::fmt::Debug + Send + Sync {
    /// Sends an event to those who watch now.
    fn tell(&self, channel: &str, event: &str, data: &str);
    /// The same, and keeps it for those who come later.
    fn keep(&self, channel: &str, event: &str, data: &str);
    /// Ends the channel and forgets what it kept.
    fn dismiss(&self, channel: &str);
}

/// A map as the web server sees it.
#[derive(Debug)]
struct SiteMap {
    channel: String,
    folder: PathBuf,
    settings: Vec<u8>,
    players: Mutex<Shared>,
    markers: Mutex<Shared>,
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
    /// The same in a file for Soul2Web to send; `None` when it could not be written.
    textures_file: Option<PathBuf>,
    /// The folder with an admin's own files.
    own_files: PathBuf,
    /// The folder with players' faces.
    heads: PathBuf,
    maps: RwLock<HashMap<String, Arc<SiteMap>>>,
    /// Nobody without one.
    audience: Option<Arc<dyn Audience>>,
}

impl Site {
    /// A site with the web app's settings, the textures and folders.
    pub fn new(
        settings: Vec<u8>,
        textures: &[u8],
        own_files: PathBuf,
        heads: PathBuf,
        audience: Arc<dyn Audience>,
    ) -> Site {
        let textures = Arc::new(files::gzip(textures));
        let mut checksum = flate2::Crc::new();
        checksum.update(&textures);
        let textures_tag = format!("\"{:x}-{:x}\"", checksum.sum(), textures.len());
        // Beside the faces, in the plugin's data. An unchanged file keeps its date, and with it
        // browsers their copy.
        let file = heads.with_file_name("textures.json");
        let written = files::write_changed(&heads.with_file_name("textures.json.gz"), &textures);
        Site {
            settings: Mutex::new(Arc::new(settings)),
            textures,
            textures_tag,
            plain_textures: OnceLock::new(),
            textures_file: written.is_ok().then_some(file),
            own_files,
            heads,
            maps: RwLock::default(),
            audience: Some(audience),
        }
    }

    /// Replaces the web app's settings, which name the maps.
    pub fn set_settings(&self, settings: Vec<u8>) {
        *lock(&self.settings) = Arc::new(settings);
    }

    /// Adds a map: its folder and its settings.
    pub fn add_map(&self, id: &str, folder: &Path, settings: Vec<u8>) {
        let map = Arc::new(SiteMap {
            channel: format!("map:{id}"),
            folder: folder.to_owned(),
            settings,
            players: Mutex::new(Arc::new(br#"{"players":[]}"#.to_vec())),
            markers: Mutex::new(Arc::new(b"{}".to_vec())),
        });
        self.maps_mut().insert(id.to_owned(), Arc::clone(&map));
        self.keep_latest(&map);
    }

    /// Takes a map out: nothing of it is served any more, and its viewers' streams end.
    pub fn remove_map(&self, id: &str) {
        let removed = self.maps_mut().remove(id);
        if let (Some(map), Some(audience)) = (removed, &self.audience) {
            audience.dismiss(&map.channel);
        }
    }

    /// Ends the streams of all maps.
    fn dismiss(&self) {
        if let Some(audience) = &self.audience {
            for map in self.maps().values() {
                audience.dismiss(&map.channel);
            }
        }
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
        if let Some(map) = self.find(map)
            && let Some(audience) = &self.audience
        {
            let (x, z) = (cell.x, cell.z);
            let data = format!(r#"{{"x":{x},"y":{z},"lod":{level}}}"#);
            audience.tell(&map.channel, "tile", &data);
        }
    }

    /// Sets the players of a map.
    pub fn set_players(&self, map: &str, json: String) {
        if let Some(map) = self.find(map) {
            self.set(&map.channel, &map.players, "player", &json);
        }
    }

    /// Sets the markers of a map.
    pub fn set_markers(&self, map: &str, json: String) {
        if let Some(map) = self.find(map) {
            self.set(&map.channel, &map.markers, "marker", &json);
        }
    }

    /// Tells the viewers, when it is new.
    fn set(&self, channel: &str, place: &Mutex<Shared>, event: &str, json: &str) {
        {
            let mut place = lock(place);
            if **place == json.as_bytes() {
                return;
            }
            *place = Arc::new(json.as_bytes().to_vec());
        }
        if let Some(audience) = &self.audience {
            audience.keep(channel, event, json);
        }
    }

    /// Hands the players and markers of a map to the audience for those who come later.
    fn keep_latest(&self, map: &SiteMap) {
        let Some(audience) = &self.audience else {
            return;
        };
        for (event, place) in [("player", &map.players), ("marker", &map.markers)] {
            let json = Arc::clone(&lock(place));
            audience.keep(&map.channel, event, &String::from_utf8_lossy(&json));
        }
    }

    /// The folders and files Soul2Web sends itself, without asking the plugin.
    pub fn folders(&self) -> Vec<Folder> {
        let mut folders = Vec::new();
        for (id, map) in self.maps().iter() {
            let tiles = Folder::new(&format!("/maps/{id}/tiles/"), map.folder.join("tiles"));
            // No tile: the web app draws nothing there.
            folders.push(tiles.precompressed().missing(Missing::Empty));
            if let Some(file) = &self.textures_file {
                let textures = Folder::new(&format!("/maps/{id}/textures.json"), file);
                folders.push(textures.precompressed().missing(Missing::Plugin));
            }
            let heads = Folder::new(&format!("/maps/{id}/assets/playerheads/"), &self.heads);
            folders.push(heads.missing(Missing::Plugin));
        }
        folders
    }

    fn map(&self, map: &SiteMap, path: &str, request: &Request) -> Option<Response> {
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
            "live/sse" => Some(Response::events(&map.channel)),
            _ => None,
        }
    }

    fn textures(&self, request: &Request) -> Response {
        let response = if is_known(request, &self.textures_tag) {
            Response::status(304).with("Content-Type", JSON)
        } else {
            let textures = gzipped(&self.textures, &self.plain_textures, request);
            textures.with("Content-Type", JSON)
        };
        response
            .with("ETag", self.textures_tag.as_str())
            .with("Cache-Control", "no-cache")
    }

    /// The answer to a `GET` or `HEAD` that none of the folders gave.
    pub fn respond(&self, request: &Request) -> Response {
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
pub struct Host {
    site: RwLock<Arc<Site>>,
    /// The audience has forgotten what it kept.
    forgotten: AtomicBool,
}

impl Host {
    /// The site that is served now.
    pub fn site(&self) -> Arc<Site> {
        Arc::clone(&self.site.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Serves another site and ends the streams of the old one. Its channels have the same names,
    /// so what the new site had kept goes with them and is handed over again.
    pub fn replace(&self, site: Site) {
        let mut place = self.site.write().unwrap_or_else(PoisonError::into_inner);
        let old = std::mem::replace(&mut *place, Arc::new(site));
        drop(place);
        old.dismiss();
        self.forgotten();
    }

    /// Has the next [`Host::remind`] hand over the players and markers again.
    pub fn forgotten(&self) {
        self.forgotten.store(true, Ordering::Release);
    }

    /// Hands the players and markers over again if the audience forgot them. Only the thread
    /// that sets them calls this, so that nothing older follows something newer.
    pub fn remind(&self) {
        if self.forgotten.swap(false, Ordering::AcqRel) {
            let site = self.site();
            for map in site.maps().values() {
                site.keep_latest(map);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::grid::Cell;
    use crate::storage::files::tests::TempDir;

    /// What the viewers were told, one line each.
    #[derive(Debug, Default)]
    struct Heard(Mutex<Vec<String>>);

    impl Heard {
        fn say(&self, what: String) {
            lock(&self.0).push(what);
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *lock(&self.0))
        }
    }

    impl Audience for Heard {
        fn tell(&self, channel: &str, event: &str, data: &str) {
            self.say(format!("tell {channel} {event} {data}"));
        }

        fn keep(&self, channel: &str, event: &str, data: &str) {
            self.say(format!("keep {channel} {event} {data}"));
        }

        fn dismiss(&self, channel: &str) {
            self.say(format!("dismiss {channel}"));
        }
    }

    fn site(dir: &TempDir) -> (Site, Arc<Heard>) {
        let root = dir.path();
        let heard = Arc::new(Heard::default());
        let site = Site::new(
            b"{\"maps\":[\"a\"]}".to_vec(),
            b"[]",
            root.join("web"),
            root.join("data/playerheads"),
            Arc::clone(&heard) as Arc<dyn Audience>,
        );
        site.add_map("a", &root.join("maps/a"), b"{\"name\":\"A\"}".to_vec());
        files::write(&root.join("secret.txt"), b"secret").unwrap();
        files::write(&root.join("web/custom.css"), b"body{}").unwrap();
        heard.take();
        (site, heard)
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
            Body::Events(_) => panic!("events"),
        }
    }

    #[test]
    fn folders_serve_tiles_textures_and_faces() {
        let dir = TempDir::new("web-folders");
        let (site, _) = site(&dir);
        let folders = site.folders();
        let find = |at: &str| folders.iter().find(|f| f.at == at).unwrap();
        let tiles = find("/maps/a/tiles/");
        assert!(tiles.precompressed && tiles.missing == Missing::Empty);
        assert_eq!(Path::new(&tiles.path), dir.path().join("maps/a/tiles"));
        let textures = find("/maps/a/textures.json");
        assert!(textures.precompressed);
        let packed = std::fs::read(format!("{}.gz", textures.path)).unwrap();
        assert_eq!(files::gunzip(&packed, 99).unwrap(), b"[]");
        assert_eq!(find("/maps/a/assets/playerheads/").missing, Missing::Plugin);
        assert_eq!(folders.len(), 3);
        site.remove_map("a");
        assert!(site.folders().is_empty());
    }

    #[test]
    fn other_paths_are_unknown() {
        let dir = TempDir::new("web-missing");
        let (site, _) = site(&dir);
        for path in [
            "/maps/b/settings.json",
            "/maps/a/assets/playerheads/../../secret.png",
            "/maps/a/regions.json",
            "/secret.txt",
            "/../secret.txt",
            "/..\\secret.txt",
            "//etc/passwd",
        ] {
            assert_eq!(get(&site, path).status, 404, "{path}");
        }
    }

    #[test]
    fn the_web_app_is_inside_and_own_files_come_first() {
        let dir = TempDir::new("web-app");
        let (site, _) = site(&dir);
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
    fn known_files_are_not_sent_again_and_keep_their_type() {
        let dir = TempDir::new("web-etag");
        let (site, _) = site(&dir);
        for path in ["/custom.css", "/", "/maps/a/textures.json"] {
            let first = get(&site, path);
            let tag = first.header("ETag").unwrap().to_owned();
            let again = site.respond(&Request {
                path: path.to_owned(),
                known: Some(format!("W/{tag}")),
                ..Request::default()
            });
            assert_eq!(again.status, 304, "{path}");
            assert_eq!(
                again.header("Content-Type"),
                first.header("Content-Type"),
                "{path}"
            );
        }
    }

    #[test]
    fn the_embedded_files_are_sorted() {
        assert!(WEB.is_sorted_by_key(|(name, ..)| *name));
        assert!(WEB.iter().any(|(name, ..)| *name == "assets/steve.png"));
    }

    #[test]
    fn settings_and_live_data() {
        let dir = TempDir::new("web-live");
        let (site, heard) = site(&dir);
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
        site.set_players("a", "{\"players\":[1]}".to_owned());
        assert_eq!(
            bytes(get(&site, "/maps/a/live/players.json")),
            b"{\"players\":[1]}"
        );
        site.tile_changed("a", (2, Cell::new(-1, 5)));
        assert_eq!(
            heard.take(),
            [
                "keep map:a player {\"players\":[1]}",
                "tell map:a tile {\"x\":-1,\"y\":5,\"lod\":2}",
            ]
        );
        let events = get(&site, "/maps/a/live/sse");
        assert!(matches!(events.body, Body::Events(channel) if channel == "map:a"));
        assert_eq!(get(&site, "/maps/b/live/sse").status, 404);
    }

    #[test]
    fn viewers_get_the_latest_and_are_let_go() {
        let dir = TempDir::new("web-viewers");
        let host = Host::default();
        let (first, heard) = site(&dir);
        host.replace(first);
        let latest = ["keep map:a player {\"players\":[]}", "keep map:a marker {}"];
        // The old site's channels had the same names: what they kept went with them.
        host.remind();
        assert_eq!(heard.take(), latest);
        host.remind();
        assert!(heard.take().is_empty());
        host.forgotten();
        host.remind();
        assert_eq!(heard.take(), latest);
        host.site()
            .add_map("b", &dir.path().join("maps/b"), b"{}".to_vec());
        assert_eq!(heard.take().len(), 2);
        host.site().remove_map("b");
        host.site().remove_map("b");
        assert_eq!(heard.take(), ["dismiss map:b"]);
        host.replace(Site::default());
        assert_eq!(heard.take(), ["dismiss map:a"]);
    }
}
