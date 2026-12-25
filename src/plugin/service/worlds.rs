//! Worlds that come and go while everything runs: only their maps are added or taken out. The
//! textures, the web address, the other maps and their viewers stay.

use super::start::{handles, identities, spawns_of};
use super::*;

/// A world as [`identities`] tells them apart.
type Identity = (String, u32, u32);

/// The keys of the worlds whose maps go, and of those that need maps. A world that was unloaded
/// and loaded again is both.
pub(super) fn changed(
    before: &HashSet<Identity>,
    now: &HashSet<Identity>,
) -> (HashSet<String>, HashSet<String>) {
    let keys = |of: &HashSet<Identity>, not_in: &HashSet<Identity>| {
        of.difference(not_in).map(|(key, ..)| key.clone()).collect()
    };
    (keys(before, now), keys(now, before))
}

impl Core {
    /// Fits the running maps to the worlds that are loaded now.
    pub(super) fn follow_worlds(&self) {
        let (Some(running), Ok(worlds)) = (self.running(), loaded()) else {
            return;
        };
        let now = identities(&worlds);
        let mut known = lock(&running.known);
        if *known == now || self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let (gone, new) = changed(&known, &now);
        *known = now;
        drop(known);

        let site = running.web.site();
        let mut live_maps = running.live.scope().maps.clone();
        for map in running.manager.maps() {
            if !gone.contains(&map.config.world) {
                continue;
            }
            // First of all nothing of it is served any more.
            site.remove_map(&map.id);
            self.ask_again();
            running.manager.remove(&map.id, PATIENCE);
            live_maps.retain(|live| live.id != map.id);
            soulshale_plugin::info!(
                "map {} is taken out: the world {} was unloaded",
                map.id,
                map.config.world
            );
        }
        let added = self.open_new(&running, &worlds, &new);
        for (map, live_map) in &added {
            let settings = map.settings_json().to_string().into_bytes();
            site.add_map(&map.id, map.folder(), settings);
            live_maps.push(live_map.clone());
        }
        // Before the maps are drawn, so no change of their worlds is missed.
        running.live.replace(Scope {
            maps: live_maps,
            worlds: handles(&worlds),
        });
        for (map, _) in added {
            soulshale_plugin::info!(
                "map {} is added: the world {} was loaded",
                map.id,
                map.config.world
            );
            running.manager.add(map);
        }
        let maps = running.manager.maps();
        let ids: Vec<&str> = maps.iter().map(|map| map.id.as_str()).collect();
        let settings = running.config.web_app.settings_json(&ids);
        site.set_settings(settings.to_string().into_bytes());
        // For the folders of the maps that came.
        self.ask_again();
        *lock(&self.view) = None;
    }

    /// The maps of worlds that were loaded, with new files for those that have none.
    fn open_new(
        &self,
        running: &Running,
        worlds: &[Facts],
        new: &HashSet<String>,
    ) -> Vec<(Arc<Map>, LiveMap)> {
        if new.is_empty() {
            return Vec::new();
        }
        let keys: Vec<(String, Environment)> = worlds
            .iter()
            .map(|world| (world.key.clone(), world.environment))
            .collect();
        // Only a new world gets a new file.
        let mut ignored = running.config.maps.ignore_worlds.clone();
        ignored.extend(
            keys.iter()
                .map(|(key, _)| key.clone())
                .filter(|key| !new.contains(key)),
        );
        // A file that cannot be read may be the one that hides parts of the new world.
        let files = match read_maps(&self.folder.join("maps"), &keys, &ignored) {
            Ok(files) => files,
            Err(error) => {
                soulshale_plugin::error!("no map for a new world: {error}");
                return Vec::new();
            }
        };
        let of_new: Vec<&Facts> = worlds.iter().filter(|w| new.contains(&w.key)).collect();
        let spawns = spawns_of(&of_new);
        let running_ids: Vec<String> = running
            .manager
            .maps()
            .iter()
            .map(|map| map.id.clone())
            .collect();
        files
            .into_iter()
            .filter(|(id, _)| !running_ids.contains(id))
            .filter_map(|(id, file)| {
                let world = of_new.iter().find(|world| world.key == file.world)?;
                let spawn = spawns.get(&world.key).copied();
                self.open_map(&running.assets, id, file, world, spawn)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worlds(of: &[Identity]) -> HashSet<Identity> {
        of.iter().cloned().collect()
    }

    fn keys(of: &[&str]) -> HashSet<String> {
        of.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn only_the_worlds_that_came_or_went_are_touched() {
        let a = ("a".to_owned(), 0, 0);
        let b = ("b".to_owned(), 1, 0);
        let c = ("c".to_owned(), 2, 0);
        let before = worlds(&[a.clone(), b.clone()]);
        assert_eq!(changed(&before, &before), (keys(&[]), keys(&[])));
        let now = worlds(&[a.clone(), b.clone(), c.clone()]);
        assert_eq!(changed(&before, &now), (keys(&[]), keys(&["c"])));
        assert_eq!(changed(&now, &before), (keys(&["c"]), keys(&[])));
        // Loaded again: its handle is another one.
        let again = worlds(&[a, ("b".to_owned(), 1, 1)]);
        assert_eq!(changed(&before, &again), (keys(&["b"]), keys(&["b"])));
    }
}
