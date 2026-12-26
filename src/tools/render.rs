//! What changes how the maps are drawn.

use std::sync::PoisonError;
use std::time::Instant;

use soulshale_plugin::calls::Data;
use soulshale_plugin::data;

use super::{Chosen, Done, No, Request, off, wrong};
use crate::plugin::SoulMap;

/// Looks for changes, or with `force` draws everything again; on whole maps or around a place.
pub(super) fn render(this: &SoulMap, request: &Request<'_>, force: bool) -> Done {
    let place = (
        request.number("x")?,
        request.number("z")?,
        request.number("radius")?,
    );
    let area = match place {
        (None, None, None) => None,
        (Some(x), Some(z), Some(radius)) => Some((x as i32, z as i32, radius as i32)),
        _ => return Err(wrong("x", "z and radius come together").into()),
    };
    let Chosen {
        running,
        world,
        maps,
    } = request.maps(this)?;
    let ids: Vec<&str> = maps.iter().map(|map| map.id.as_str()).collect();
    let asked = {
        let mut asked = this.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.take(&ids, Instant::now())
    };
    if let Err(wait) = asked {
        let why = format!(
            "The map was asked a moment ago; wait {} seconds. Its progress is in status.",
            wait.as_secs() + 1
        );
        return Err(No::Refused("limit", why));
    }
    let entries: Vec<Data> = maps
        .iter()
        .map(|map| {
            let frozen = running.manager.progress(&map.id).is_some_and(|p| p.frozen);
            match area {
                Some((x, z, radius)) => {
                    let tiles = running.manager.update_around(&map.id, x, z, radius, force);
                    let tiles = tiles.unwrap_or(0) as i64;
                    data!({ "map": map.id.as_str(), "frozen": frozen, "tiles": tiles })
                }
                None => {
                    running.manager.update(&map.id, force);
                    data!({ "map": map.id.as_str(), "frozen": frozen })
                }
            }
        })
        .collect();
    Ok(data!({
        "world": world,
        "maps": entries,
        "paused": running.manager.is_paused(),
    }))
}

/// Stops or continues the updates of maps.
pub(super) fn freeze(this: &SoulMap, request: &Request<'_>, before: &mut Option<String>) -> Done {
    let frozen = request.flag("frozen")?;
    let chosen = request.maps(this)?;
    let mut entries = Vec::new();
    let mut was_frozen = Vec::new();
    for map in &chosen.maps {
        // Refused only while the plugin stops, so before any map was changed.
        let Some(was) = this.core.freeze(&chosen.running, &map.id, frozen) else {
            return Err(off(this));
        };
        entries.push(data!({ "map": map.id.as_str(), "was_frozen": was }));
        was_frozen.push(format!("{}={was}", map.id));
    }
    *before = Some(format!("frozen: {}", was_frozen.join(", ")));
    Ok(data!({ "world": chosen.world, "frozen": frozen, "maps": entries }))
}
