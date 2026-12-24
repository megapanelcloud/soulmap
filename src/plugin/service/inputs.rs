//! Reading what a start needs from disk: map files, resource packs and the client.

use super::*;

pub(super) fn at<T>(path: &Path, result: io::Result<T>) -> std::result::Result<T, String> {
    result.map_err(|error| format!("{}: {error}", path.display()))
}

/// Files of a folder with an extension, sorted by name; none when the folder is not there.
pub(super) fn files_in(folder: &Path, extension: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    paths.retain(|path| extension.is_empty() || path.extension().is_some_and(|e| e == extension));
    paths.sort();
    paths
}

/// Reads the map files, with new ones for worlds that have none.
pub(super) fn read_maps(
    folder: &Path,
    worlds: &[(String, Environment)],
    ignored: &[String],
) -> std::result::Result<Vec<(String, MapConfig)>, String> {
    let mut maps: BTreeMap<String, MapConfig> = BTreeMap::new();
    for path in files_in(folder, "toml") {
        let id = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !is_map_id(&id) {
            return Err(format!(
                "{}: the name of a map's file may only have a-z, 0-9, _ and -",
                path.display()
            ));
        }
        let text = at(&path, std::fs::read_to_string(&path))?;
        let config = MapConfig::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        maps.insert(id, config);
    }
    for (i, (world, environment)) in worlds.iter().enumerate() {
        if ignored.contains(world) || maps.values().any(|map| map.world == *world) {
            continue;
        }
        let mut id = id_for_world(world);
        // Another world's map has the name already.
        while maps.contains_key(&id) {
            id.truncate(60);
            id.push_str("-2");
        }
        let text = template(world, *environment, i as i32 * 10);
        let path = folder.join(format!("{id}.toml"));
        at(&path, files::write(&path, text.as_bytes()))?;
        maps.insert(id, MapConfig::parse(&text)?);
    }
    let mut maps: Vec<(String, MapConfig)> = maps.into_iter().collect();
    maps.sort_by_key(|(_, map)| map.sorting);
    Ok(maps)
}

/// The last release that changed what is drawn. Set it to the new version when tiles of the one
/// before may not be kept; an update across it draws the maps again.
const DRAWN_SINCE: &str = "0.2.1";

/// A number that changes with the resource packs and the client.
pub(super) fn fingerprint(paths: &[PathBuf]) -> u64 {
    let mut hash = Hasher::default();
    hash.write_str(DRAWN_SINCE);
    hash.write(EXTENSIONS.iter().map(|(_, bytes)| bytes.len() as u64).sum());
    for path in paths {
        hash_files(path, &mut hash);
    }
    hash.finish()
}

/// Name, size and time of a file, or of everything in a folder.
pub(super) fn hash_files(path: &Path, hash: &mut Hasher) {
    hash.write_str(&path.file_name().unwrap_or_default().to_string_lossy());
    if path.is_dir() {
        let inside = files_in(path, "");
        hash.write(inside.len() as u64);
        // A link could lead back to a folder around it.
        for path in inside.iter().filter(|p| !(p.is_symlink() && p.is_dir())) {
            hash_files(path, hash);
        }
    } else if let Ok(metadata) = std::fs::metadata(path) {
        let time = metadata.modified().ok();
        let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        hash.write(metadata.len());
        hash.write(time.map_or(0, |t| t.as_secs()));
    }
}

/// What the resource packs and the client have.
#[derive(Debug)]
pub(super) struct Loaded {
    pub(super) resources: Arc<Resources>,
    pub(super) fingerprint: u64,
    /// Whether worlds of a dimension type have a sky.
    pub(super) skylight: HashMap<String, bool>,
}

/// Loads models and textures: an admin's packs over BlueMap's extensions over the client.
pub(super) fn load_resources(folder: &Path, client: &Path) -> std::result::Result<Loaded, String> {
    let mut paths = files_in(&folder.join("packs"), "");
    // As in the game's list, the last one by name lies on top.
    paths.reverse();
    paths.retain(|p| p.is_dir() || p.extension().is_some_and(|e| e == "zip" || e == "jar"));
    let mut packs = Vec::new();
    for path in &paths {
        packs.push(at(path, Pack::open(path))?);
    }
    packs.push(Pack::embedded("extensions", EXTENSIONS));
    let jar = at(client, Pack::open(client))?;
    let version = jar.read("version.json").and_then(|b| parse_json(&b));
    let format = version.and_then(|v| v["pack_version"]["resource_major"].as_u64());
    let format = format.ok_or_else(|| format!("{} is no Minecraft client", client.display()))?;
    packs.push(jar);
    paths.push(client.to_owned());
    let packs = Packs::new(packs, format as u32);
    let skylight = packs
        .keys("data", "dimension_type", ".json")
        .into_iter()
        .filter_map(|kind| {
            let json = packs.json(&key_path("data", "dimension_type", &kind, ".json"))?;
            Some((kind, json["has_skylight"].as_bool()?))
        });
    let skylight = skylight.collect();

    let path = folder.join("data/textures.json");
    let gallery = std::fs::read(&path)
        .ok()
        .and_then(|json| Gallery::parse(&json));
    let resources = Resources::load(&packs, gallery.unwrap_or_default());
    if resources.is_empty() {
        return Err(format!("{} has no block models", client.display()));
    }
    at(&path, files::write(&path, &resources.gallery.to_json()))?;
    Ok(Loaded {
        resources: Arc::new(resources),
        fingerprint: fingerprint(&paths),
        skylight,
    })
}
