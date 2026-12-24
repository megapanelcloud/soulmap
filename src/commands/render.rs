//! What changes how the maps are drawn.

use super::*;

impl SoulMap {
    pub(super) fn update_all(&self, inv: &Invocation<'_>, force: bool) -> Answer {
        let running = self.running(inv)?;
        for map in &running.maps {
            running.manager.update(&map.id, force);
        }
        let names: Vec<&str> = running
            .maps
            .iter()
            .map(|map| map.config.name.as_str())
            .collect();
        let key = if force {
            "soulmap.update.forced"
        } else {
            "soulmap.update.started"
        };
        Ok(message(key).arg(names.join(", ")))
    }

    pub(super) fn update(&self, inv: &Invocation<'_>, force: bool) -> Answer {
        let (running, map) = self.map(inv)?;
        running.manager.update(&map.id, force);
        let key = if force {
            "soulmap.update.forced"
        } else {
            "soulmap.update.started"
        };
        Ok(message(key).arg(&map.config.name))
    }

    pub(super) fn update_here(&self, inv: &Invocation<'_>, force: bool) -> Answer {
        let (running, map) = self.map_here(inv)?;
        let radius = inv
            .int("radius")
            .and_then(|r| i32::try_from(r).ok())
            .unwrap_or(1);
        let (x, z) = (
            inv.position().x.floor() as i32,
            inv.position().z.floor() as i32,
        );
        let tiles = running
            .manager
            .update_around(&map.id, x, z, radius, force)
            .unwrap_or(0);
        Ok(message("soulmap.update.around")
            .arg(tiles)
            .arg(&map.config.name))
    }

    pub(super) fn freeze(&self, inv: &Invocation<'_>, frozen: bool) -> Answer {
        let (running, map) = self.map(inv)?;
        running.manager.freeze(&map.id, frozen);
        self.core.saved.change(|saved| {
            if frozen {
                saved.frozen.insert(map.id.clone());
            } else {
                saved.frozen.remove(&map.id);
            }
        });
        Ok(message(if frozen {
            "soulmap.frozen"
        } else {
            "soulmap.unfrozen"
        })
        .arg(&map.config.name))
    }

    pub(super) fn pause(&self, inv: &Invocation<'_>, paused: bool) -> Answer {
        let running = self.running(inv)?;
        running.manager.pause(paused);
        self.core.saved.change(|saved| saved.paused = paused);
        Ok(message(if paused {
            "soulmap.stopped"
        } else {
            "soulmap.started"
        }))
    }

    pub(super) fn purge(&self, inv: &Invocation<'_>) -> Answer {
        let (running, map) = self.map(inv)?;
        running.manager.purge(&map.id);
        Ok(message("soulmap.purged").arg(&map.config.name))
    }
}
