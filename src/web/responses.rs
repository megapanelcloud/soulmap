//! Answers made of bytes and files: the web app, tiles and own files.

use super::*;

/// A gzipped content, unpacked (once, into `plain`) for clients that cannot read it.
pub(super) fn gzipped(
    packed: &Arc<Vec<u8>>,
    plain: &OnceLock<Arc<Vec<u8>>>,
    request: &Request,
) -> Response {
    let response = Response::status(200).with("Vary", "Accept-Encoding");
    if request.gzip {
        return response
            .with("Content-Encoding", "gzip")
            .body(Body::Shared(Arc::clone(packed)));
    }
    if let Some(bytes) = plain.get() {
        return response.body(Body::Shared(Arc::clone(bytes)));
    }
    match files::gunzip(packed, 1 << 30) {
        Ok(bytes) => {
            let bytes = plain.get_or_init(|| Arc::new(bytes));
            response.body(Body::Shared(Arc::clone(bytes)))
        }
        Err(_) => Response::status(500),
    }
}

pub(super) fn json_response(json: Vec<u8>, request: &Request) -> Response {
    let response = Response::status(200)
        .with("Content-Type", JSON)
        .with("Vary", "Accept-Encoding");
    if request.gzip && json.len() > 1024 {
        return response
            .with("Content-Encoding", "gzip")
            .body(Body::Bytes(files::gzip(&json)));
    }
    response.body(Body::Bytes(json))
}

pub(super) fn is_known(request: &Request, tag: &str) -> bool {
    let known = request.known.as_deref().unwrap_or("");
    known
        .split(',')
        .any(|t| t.trim().trim_start_matches("W/") == tag)
}

/// A file with its ETag; `None` when there is none.
pub(super) fn from_disk(
    path: &Path,
    kind: &str,
    is_gzip: bool,
    request: &Request,
) -> Option<Response> {
    let metadata = std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    let time = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let tag = format!("\"{time:x}-{:x}\"", metadata.len());
    let response = if is_known(request, &tag) {
        Response::status(304)
    } else {
        file_response(path, is_gzip, request)?.with("Content-Type", kind)
    };
    Some(response.with("ETag", tag).with("Cache-Control", "no-cache"))
}

/// A file as it is sent; `is_gzip`: it is saved gzipped.
pub(super) fn file_response(path: &Path, is_gzip: bool, request: &Request) -> Option<Response> {
    let mut response = Response::status(200);
    if is_gzip {
        response = response.with("Vary", "Accept-Encoding");
        if !request.gzip {
            let bytes = files::gunzip(&std::fs::read(path).ok()?, 1 << 30).ok()?;
            return Some(response.body(Body::Bytes(bytes)));
        }
        response = response.with("Content-Encoding", "gzip");
    }
    let file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    Some(response.body(Body::File(file, length)))
}

pub(super) fn tile_response(map: &SiteMap, path: &str, request: &Request) -> Response {
    let parsed = path.split_once('/').and_then(|(level, rest)| {
        let level: usize = level.parse().ok().filter(|level| *level <= LODS)?;
        let suffix = if level == 0 { ".prbm" } else { ".png" };
        Some((level, parse_cell_path(rest.strip_suffix(suffix)?)?))
    });
    let Some((level, cell)) = parsed else {
        return Response::status(404);
    };
    let base = map.folder.join("tiles").join(level.to_string());
    let response = if level == 0 {
        let path = base.join(cell_path(cell) + ".prbm.gz");
        from_disk(&path, "application/octet-stream", true, request)
    } else {
        from_disk(
            &base.join(cell_path(cell) + ".png"),
            "image/png",
            false,
            request,
        )
    };
    // No tile: the web app draws nothing there.
    response.unwrap_or_else(|| Response::status(204).with("Cache-Control", "no-cache"))
}

pub(super) fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => JSON,
        "webmanifest" => "application/manifest+json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "ttf" => "font/ttf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" | "conf" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// An admin's own file. Names cannot leave the folder.
pub(super) fn own_file(folder: &Path, path: &str, request: &Request) -> Option<Response> {
    let is_plain = |part: &str| {
        !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':', '\0'])
    };
    if !path.split('/').all(is_plain) {
        return None;
    }
    from_disk(&folder.join(path), content_type(path), false, request)
}

/// A packed file of the web app for a client that cannot read gzip, unpacked once.
pub(super) fn unpacked(index: usize, packed: &[u8]) -> Response {
    static PLAIN: OnceLock<Vec<OnceLock<Arc<Vec<u8>>>>> = OnceLock::new();
    let all = PLAIN.get_or_init(|| WEB.iter().map(|_| OnceLock::new()).collect());
    let Some(place) = all.get(index) else {
        return Response::status(404);
    };
    if place.get().is_none() {
        let Ok(bytes) = files::gunzip(packed, 1 << 30) else {
            return Response::status(500);
        };
        let _ = place.set(Arc::new(bytes));
    }
    let response = Response::status(200).with("Vary", "Accept-Encoding");
    match place.get() {
        Some(bytes) => response.body(Body::Shared(Arc::clone(bytes))),
        None => Response::status(500),
    }
}

/// A file of the web app.
pub(super) fn embedded(path: &str, request: &Request) -> Option<Response> {
    let index = WEB.binary_search_by(|(name, ..)| (*name).cmp(path)).ok()?;
    let &(name, hash, is_gzip, bytes) = WEB.get(index)?;
    let tag = format!("\"{hash:x}\"");
    // Vite puts a hash into the names of what it builds: index-C6zAnFcX.css.
    let is_versioned = name.starts_with("assets/") && name.contains('-');
    let cache = if is_versioned {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let response = if is_known(request, &tag) {
        Response::status(304)
    } else {
        let response = if is_gzip && request.gzip {
            let response = Response::status(200).with("Content-Encoding", "gzip");
            response
                .with("Vary", "Accept-Encoding")
                .body(Body::Static(bytes))
        } else if is_gzip {
            unpacked(index, bytes)
        } else {
            Response::status(200).body(Body::Static(bytes))
        };
        response.with("Content-Type", content_type(name))
    };
    Some(response.with("ETag", tag).with("Cache-Control", cache))
}
