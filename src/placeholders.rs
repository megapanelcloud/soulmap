//! `%soulmap_…%`: what other plugins can show about the maps.

use std::time::Duration;

/// A map as placeholders see it.
#[derive(Clone, Debug, PartialEq)]
pub struct MapView {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The key of its world.
    pub world: String,
    /// The done jobs of the running full update, and all of them.
    pub jobs: Option<(usize, usize)>,
    /// How long that still takes.
    pub eta: Option<Duration>,
    /// Tiles that wait.
    pub queued: usize,
    /// Whether its updates are stopped.
    pub frozen: bool,
    /// Tiles drawn since the start.
    pub drawn: u64,
    /// Seconds since a tile changed.
    pub updated: Option<u64>,
    /// Visible players in its world.
    pub players: usize,
    /// Whether it has the tilted view.
    pub perspective: bool,
}

/// The player a placeholder is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    /// The key of their world.
    pub world: String,
    /// Where they are.
    pub position: [f64; 3],
    /// Whether they are on the map.
    pub visible: bool,
}

/// Everything placeholders can show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The address of the web app.
    pub url: String,
    /// `rendering`, `idle`, `paused`, `starting` or `off`.
    pub status: &'static str,
    /// The maps in their order.
    pub maps: Vec<MapView>,
    /// Visible players.
    pub players: usize,
    /// People who look at a map now.
    pub viewers: usize,
}

/// Every placeholder without a map: name and what it shows.
pub const GENERAL: [&str; 15] = [
    "version",
    "url",
    "status",
    "maps",
    "map_count",
    "viewers",
    "players",
    "progress",
    "eta",
    "queue",
    "drawn",
    "link",
    "map",
    "map_id",
    "visible",
];

/// Every placeholder that ends with `_<map id>`.
pub const PER_MAP: [&str; 9] = [
    "name", "url", "status", "progress", "eta", "queue", "drawn", "updated", "players",
];

/// `2h 5m`, `3m 20s`, `12s`.
pub fn duration(time: Duration) -> String {
    let seconds = time.as_secs();
    let (days, hours) = (seconds / 86_400, seconds / 3600 % 24);
    let (minutes, rest) = (seconds / 60 % 60, seconds % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{rest}s"),
        (0, 0, _) => format!("{minutes}m {rest}s"),
        (0, ..) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

/// `42.5`: percent with one digit, never 100 before everything is done.
pub fn percent(jobs: Option<(usize, usize)>) -> String {
    match jobs {
        Some((done, total)) if total > 0 && done < total => {
            format!(
                "{:.1}",
                (done as f64 * 1000.0 / total as f64).floor() / 10.0
            )
        }
        _ => "100.0".to_owned(),
    }
}

/// The address that opens a map at a place.
pub fn link(url: &str, map: &str, [x, y, z]: [f64; 3], perspective: bool) -> String {
    let [x, y, z] = [x, y, z].map(|v| v.floor() as i64);
    // Distance, rotation, angle, tilt and the kind of view.
    let view = if perspective {
        "150:0:0.9:0:0:perspective"
    } else {
        "150:0:0:0:1:flat"
    };
    format!("{url}/#{map}:{x}:{y}:{z}:{view}")
}

impl MapView {
    /// `rendering`, `idle` or `frozen`.
    pub fn status(&self) -> &'static str {
        match (self.frozen, self.queued) {
            (true, _) => "frozen",
            (_, 0) => "idle",
            _ => "rendering",
        }
    }
}

fn eta(time: Option<Duration>) -> String {
    time.map_or_else(|| "-".to_owned(), duration)
}

impl View {
    /// The first map of a world.
    pub fn map_of(&self, world: &str) -> Option<&MapView> {
        self.maps.iter().find(|map| map.world == world)
    }

    fn general(&self, name: &str, player: Option<&PlayerView>) -> Option<String> {
        let here = || player.and_then(|p| self.map_of(&p.world));
        Some(match name {
            "version" => env!("CARGO_PKG_VERSION").to_owned(),
            "url" => self.url.clone(),
            "status" => self.status.to_owned(),
            "maps" => self
                .maps
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            "map_count" => self.maps.len().to_string(),
            "viewers" => self.viewers.to_string(),
            "players" => self.players.to_string(),
            "progress" => {
                let jobs = self.maps.iter().filter_map(|m| m.jobs);
                let sum = jobs.fold((0, 0), |sum, jobs| (sum.0 + jobs.0, sum.1 + jobs.1));
                percent(Some(sum))
            }
            // Maps are drawn one after the other.
            "eta" => eta(self.maps.iter().filter_map(|m| m.eta).reduce(|a, b| a + b)),
            "queue" => self
                .maps
                .iter()
                .map(|m| m.queued)
                .sum::<usize>()
                .to_string(),
            "drawn" => self.maps.iter().map(|m| m.drawn).sum::<u64>().to_string(),
            // Somebody without a map gets the front page: a link always leads somewhere.
            "link" => match (player, here()) {
                (Some(p), Some(map)) => link(&self.url, &map.id, p.position, map.perspective),
                _ => self.url.clone(),
            },
            "map" => here().map_or_else(String::new, |map| map.name.clone()),
            "map_id" => here().map_or_else(String::new, |map| map.id.clone()),
            "visible" => (if player?.visible { "yes" } else { "no" }).to_owned(),
            _ => return None,
        })
    }

    fn per_map(&self, name: &str, map: &MapView) -> Option<String> {
        Some(match name {
            "name" => map.name.clone(),
            "url" => format!("{}/#{}", self.url, map.id),
            "status" => map.status().to_owned(),
            "progress" => percent(map.jobs),
            "eta" => eta(map.eta),
            "queue" => map.queued.to_string(),
            "drawn" => map.drawn.to_string(),
            "updated" => eta(map.updated.map(Duration::from_secs)),
            "players" => map.players.to_string(),
            _ => return None,
        })
    }

    /// The value of `%soulmap_<params>%`; `None` for one that does not exist.
    pub fn resolve(&self, params: &str, player: Option<&PlayerView>) -> Option<String> {
        self.general(params, player).or_else(|| {
            let (name, id) = params.split_once('_')?;
            let map = self
                .maps
                .iter()
                .find(|map| map.id.eq_ignore_ascii_case(id))?;
            self.per_map(name, map)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(id: &str, world: &str) -> MapView {
        MapView {
            id: id.to_owned(),
            name: id.to_uppercase(),
            world: world.to_owned(),
            jobs: Some((1, 4)),
            eta: Some(Duration::from_secs(200)),
            queued: 3,
            frozen: false,
            drawn: 16,
            updated: Some(65),
            players: 2,
            perspective: true,
        }
    }

    fn view() -> View {
        let done = MapView {
            jobs: None,
            eta: None,
            queued: 0,
            updated: None,
            ..map("the_end", "e")
        };
        View {
            url: "https://map.example.org".to_owned(),
            status: "rendering",
            maps: vec![map("world", "w"), done],
            players: 5,
            viewers: 1,
        }
    }

    fn player(world: &str) -> PlayerView {
        PlayerView {
            world: world.to_owned(),
            position: [-0.5, 64.9, 10.0],
            visible: true,
        }
    }

    #[test]
    fn general_placeholders() {
        let view = view();
        let get = |name: &str| view.resolve(name, None).unwrap();
        assert_eq!(get("maps"), "WORLD, THE_END");
        assert_eq!(
            (get("map_count"), get("viewers"), get("players")),
            ("2".into(), "1".into(), "5".into())
        );
        assert_eq!(
            (get("progress"), get("eta"), get("queue")),
            ("25.0".into(), "3m 20s".into(), "3".into())
        );
        assert_eq!(
            (get("status"), get("drawn")),
            ("rendering".into(), "32".into())
        );
        assert_eq!(get("link"), "https://map.example.org");
        assert_eq!(view.resolve("visible", None), None);
        assert_eq!(view.resolve("nothing", None), None);
        assert_eq!(view.resolve("", None), None);
    }

    #[test]
    fn placeholders_of_a_player() {
        let view = view();
        let get = |name: &str, world: &str| view.resolve(name, Some(&player(world))).unwrap();
        assert_eq!(
            get("link", "w"),
            "https://map.example.org/#world:-1:64:10:150:0:0.9:0:0:perspective",
        );
        assert_eq!(
            (get("map", "e"), get("map_id", "e")),
            ("THE_END".into(), "the_end".into())
        );
        assert_eq!(
            (get("map", "x"), get("link", "x")),
            (String::new(), view.url.clone())
        );
        assert_eq!(get("visible", "w"), "yes");
    }

    #[test]
    fn placeholders_of_a_map_whose_id_has_underscores() {
        let view = view();
        let get = |name: &str| view.resolve(name, None).unwrap();
        assert_eq!(
            (get("progress_world"), get("progress_the_end")),
            ("25.0".into(), "100.0".into())
        );
        assert_eq!(
            (get("status_world"), get("status_The_End")),
            ("rendering".into(), "idle".into())
        );
        assert_eq!(
            (get("eta_the_end"), get("updated_world")),
            ("-".into(), "1m 5s".into())
        );
        assert_eq!(get("url_the_end"), "https://map.example.org/#the_end");
        assert_eq!(view.resolve("progress_moon", None), None);
        assert_eq!(view.resolve("nothing_world", None), None);
    }

    #[test]
    fn percent_is_only_full_when_done() {
        assert_eq!(percent(Some((999, 1000))), "99.9");
        assert_eq!(percent(Some((99_999, 100_000))), "99.9");
        assert_eq!(percent(Some((5, 5))), "100.0");
        assert_eq!(percent(Some((0, 0))), "100.0");
    }

    #[test]
    fn durations_are_short() {
        for (seconds, text) in [(0, "0s"), (61, "1m 1s"), (7260, "2h 1m"), (90_000, "1d 1h")] {
            assert_eq!(duration(Duration::from_secs(seconds)), text);
        }
    }

    #[test]
    fn the_docs_name_every_placeholder_and_all_of_them_work() {
        let docs = include_str!("../docs/placeholders.md");
        let view = view();
        for name in GENERAL {
            assert!(docs.contains(&format!("| `%soulmap_{name}%` |")), "{name}");
            assert!(view.resolve(name, Some(&player("w"))).is_some(), "{name}");
        }
        for name in PER_MAP {
            assert!(
                docs.contains(&format!("| `%soulmap_{name}_<map>%` |")),
                "{name}"
            );
            assert!(
                view.resolve(&format!("{name}_world"), None).is_some(),
                "{name}"
            );
        }
        let rows = docs
            .lines()
            .filter(|line| line.starts_with("| `%soulmap_"))
            .count();
        assert_eq!(rows, GENERAL.len() + PER_MAP.len());
    }
}
