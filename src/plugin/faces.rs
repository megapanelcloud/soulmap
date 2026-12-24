//! The faces of players on the map, cut out of their skins.

use std::path::Path;
use std::sync::mpsc::Receiver;

use crate::download;
use crate::logic::heads;
use crate::storage::files;

/// Downloads skins and saves their faces, one after the other.
pub(super) fn fetch_heads(folder: &Path, wanted: &Receiver<(String, String)>) {
    let mut warned = false;
    for (uuid, url) in wanted {
        let result = download::fetch(&url, 1 << 20).and_then(|skin| {
            let head = heads::head(&skin).ok_or_else(|| format!("{url} is no skin"))?;
            files::write(&folder.join(format!("{uuid}.png")), &head).map_err(|e| e.to_string())
        });
        if let Err(error) = result
            && !warned
        {
            warned = true;
            soulshale_plugin::warn!("cannot get a skin for the map: {error}");
        }
    }
}
