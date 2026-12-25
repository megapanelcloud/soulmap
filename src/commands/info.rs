//! What only looks: the link, the maps, the status.

use super::*;
use crate::config::WebServer;
use crate::logic::address;
use crate::plugin::web;

impl SoulMap {
    pub(super) fn link(&self, inv: &Invocation<'_>) -> Answer {
        let running = self.running(inv)?;
        if let Some(unserved) = unserved(&running.config.web_server, may_see_why(inv.sender())) {
            return Ok(unserved);
        }
        let url = self.core.url(&running.config.web_server);
        if !matches!(inv.sender(), Sender::Player(_)) {
            return Ok(message("soulmap.link").opens(&url));
        }
        let Ok((_, map)) = self.map_here(inv) else {
            return Ok(message("soulmap.link.no-map").arg(&url).opens(&url));
        };
        let place = inv.position();
        let perspective = map.config.enable_perspective_view;
        let url = link(&url, &map.id, [place.x, place.y, place.z], perspective);
        Ok(message("soulmap.link").opens(&url))
    }

    pub(super) fn maps(&self, inv: &Invocation<'_>) -> Result<i32> {
        let to = inv.sender();
        let running = match self.running(inv) {
            Ok(running) => running,
            Err(trouble) => return trouble.send(to).map(|()| 0),
        };
        let url = self.core.url(&running.config.web_server);
        let maps = running.manager.maps();
        let unserved = unserved(&running.config.web_server, may_see_why(to));
        message("soulmap.maps.title").arg(maps.len()).send(to)?;
        for map in &maps {
            let entry = message("soulmap.maps.entry")
                .line()
                .arg(&map.config.name)
                .arg(&map.id);
            match unserved {
                None => entry.opens(&format!("{url}/#{}", map.id)).send(to)?,
                Some(_) => entry.send(to)?,
            }
        }
        if let Some(unserved) = unserved {
            unserved.line().send(to)?;
        }
        Ok(maps.len() as i32)
    }

    pub(super) fn status(&self, inv: &Invocation<'_>) -> Result<i32> {
        let to = inv.sender();
        let running = match self.running(inv) {
            Ok(running) => running,
            Err(trouble) => return trouble.send(to).map(|()| 0),
        };
        let (activity, busy) = running.manager.activity();
        let threads = running.manager.threads();
        message("soulmap.status.title")
            .arg(env!("CARGO_PKG_VERSION"))
            .arg_key(match activity {
                Activity::Paused => "soulmap.activity.paused",
                Activity::Crowded => "soulmap.activity.crowded",
                Activity::Rendering => "soulmap.activity.rendering",
                Activity::Idle => "soulmap.activity.idle",
            })
            .arg(busy)
            .arg(threads)
            .send(to)?;
        self.web_status(&running.config.web_server)
            .line()
            .send(to)?;
        for map in &self.core.view().maps {
            let line = if map.frozen {
                message("soulmap.status.frozen")
                    .arg(&map.name)
                    .arg(map.queued)
            } else if map.jobs.is_some() {
                let line = message(match map.eta {
                    Some(_) => "soulmap.status.busy",
                    None => "soulmap.status.waiting",
                });
                let line = line.arg(&map.name).arg(percent(map.jobs)).arg(map.queued);
                match map.eta {
                    Some(eta) => line.arg(duration(eta)),
                    None => line,
                }
            } else if map.queued > 0 {
                message("soulmap.status.changes")
                    .arg(&map.name)
                    .arg(map.queued)
            } else {
                message("soulmap.status.idle").arg(&map.name).arg(map.drawn)
            };
            line.line().send(to)?;
        }
        Ok(1)
    }

    /// How the web server is, which is Soul2Web's.
    fn web_status(&self, c: &WebServer) -> Message {
        if !c.enabled {
            return message("soulmap.status.web-off");
        }
        if let Some(unserved) = unserved(c, true) {
            return unserved;
        }
        match soul2web_api::own_address() {
            Some(a) if a.open => message("soulmap.status.web")
                .opens(&self.core.url(c))
                .arg(a.listen)
                .arg(a.connections)
                .arg(soul2web_api::live_connections().unwrap_or(0)),
            Some(a) => problem("soulmap.status.web-failed").arg(a.problem),
            None => message("soulmap.status.web-starting"),
        }
    }

    pub(super) fn debug(&self, inv: &Invocation<'_>) -> Result<i32> {
        let to = inv.sender();
        if !matches!(to, Sender::Player(_)) {
            return problem("soulmap.error.players-only").send(to).map(|()| 0);
        }
        let map = match self.map_here(inv) {
            Ok((_, map)) => map,
            Err(trouble) => return trouble.send(to).map(|()| 0),
        };
        let block = |v: f64| v.floor() as i32;
        let place = inv.position();
        let (x, y, z) = (block(place.x), block(place.y), block(place.z));
        let tile = grid::tile_of_block(x, z);
        let line = message("soulmap.debug.tile")
            .arg(&map.id)
            .arg(x)
            .arg(y)
            .arg(z);
        line.arg(x >> 4)
            .arg(z >> 4)
            .arg(tile.x)
            .arg(tile.z)
            .send(to)?;
        let path = map.hires_path(tile);
        let name = path
            .strip_prefix(map.folder())
            .unwrap_or(&path)
            .display()
            .to_string();
        // The disk may be slow; a callback does not wait for it.
        scheduler::run_async(move || {
            let answer = match std::fs::metadata(&path) {
                Ok(file) => message("soulmap.debug.file").arg(name).arg(file.len()),
                Err(_) => message("soulmap.debug.no-file").arg(name),
            };
            // Somebody who left in between.
            let _ = answer.send(to);
        })?;
        Ok(1)
    }
}

/// Without Soul2Web a link would lead nowhere: what to install instead, for those who may read
/// why something is off.
fn unserved(c: &WebServer, details: bool) -> Option<Message> {
    if !c.enabled || web::has_soul2web() {
        return None;
    }
    if !details {
        return Some(problem("soulmap.off.ask"));
    }
    let (major, minor) = address::NEEDED;
    Some(problem("soulmap.status.web-needs").arg(format!("{major}.{minor}.0")))
}
