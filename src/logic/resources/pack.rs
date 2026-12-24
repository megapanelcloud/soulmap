//! The files of resource packs: folders, zips (the client jar is one) and the extensions built
//! into the plugin, with the overlays of their `pack.mcmeta`, in order of priority.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;
use zip::ZipArchive;

/// The largest file read from a pack: a broken or hostile zip may claim any size.
const MAX_FILE: u64 = 32 << 20;

enum Source {
    Folder(PathBuf),
    Zip(Mutex<ZipArchive<BufReader<File>>>),
    Embedded(&'static [(&'static str, &'static [u8])]),
}

/// One pack: its file names, and where to read them.
pub struct Pack {
    /// What logs call it.
    pub name: String,
    source: Source,
    /// Every file by its path, sorted.
    files: BTreeMap<String, usize>,
}

impl std::fmt::Debug for Pack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pack({}, {} files)", self.name, self.files.len())
    }
}

/// Whether a link in `dir` leads to `dir` itself or to a folder around it.
fn leads_up(link: &Path, dir: &Path) -> bool {
    match (fs::canonicalize(link), fs::canonicalize(dir)) {
        (Ok(target), Ok(dir)) => dir.starts_with(target),
        _ => true,
    }
}

fn walk(root: &Path, dir: &Path, depth: u32, out: &mut Vec<String>) -> io::Result<()> {
    // Links may form loops; no pack is this deep.
    if depth > 24 {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            // A link to a folder around it would list the same files over and over.
            if !(path.is_symlink() && leads_up(&path, dir)) {
                walk(root, &path, depth + 1, out)?;
            }
        } else if let Some(name) = path.strip_prefix(root).ok().and_then(Path::to_str) {
            out.push(name.replace('\\', "/"));
        }
    }
    Ok(())
}

impl Pack {
    /// Opens a folder or a zip file.
    pub fn open(path: &Path) -> io::Result<Pack> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            let mut names = Vec::new();
            walk(path, path, 0, &mut names)?;
            return Ok(Pack {
                name,
                source: Source::Folder(path.to_owned()),
                files: names.into_iter().zip(0..).collect(),
            });
        }
        let zip = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(io::Error::other)?;
        let files = (0..zip.len())
            .filter_map(|i| Some((zip.name_for_index(i)?.to_owned(), i)))
            .filter(|(name, _)| !name.ends_with('/'))
            .collect();
        Ok(Pack {
            name,
            source: Source::Zip(Mutex::new(zip)),
            files,
        })
    }

    /// The files built into the plugin.
    pub fn embedded(name: &str, files: &'static [(&'static str, &'static [u8])]) -> Pack {
        Pack {
            name: name.to_owned(),
            source: Source::Embedded(files),
            files: files
                .iter()
                .zip(0..)
                .map(|(&(name, _), i)| (name.to_owned(), i))
                .collect(),
        }
    }

    /// Reads a file; `None` when the pack does not have it or it cannot be read.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let &index = self.files.get(path)?;
        let mut out = Vec::new();
        match &self.source {
            Source::Embedded(files) => out.extend_from_slice(files.get(index)?.1),
            // The name comes from listing the folder, never from a pack's content.
            Source::Folder(root) => {
                File::open(root.join(path))
                    .ok()?
                    .take(MAX_FILE)
                    .read_to_end(&mut out)
                    .ok()?;
            }
            Source::Zip(zip) => {
                let mut zip = zip.lock().ok()?;
                let file = zip.by_index(index).ok()?;
                file.take(MAX_FILE).read_to_end(&mut out).ok()?;
            }
        }
        Some(out)
    }

    /// The file names that start with `prefix`.
    fn list<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        self.files
            .range(prefix.to_owned()..)
            .map(|(name, _)| name.as_str())
            .take_while(move |name| name.starts_with(prefix))
    }

    /// The overlay folders of `pack.mcmeta` for a pack format, most important first.
    fn overlays(&self, format: u32) -> Vec<String> {
        let Some(meta) = self
            .read("pack.mcmeta")
            .and_then(|bytes| parse_json(&bytes))
        else {
            return Vec::new();
        };
        let entries = meta["overlays"]["entries"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        entries
            .iter()
            .rev()
            .filter(|entry| overlay_includes(entry, format))
            .filter_map(|entry| entry["directory"].as_str())
            .map(|dir| format!("{}/", dir.trim_matches('/')))
            .collect()
    }
}

/// Whether an overlay applies to a pack format: `min_format` and `max_format` (a number or
/// `[major, minor]`), else `formats` (a number, a range or `{min_inclusive, max_inclusive}`).
fn overlay_includes(entry: &Value, format: u32) -> bool {
    let format = i64::from(format);
    let major = |v: &Value| v.as_i64().or_else(|| v.get(0)?.as_i64());
    if let (Some(min), Some(max)) = (major(&entry["min_format"]), major(&entry["max_format"])) {
        return (min..=max).contains(&format);
    }
    let formats = &entry["formats"];
    let (min, max) = match formats {
        Value::Number(_) => (formats.as_i64(), formats.as_i64()),
        Value::Array(range) => (
            range.first().and_then(Value::as_i64),
            range.get(1).and_then(Value::as_i64),
        ),
        _ => (
            formats["min_inclusive"].as_i64(),
            formats["max_inclusive"].as_i64(),
        ),
    };
    (min.unwrap_or(i64::MIN)..=max.unwrap_or(i64::MAX)).contains(&format)
}

/// Reads JSON as packs have it: a byte order mark is skipped.
pub fn parse_json(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).ok()
}

/// Several packs as one: every overlay and pack root, most important first.
#[derive(Debug)]
pub struct Packs {
    packs: Vec<Pack>,
    /// Pack and folder of each layer.
    layers: Vec<(usize, String)>,
}

impl Packs {
    /// Stacks packs, the most important first, for a resource pack format.
    pub fn new(packs: Vec<Pack>, format: u32) -> Packs {
        let layers = packs
            .iter()
            .enumerate()
            .flat_map(|(i, pack)| {
                let roots = pack.overlays(format).into_iter().chain([String::new()]);
                roots.map(move |root| (i, root)).collect::<Vec<_>>()
            })
            .collect();
        Packs { packs, layers }
    }

    /// The most important version of a file.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.read_all(path).next()
    }

    /// Every version of a file, the most important first.
    pub fn read_all<'a>(&'a self, path: &'a str) -> impl Iterator<Item = Vec<u8>> + 'a {
        self.layers
            .iter()
            .filter_map(move |(pack, root)| self.packs.get(*pack)?.read(&format!("{root}{path}")))
    }

    /// The most important version of a JSON file.
    pub fn json(&self, path: &str) -> Option<Value> {
        parse_json(&self.read(path)?)
    }

    /// The namespaces with files below `<kind>/<namespace>/`, `kind` being `assets` or `data`.
    fn namespaces(&self, kind: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for (pack, root) in &self.layers {
            let prefix = format!("{root}{kind}/");
            for name in self
                .packs
                .get(*pack)
                .into_iter()
                .flat_map(|p| p.list(&prefix))
            {
                let Some((namespace, _)) = name[prefix.len()..].split_once('/') else {
                    continue;
                };
                if !found.iter().any(|n| n == namespace) {
                    found.push(namespace.to_owned());
                }
            }
        }
        found
    }

    /// The keys (`namespace:path`) of every file `<kind>/<namespace>/<folder>/<path><suffix>`.
    pub fn keys(&self, kind: &str, folder: &str, suffix: &str) -> Vec<String> {
        let mut keys = std::collections::BTreeSet::new();
        for namespace in self.namespaces(kind) {
            for (pack, root) in &self.layers {
                let prefix = format!("{root}{kind}/{namespace}/{folder}/");
                for name in self
                    .packs
                    .get(*pack)
                    .into_iter()
                    .flat_map(|p| p.list(&prefix))
                {
                    if let Some(path) = name[prefix.len()..].strip_suffix(suffix) {
                        keys.insert(format!("{namespace}:{path}"));
                    }
                }
            }
        }
        keys.into_iter().collect()
    }

    /// Every version of `<kind>/<namespace>/<file>` in every namespace.
    pub fn read_in_namespaces(&self, kind: &str, file: &str) -> Vec<Vec<u8>> {
        self.namespaces(kind)
            .iter()
            .flat_map(|namespace| {
                let path = format!("{kind}/{namespace}/{file}");
                self.read_all(&path).collect::<Vec<_>>()
            })
            .collect()
    }
}

/// A key with its namespace: `stone` becomes `minecraft:stone`.
pub fn key(text: &str) -> String {
    if text.contains(':') {
        text.to_owned()
    } else {
        format!("minecraft:{text}")
    }
}

/// The path of a key's file: `<kind>/<namespace>/<folder>/<path><suffix>`.
pub fn key_path(kind: &str, folder: &str, key: &str, suffix: &str) -> String {
    let (namespace, path) = key.split_once(':').unwrap_or(("minecraft", key));
    format!("{kind}/{namespace}/{folder}/{path}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    static FIRST: &[(&str, &[u8])] = &[
        (
            "assets/minecraft/blockstates/stone.json",
            b"{\"from\":\"root\"}",
        ),
        (
            "new/assets/minecraft/blockstates/stone.json",
            b"{\"from\":\"new\"}",
        ),
        ("newer/assets/other/blockstates/sub/x.json", b"{}"),
        (
            "old/assets/minecraft/blockstates/stone.json",
            b"{\"from\":\"old\"}",
        ),
        (
            "pack.mcmeta",
            br#"{"overlays":{"entries":[
                {"formats":{"max_inclusive":85},"directory":"old"},
                {"formats":[90,120],"directory":"new"},
                {"min_format":[100,0],"max_format":110,"directory":"newer"}]}}"#,
        ),
    ];
    static SECOND: &[(&str, &[u8])] = &[
        (
            "assets/minecraft/blockstates/dirt.json",
            b"\xEF\xBB\xBF{\"from\":\"second\"}",
        ),
        (
            "assets/minecraft/blockstates/stone.json",
            b"{\"from\":\"second\"}",
        ),
    ];

    fn packs(format: u32) -> Packs {
        Packs::new(
            vec![Pack::embedded("a", FIRST), Pack::embedded("b", SECOND)],
            format,
        )
    }

    fn from(packs: &Packs, block: &str) -> String {
        let path = key_path("assets", "blockstates", &key(block), ".json");
        packs.json(&path).unwrap()["from"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn overlays_apply_to_their_formats_and_win() {
        assert_eq!(from(&packs(104), "stone"), "new");
        assert_eq!(from(&packs(80), "stone"), "old");
        assert_eq!(from(&packs(86), "stone"), "root");
        assert_eq!(from(&packs(104), "dirt"), "second");
    }

    #[test]
    fn keys_come_from_every_layer_once() {
        let keys = packs(104).keys("assets", "blockstates", ".json");
        assert_eq!(keys, ["minecraft:dirt", "minecraft:stone", "other:sub/x"]);
        assert_eq!(packs(80).keys("assets", "blockstates", ".json").len(), 2);
    }

    #[test]
    fn folders_and_zips_read_the_same() {
        let dir = std::env::temp_dir().join(format!("soulmap-pack-{}", std::process::id()));
        fs::create_dir_all(dir.join("assets/x/models")).unwrap();
        fs::write(dir.join("assets/x/models/a.json"), "{}").unwrap();
        let zip_path = dir.join("pack.zip");
        let mut zip = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        zip.start_file(
            "assets/x/models/a.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        io::Write::write_all(&mut zip, b"{}").unwrap();
        zip.finish().unwrap();
        for path in [&dir, &zip_path] {
            let pack = Pack::open(path).unwrap();
            assert_eq!(pack.read("assets/x/models/a.json").unwrap(), b"{}");
            assert_eq!(pack.read("assets/x/models/../models/a.json"), None);
            assert_eq!(pack.list("assets/").count(), 1);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_back_up_are_not_followed() {
        let dir = crate::storage::files::tests::TempDir::new("pack-links");
        let root = dir.path();
        crate::storage::files::write(&root.join("assets/a.json"), b"{}").unwrap();
        for name in ["one", "two"] {
            std::os::unix::fs::symlink(root, root.join("assets").join(name)).unwrap();
        }
        let pack = Pack::open(root).unwrap();
        assert_eq!(pack.files.keys().collect::<Vec<_>>(), ["assets/a.json"]);
    }
}
