//! Gets the Minecraft client from Mojang (its models and textures draw the map).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha1::{Digest, Sha1};
use zip::ZipArchive;

use crate::logic::resources::pack::parse_json;
use crate::storage::files;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
/// The most that is read of a list, and of the client.
const LIST_LIMIT: u64 = 16 << 20;
const CLIENT_LIMIT: u64 = 256 << 20;
/// How long the client may take, and anything small.
const CLIENT_TIME: Duration = Duration::from_secs(600);
const SMALL_TIME: Duration = Duration::from_secs(30);

/// Reads an address, at most so many bytes. Tests answer from memory.
pub type Fetch<'a> = &'a dyn Fn(&str, u64) -> Result<Vec<u8>, String>;

/// Reads an address over the network.
pub fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(if limit > LIST_LIMIT {
            CLIENT_TIME
        } else {
            SMALL_TIME
        }))
        // Also for where it is sent on to.
        .https_only(true)
        .user_agent(concat!("SoulMap/", env!("CARGO_PKG_VERSION")))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let body = response.body_mut().with_config().limit(limit).read_to_vec();
    body.map_err(|e| format!("{url}: {e}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn list(fetch: Fetch<'_>, url: &str) -> Result<Value, String> {
    parse_json(&fetch(url, LIST_LIMIT)?).ok_or_else(|| format!("{url}: no JSON"))
}

/// The client of a version in `folder`, whether or not it is there.
pub fn client_path(folder: &Path, version: &str) -> PathBuf {
    let safe = |c: char| {
        if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
            c
        } else {
            '_'
        }
    };
    folder.join(format!(
        "client-{}.jar",
        version.chars().map(safe).collect::<String>()
    ))
}

/// Whether the client is there and can be opened; a broken one is downloaded again.
pub fn is_whole(client: &Path) -> bool {
    File::open(client).is_ok_and(|file| ZipArchive::new(file).is_ok())
}

/// Downloads the client of a version and checks it against Mojang's list.
pub fn download_client(folder: &Path, version: &str, fetch: Fetch<'_>) -> Result<PathBuf, String> {
    let manifest = list(fetch, MANIFEST)?;
    let entry = manifest["versions"]
        .as_array()
        .and_then(|versions| versions.iter().find(|v| v["id"] == version))
        .ok_or_else(|| format!("Mojang does not list Minecraft {version}"))?;
    let details = entry["url"]
        .as_str()
        .ok_or("Mojang's list has no address for the version")?;
    if !details.starts_with("https://") {
        return Err(format!("the version's address is not https: {details}"));
    }
    let client = &list(fetch, details)?["downloads"]["client"];
    let (Some(url), Some(sha1)) = (client["url"].as_str(), client["sha1"].as_str()) else {
        return Err(format!("Mojang offers no client for Minecraft {version}"));
    };
    if !url.starts_with("https://") {
        return Err(format!("the client's address is not https: {url}"));
    }
    let bytes = fetch(url, CLIENT_LIMIT)?;
    if hex(&Sha1::digest(&bytes)) != sha1 {
        return Err("the downloaded client is damaged (its checksum differs)".to_owned());
    }
    let path = client_path(folder, version);
    files::write_durably(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::files::tests::TempDir;

    fn mojang(client_sha1: String) -> impl Fn(&str, u64) -> Result<Vec<u8>, String> {
        move |url, _| {
            Ok(match url {
                MANIFEST => br#"{"versions":[{"id":"26.4.1","url":"https://m/v.json"}]}"#.to_vec(),
                "https://m/v.json" => format!(
                    r#"{{"downloads":{{"client":{{"url":"https://m/c.jar","sha1":"{client_sha1}"}}}}}}"#
                )
                .into_bytes(),
                "https://m/c.jar" => b"client".to_vec(),
                _ => return Err(format!("unexpected {url}")),
            })
        }
    }

    #[test]
    fn the_client_is_checked_and_saved() {
        let dir = TempDir::new("mojang");
        let good = mojang(hex(&Sha1::digest(b"client")));
        let path = download_client(dir.path(), "26.4.1", &good).unwrap();
        assert_eq!(path, client_path(dir.path(), "26.4.1"));
        assert_eq!(std::fs::read(path).unwrap(), b"client");
        let error = download_client(dir.path(), "1.0", &good).unwrap_err();
        assert!(error.contains("1.0"));
    }

    #[test]
    fn a_damaged_client_is_not_kept() {
        let dir = TempDir::new("mojang-damaged");
        let error = download_client(dir.path(), "26.4.1", &mojang("00".to_owned())).unwrap_err();
        assert!(error.contains("damaged"));
        assert!(!client_path(dir.path(), "26.4.1").exists());
    }

    #[test]
    fn a_broken_client_does_not_count() {
        let dir = TempDir::new("mojang-broken");
        let path = dir.path().join("client.jar");
        assert!(!is_whole(&path));
        files::write(&path, b"").unwrap();
        assert!(!is_whole(&path));
        // The end of an empty zip.
        files::write(&path, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        assert!(is_whole(&path));
    }

    #[test]
    fn versions_cannot_leave_the_folder() {
        let path = client_path(Path::new("data"), "../../x/y");
        assert_eq!(
            path,
            Path::new("data/client-..-..-x-y.jar").with_file_name("client-.._.._x_y.jar")
        );
    }
}
