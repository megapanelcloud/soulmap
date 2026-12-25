//! `config.toml`: what is not about a single map.

use std::net::IpAddr;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::manager::Limits;
pub use crate::logic::players::Players;

/// The version of the file this plugin reads.
pub const VERSION: u32 = 1;

/// The file as it is written on the first start.
pub const DEFAULTS: &str = include_str!("../config.toml");

/// The whole file. Keys that are missing have the value of [`DEFAULTS`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// [`VERSION`].
    pub config_version: u32,
    /// Whether the client may be downloaded from Mojang.
    pub accept_download: bool,
    /// Drawing.
    pub render: Render,
    /// Which worlds get maps.
    pub maps: Maps,
    /// The web server.
    pub web_server: WebServer,
    /// The web app.
    pub web_app: WebApp,
    /// Players on the map.
    pub players: Players,
    /// Markers.
    pub markers: Markers,
}

/// `[render]`
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Render {
    threads: usize,
    max_mspt: f64,
    player_limit: u32,
    update_cooldown_seconds: u64,
    full_update_minutes: u64,
}

/// `[maps]`
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Maps {
    /// Worlds that get no map on their own.
    pub ignore_worlds: Vec<String>,
}

/// `[web-server]`
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct WebServer {
    /// Whether it runs.
    pub enabled: bool,
    /// Where it listens.
    pub ip: IpAddr,
    /// Its port.
    pub port: u16,
    public_url: String,
    /// Open connections.
    pub max_connections: usize,
    /// Of them by one address of the internet; 0: no limit.
    pub max_connections_per_address: usize,
    /// Requests per second of everybody; 0: no limit.
    pub max_requests_per_second: u32,
    /// Of them by one address of the internet; 0: no limit.
    pub max_requests_per_second_per_address: u32,
    /// Whether an empty server stays awake for the map.
    pub keep_server_awake: bool,
}

/// `[web-app]`
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct WebApp {
    use_cookies: bool,
    default_to_flat_view: bool,
    start_location: String,
    min_zoom_distance: u32,
    max_zoom_distance: u32,
    resolution_default: f64,
    hires_slider: Slider,
    lowres_slider: Slider,
    scripts: Vec<String>,
    styles: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Slider {
    min: u32,
    default: u32,
    max: u32,
}

/// `[markers]`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Markers {
    /// Marks the spawn.
    pub spawn: bool,
    update_interval_seconds: u64,
}

/// The values of `over` on top of those of `base`, table by table.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base)), toml::Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

impl Config {
    /// Reads the file. The error says what is wrong.
    pub fn parse(text: &str) -> Result<Config, String> {
        let over: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some(version) = over.get("config-version")
            && version.as_integer().is_none_or(|v| v > i64::from(VERSION))
        {
            return Err(format!(
                "config-version {version} is from a newer SoulMap; this one reads {VERSION}"
            ));
        }
        let mut table: toml::Table = toml::from_str(DEFAULTS).map_err(|e| e.to_string())?;
        merge(&mut table, over);
        let config: Config = table
            .try_into()
            .map_err(|e: toml::de::Error| e.to_string())?;
        config.check().map(|()| config)
    }

    fn check(&self) -> Result<(), String> {
        const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
        if let Some(mode) = self
            .players
            .hide_game_modes
            .iter()
            .find(|m| !MODES.contains(&m.as_str()))
        {
            return Err(format!(
                "players.hide-game-modes: \"{mode}\" is none of {}",
                MODES.join(", ")
            ));
        }
        let url = &self.web_server.public_url;
        if !(url.is_empty() || url.starts_with("http://") || url.starts_with("https://")) {
            return Err(format!(
                "web-server.public-url: \"{url}\" does not start with http(s)://"
            ));
        }
        for (name, s) in [
            ("hires", self.web_app.hires_slider),
            ("lowres", self.web_app.lowres_slider),
        ] {
            if !(s.min <= s.default && s.default <= s.max) {
                return Err(format!(
                    "web-app.{name}-slider: needs min <= default <= max"
                ));
            }
        }
        if self.web_app.min_zoom_distance >= self.web_app.max_zoom_distance {
            return Err("web-app: min-zoom-distance is not below max-zoom-distance".to_owned());
        }
        if self.web_server.max_connections == 0 {
            return Err("web-server.max-connections: at least 1".to_owned());
        }
        Ok(())
    }

    /// What the render threads may use on a machine with this many cores.
    pub fn limits(&self, cores: usize) -> Limits {
        let r = &self.render;
        Limits {
            threads: if r.threads == 0 {
                (cores / 3).max(1)
            } else {
                r.threads.min(256)
            },
            // The server tells of a placed block just before it is there.
            cooldown: Duration::from_secs(r.update_cooldown_seconds.clamp(1, 86_400)),
            full_update: Duration::from_secs(r.full_update_minutes.min(525_600) * 60),
            max_mspt: r.max_mspt,
            max_players: r.player_limit,
            save: Duration::from_secs(10),
        }
    }
}

impl WebServer {
    /// The address of the web app, without a slash at the end.
    pub fn public_url(&self) -> &str {
        self.public_url.trim_end_matches('/')
    }

    pub fn url(&self) -> String {
        if self.public_url.is_empty() {
            format!("http://localhost:{}", self.port)
        } else {
            self.public_url.trim_end_matches('/').to_owned()
        }
    }
}

impl Markers {
    /// How often placeholders are filled in again.
    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.update_interval_seconds.clamp(1, 3600))
    }
}

impl WebApp {
    /// `settings.json` of the web app.
    pub fn settings_json(&self, maps: &[&str]) -> Value {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "useCookies": self.use_cookies,
            "defaultToFlatView": self.default_to_flat_view,
            "startLocation": (!self.start_location.is_empty()).then_some(&self.start_location),
            "resolutionDefault": self.resolution_default,
            "minZoomDistance": self.min_zoom_distance,
            "maxZoomDistance": self.max_zoom_distance,
            "hiresSliderMin": self.hires_slider.min,
            "hiresSliderDefault": self.hires_slider.default,
            "hiresSliderMax": self.hires_slider.max,
            "lowresSliderMin": self.lowres_slider.min,
            "lowresSliderDefault": self.lowres_slider.default,
            "lowresSliderMax": self.lowres_slider.max,
            "mapDataRoot": "maps",
            "liveDataRoot": "maps",
            "maps": maps,
            "scripts": self.scripts,
            "styles": self.styles,
            "clientDecompression": false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of the documentation's tables below a headline.
    fn rows(docs: &str, headline: &str) -> Vec<String> {
        let after = docs.split(&format!("\n{headline}\n")).nth(1).unwrap();
        let lines = after.lines().take_while(|line| !line.starts_with("##"));
        lines
            .filter(|line| line.starts_with("| `"))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_docs_name_every_setting_with_its_default() {
        let docs = include_str!("../docs/configuration.md");
        let check = |headline: &str, table: &toml::Table| {
            let rows = rows(docs, headline);
            for (key, value) in table
                .iter()
                .filter(|(_, v)| !v.is_table() || *headline != *"## config.toml")
            {
                let row = rows.iter().find(|row| row.contains(&format!("`{key}`")));
                let row = row.unwrap_or_else(|| panic!("{headline} {key} is missing"));
                // The order in an inline table is not fixed.
                let shown = value.is_table() || row.contains(&format!("`{value}`"));
                assert!(shown, "{headline} {key} = {value}: {row}");
            }
        };
        let defaults: toml::Table = toml::from_str(DEFAULTS).unwrap();
        check("## config.toml", &defaults);
        for (section, table) in &defaults {
            if let Some(table) = table.as_table() {
                check(&format!("### `[{section}]`"), table);
            }
        }
        let map = crate::map_config::template(
            "minecraft:overworld",
            crate::map_config::Environment::Normal,
            0,
        );
        let map: toml::Table = toml::from_str(&map).unwrap();
        let rows = rows(docs, "## maps/\\<id\\>.toml");
        for (key, value) in &map {
            let row = rows.iter().find(|row| row.contains(&format!("`{key}`")));
            let row = row.unwrap_or_else(|| panic!("{key} is missing"));
            let known = ["world", "name"].contains(&key.as_str());
            assert!(
                known || row.contains(&format!("`{value}`")),
                "{key} = {value}: {row}"
            );
        }
    }

    #[test]
    fn the_defaults_are_valid_and_download_nothing() {
        let config = Config::parse(DEFAULTS).unwrap();
        assert!(!config.accept_download);
        assert_eq!(config.config_version, VERSION);
        assert_eq!(config.web_server.url(), "http://localhost:8100");
        assert_eq!(Config::parse("").unwrap(), config);
    }

    #[test]
    fn a_file_only_needs_what_differs() {
        let config = Config::parse(
            "accept-download = true\n[web-server]\npublic-url = \"https://map.example.org/\"\n\
             [web-app]\nhires-slider = { max = 900 }",
        )
        .unwrap();
        assert!(config.accept_download && config.web_server.enabled);
        assert_eq!(config.web_server.url(), "https://map.example.org");
        assert_eq!(
            config.web_app.hires_slider,
            Slider {
                min: 0,
                default: 100,
                max: 900
            }
        );
    }

    #[test]
    fn mistakes_are_named() {
        for (text, names) in [
            ("[render]\nthread = 1", "thread"),
            ("[web-server]\nport = 70000", "u16"),
            ("[web-server]\nip = \"home\"", "IP address"),
            (
                "[web-server]\npublic-url = \"map.example.org\"",
                "public-url",
            ),
            ("[players]\nhide-game-modes = [\"god\"]", "god"),
            ("[web-app]\nlowres-slider = { min = 8000 }", "lowres-slider"),
            ("config-version = 2", "newer"),
            ("render", "line 1"),
        ] {
            let error = Config::parse(text).unwrap_err();
            assert!(error.contains(names), "{text}: {error}");
        }
    }

    #[test]
    fn threads_follow_the_machine_unless_set() {
        let config = Config::parse("").unwrap();
        assert_eq!(
            [1, 2, 8, 24].map(|cores| config.limits(cores).threads),
            [1, 1, 2, 8]
        );
        let config = Config::parse("[render]\nthreads = 5").unwrap();
        assert_eq!(config.limits(2).threads, 5);
    }

    #[test]
    fn the_web_app_gets_every_setting() {
        let config = Config::parse("[web-app]\nstart-location = \"a:1\"").unwrap();
        let json = config.web_app.settings_json(&["overworld"]);
        assert_eq!(
            (&json["maps"][0], &json["startLocation"]),
            (&json!("overworld"), &json!("a:1"))
        );
        assert_eq!(
            (&json["hiresSliderMax"], &json["maxZoomDistance"]),
            (&json!(500), &json!(100000))
        );
        let json = Config::parse("").unwrap().web_app.settings_json(&[]);
        assert!(json["startLocation"].is_null());
    }
}
