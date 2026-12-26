//! What only looks: the state and the markers.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use soulshale_plugin::calls::Data;
use soulshale_plugin::data;

use super::{Done, Request, listed_part};
use crate::engine::manager::Activity;
use crate::engine::map::Map;
use crate::logic::markers::{self, Listed};
use crate::logic::tools::{cut, json_length};
use crate::plugin::SoulMap;
use crate::plugin::service::Running;

/// The most letters of a name or label in an answer.
const LABEL: usize = 64;
/// The bytes an entry takes beside its texts: field names, numbers and punctuation.
const FRAME: usize = 180;

pub(super) fn status(this: &SoulMap, request: &Request<'_>) -> Done {
    let (state, reason) = this.core.state();
    let mut out = BTreeMap::from([("state".to_owned(), Data::Text(state.to_owned()))]);
    if let Some(reason) = reason {
        out.insert("reason".to_owned(), Data::Text(reason));
    }
    let Some(running) = this.core.running() else {
        return Ok(Data::Fields(out));
    };
    let (activity, drawing) = running.manager.activity();
    let rendering = match activity {
        Activity::Paused => "paused",
        Activity::Crowded => "waiting for fewer players",
        Activity::Rendering => "rendering",
        Activity::Idle => "idle",
    };
    out.insert("rendering".to_owned(), Data::Text(rendering.to_owned()));
    let threads = data!({ "drawing": drawing as i64, "most": running.manager.threads() as i64 });
    out.insert("threads".to_owned(), threads);
    out.insert("web".to_owned(), web(this, &running));
    out.insert("viewers".to_owned(), Data::Int(this.core.viewers().into()));
    let maps = running.manager.maps();
    let size = |at: usize| {
        let map = &maps[at];
        let name = cut(&map.config.name, LABEL);
        FRAME + json_length(&name) + json_length(&map.id) + json_length(&map.config.world)
    };
    let page = request.page(maps.len(), size)?;
    let entries = maps[page.clone()]
        .iter()
        .map(|map| entry(&running, map))
        .collect();
    listed_part(&mut out, "maps", entries, &page, maps.len());
    Ok(Data::Fields(out))
}

fn web(this: &SoulMap, running: &Running) -> Data {
    let (state, url, problem) = this.core.web_state(&running.config.web_server);
    let mut out = BTreeMap::from([("state".to_owned(), Data::Text(state.to_owned()))]);
    let texts = [("url", url), ("problem", problem)];
    for (name, text) in texts {
        if let Some(text) = text {
            out.insert(name.to_owned(), Data::Text(text));
        }
    }
    Data::Fields(out)
}

/// A map and how far it is.
fn entry(running: &Running, map: &Map) -> Data {
    let mut out = BTreeMap::from([
        ("map".to_owned(), Data::Text(map.id.clone())),
        ("name".to_owned(), Data::Text(cut(&map.config.name, LABEL))),
        ("world".to_owned(), Data::Text(map.config.world.clone())),
        (
            "tiles_drawn".to_owned(),
            Data::Int(map.drawn.load(Ordering::Relaxed) as i64),
        ),
    ]);
    let updated = map.updated.load(Ordering::Relaxed);
    if updated > 0 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let ago = now.map_or(0, |t| t.as_secs()).saturating_sub(updated);
        out.insert("changed_seconds_ago".to_owned(), Data::Int(ago as i64));
    }
    if let Some(progress) = running.manager.progress(&map.id) {
        out.insert("frozen".to_owned(), Data::Bool(progress.frozen));
        out.insert("queued".to_owned(), Data::Int(progress.queued as i64));
        if progress.jobs.is_some() {
            let percent = (progress.done() * 100.0).floor() as i64;
            out.insert("percent".to_owned(), Data::Int(percent));
        }
        if let Some(eta) = progress.eta {
            out.insert("eta_seconds".to_owned(), Data::Int(eta.as_secs() as i64));
        }
    }
    Data::Fields(out)
}

pub(super) fn markers(this: &SoulMap, request: &Request<'_>) -> Done {
    let chosen = request.maps(this)?;
    let all: Vec<(&str, Listed<'_>)> = chosen
        .maps
        .iter()
        .flat_map(|map| {
            let listed = markers::list(&map.config.marker_sets);
            listed.map(|marker| (map.id.as_str(), marker))
        })
        .collect();
    let size = |at: usize| {
        let (map, marker) = &all[at];
        let texts = [map, marker.set, marker.id];
        let label = cut(marker.label, LABEL);
        FRAME
            + texts
                .iter()
                .map(|t| json_length(&cut(t, LABEL)))
                .sum::<usize>()
            + json_length(&label)
    };
    let page = request.page(all.len(), size)?;
    let entries = all[page.clone()]
        .iter()
        .map(|(map, marker)| {
            let [x, y, z] = marker.position.map(|v| v.round() as i64);
            data!({
                "map": *map,
                "set": cut(marker.set, LABEL),
                "id": cut(marker.id, LABEL),
                "type": marker.kind,
                "label": cut(marker.label, LABEL),
                "x": x,
                "y": y,
                "z": z,
            })
        })
        .collect();
    let mut out = BTreeMap::from([("world".to_owned(), Data::Text(chosen.world.clone()))]);
    listed_part(&mut out, "markers", entries, &page, all.len());
    Ok(Data::Fields(out))
}
