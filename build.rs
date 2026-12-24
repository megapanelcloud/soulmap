//! Puts the files of `assets/` (the web app and BlueMap's resource extensions) into the library,
//! so the plugin is a single file. The web app is compressed here, once, for every request.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use flate2::Compression;
use flate2::write::GzEncoder;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

/// The files below a folder, sorted by name: the plugin looks them up with a binary search.
fn list(root: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    walk(root, &mut files)?;
    let mut entries: Vec<(String, PathBuf)> = files
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(root).ok()?;
            Some((relative.to_str()?.replace('\\', "/"), path))
        })
        .collect();
    entries.sort();
    Ok(entries)
}

fn extensions(root: &Path, code: &mut String) -> io::Result<()> {
    let _ = writeln!(code, "pub static EXTENSIONS: &[(&str, &[u8])] = &[");
    for (key, path) in list(root)? {
        let _ = writeln!(
            code,
            "    ({key:?}, include_bytes!({:?})),",
            path.display().to_string()
        );
    }
    code.push_str("];\n");
    Ok(())
}

/// Files that do not get smaller.
fn is_packed(name: &str) -> bool {
    name.ends_with(".png")
}

fn web(root: &Path, out: &Path, code: &mut String) -> io::Result<()> {
    let _ = writeln!(code, "pub static WEB: &[(&str, u64, bool, &[u8])] = &[");
    for (i, (key, path)) in list(root)?.into_iter().enumerate() {
        if key.starts_with('.') {
            continue;
        }
        let bytes = fs::read(&path)?;
        // FNV-1a, for the ETag.
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let gzip = !is_packed(&key);
        let file = out.join(format!("web-{i}"));
        if gzip {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
            encoder.write_all(&bytes)?;
            fs::write(&file, encoder.finish()?)?;
        } else {
            fs::write(&file, bytes)?;
        }
        let file = file.display().to_string();
        let _ = writeln!(
            code,
            "    ({key:?}, {hash}, {gzip}, include_bytes!({file:?})),"
        );
    }
    code.push_str("];\n");
    Ok(())
}

fn main() -> io::Result<()> {
    let assets = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("assets");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let mut code = String::new();
    extensions(&assets.join("extensions"), &mut code)?;
    web(&assets.join("web"), &out, &mut code)?;
    fs::write(out.join("assets.rs"), code)
}
