//! The file of a map, `maps/<id>.toml`, with the defaults for each kind of world.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::logic::chunk::{ChunkRules, Hasher};
use crate::logic::color::Color;
use crate::logic::markers::MarkerSet;
use crate::logic::render::Settings;
use crate::logic::render::mask::{Mask, MaskEntry};

/// Bumped when the renderer draws the same world differently: every map then renders again.
const RENDER_VERSION: u64 = 2;

/// A map as its file describes it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct MapConfig {
    /// The key of the world it shows, e.g. `minecraft:overworld`.
    pub world: String,
    /// Its name in the web app.
    pub name: String,
    /// Maps with lower numbers come first.
    #[serde(default)]
    pub sorting: i32,
    /// Where it opens; the world's spawn when not set.
    #[serde(default)]
    pub start_pos: Option<[i32; 2]>,
    /// Colour of the sky.
    #[serde(default = "sky_color")]
    pub sky_color: String,
    /// Colour below the world.
    #[serde(default = "void_color")]
    pub void_color: String,
    /// Sky light when the map opens, 0 to 1.
    #[serde(default = "one")]
    pub sky_light: f32,
    /// Light every block gets, 0 to 1.
    #[serde(default)]
    pub ambient_light: f32,
    /// Caves below this height are left out.
    #[serde(default = "caves")]
    pub remove_caves_below_y: i32,
    /// Only what lies this far below the sea floor counts as cave.
    #[serde(default = "ocean_floor")]
    pub cave_detection_ocean_floor: i32,
    /// Lit caves stay.
    #[serde(default)]
    pub cave_detection_uses_block_light: bool,
    /// Ticks players must have been near a chunk.
    #[serde(default)]
    pub min_inhabited_time: i64,
    /// What the map shows.
    #[serde(default)]
    pub render_mask: Vec<MaskEntry>,
    /// Draws the cut at the mask's edge.
    #[serde(default = "yes")]
    pub render_edges: bool,
    /// Sky light at the cut.
    #[serde(default = "edge_light")]
    pub edge_light_strength: u8,
    /// The tilted view.
    #[serde(default = "yes")]
    pub enable_perspective_view: bool,
    /// The view from above.
    #[serde(default = "yes")]
    pub enable_flat_view: bool,
    /// Flying freely.
    #[serde(default = "yes")]
    pub enable_free_flight_view: bool,
    /// The 3D models near the camera.
    #[serde(default = "yes")]
    pub enable_hires: bool,
    /// Draws chunks without light data fully lit.
    #[serde(default)]
    pub ignore_missing_light_data: bool,
    /// Fixed markers.
    #[serde(default)]
    pub marker_sets: BTreeMap<String, MarkerSet>,
}

fn sky_color() -> String {
    "#7dabff".to_owned()
}
fn void_color() -> String {
    "#000000".to_owned()
}
fn one() -> f32 {
    1.0
}
fn caves() -> i32 {
    55
}
fn ocean_floor() -> i32 {
    -5
}
fn edge_light() -> u8 {
    8
}
fn yes() -> bool {
    true
}

/// The kind of a world, for the defaults of its map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    /// Like the overworld.
    Normal,
    /// Like the Nether.
    Nether,
    /// Like the End.
    End,
}

/// Whether an id can name a file and a part of a URL.
pub fn is_map_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The map id for a world: `minecraft:the_nether` becomes `the_nether`.
pub fn id_for_world(dimension: &str) -> String {
    let name = dimension
        .strip_prefix("minecraft:")
        .unwrap_or(dimension)
        .to_ascii_lowercase();
    let id: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if id.is_empty() { "map".to_owned() } else { id }
}

/// `the_nether` becomes `The Nether`.
fn title(id: &str) -> String {
    let words = id
        .split(['_', '-'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let (first, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
            first.to_uppercase() + rest
        });
    words.collect::<Vec<_>>().join(" ")
}

/// The file written for a new world.
pub fn template(dimension: &str, environment: Environment, sorting: i32) -> String {
    let (sky, void, ambient, caves) = match environment {
        Environment::Normal => ("#7dabff", "#000000", "0.1", 55),
        Environment::Nether => ("#290000", "#150000", "0.6", -10000),
        Environment::End => ("#080010", "#080010", "0.6", -10000),
    };
    let mask = if environment == Environment::Nether {
        "render-mask = [\n    # The Nether's ceiling, so the map can look in from above.\n    \
         { subtract = true, min-y = 90, max-y = 127 },\n]"
    } else {
        "render-mask = []"
    };
    include_str!("../map.toml")
        .replace("${world}", &dimension.escape_default().to_string())
        .replace("${name}", &title(&id_for_world(dimension)))
        .replace("${sorting}", &sorting.to_string())
        .replace("${sky-color}", sky)
        .replace("${void-color}", void)
        .replace("${ambient-light}", ambient)
        .replace("${remove-caves-below-y}", &caves.to_string())
        .replace("render-mask = []", mask)
}

impl MapConfig {
    /// Reads a file. The error names the line.
    pub fn parse(text: &str) -> Result<MapConfig, String> {
        let config: MapConfig = toml::from_str(text).map_err(|e| e.to_string())?;
        for (key, color) in [
            ("sky-color", &config.sky_color),
            ("void-color", &config.void_color),
        ] {
            if Color::parse(color).is_none() {
                return Err(format!("{key}: \"{color}\" is no colour like #7dabff"));
            }
        }
        for (key, value) in [
            ("sky-light", config.sky_light),
            ("ambient-light", config.ambient_light),
        ] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{key}: {value} is not between 0 and 1"));
            }
        }
        if config.edge_light_strength > 15 {
            return Err("edge-light-strength: more than 15".to_owned());
        }
        if !(config.enable_perspective_view
            || config.enable_flat_view
            || config.enable_free_flight_view)
        {
            return Err("every view is off: turn on at least one enable-…-view".to_owned());
        }
        Ok(config)
    }

    /// What the renderer needs.
    pub fn settings(&self, has_skylight: bool) -> Settings {
        Settings {
            ambient_light: self.ambient_light,
            remove_caves_below_y: self.remove_caves_below_y,
            cave_detection_ocean_floor: self.cave_detection_ocean_floor,
            cave_detection_uses_block_light: self.cave_detection_uses_block_light,
            mask: Mask::new(self.render_mask.clone()),
            render_edges: self.render_edges && !self.render_mask.is_empty(),
            edge_light: self.edge_light_strength,
            has_skylight,
            top_only: !self.enable_perspective_view && !self.enable_free_flight_view,
        }
    }

    /// What the renderer asks of chunks.
    pub fn rules(&self, has_skylight: bool) -> ChunkRules {
        ChunkRules {
            min_inhabited_time: self.min_inhabited_time,
            ignore_missing_light: self.ignore_missing_light_data,
            has_skylight,
        }
    }

    /// What tells render masks apart; 0: everything is shown.
    pub fn mask_hash(&self) -> u64 {
        if self.render_mask.is_empty() {
            return 0;
        }
        let mut hash = Hasher::default();
        hash.write_str(&format!("{:?}", self.render_mask));
        hash.finish()
    }

    /// A number for everything that changes how tiles look, names and markers left out.
    pub fn render_hash(&self, has_skylight: bool, resources: u64) -> u64 {
        let mut hash = Hasher::default();
        hash.write(RENDER_VERSION);
        hash.write(resources);
        hash.write(u64::from(self.enable_hires));
        hash.write_str(&format!(
            "{:?}{:?}",
            self.settings(has_skylight),
            self.rules(has_skylight)
        ));
        hash.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mask_in_the_docs_works() {
        let docs = include_str!("../docs/configuration.md");
        let example = docs.split("```toml\n").nth(1).unwrap();
        let example = example.split("```").next().unwrap();
        let map = MapConfig::parse(&format!("world = \"w\"\nname = \"n\"\n{example}")).unwrap();
        let mask = crate::logic::render::mask::Mask::new(map.render_mask);
        assert!(mask.shows(0, 64, 0) && !mask.shows(2100, 64, 0));
        assert!(!mask.shows(320, 20, -40) && mask.shows(320, 64, -40));
    }

    #[test]
    fn templates_are_valid_for_every_kind_of_world() {
        for (key, environment) in [
            ("minecraft:overworld", Environment::Normal),
            ("minecraft:the_nether", Environment::Nether),
            ("minecraft:the_end", Environment::End),
            ("plugin:My World/\"1\"", Environment::Normal),
        ] {
            let config = MapConfig::parse(&template(key, environment, 3)).unwrap();
            assert_eq!((config.world.as_str(), config.sorting), (key, 3));
            assert_eq!(
                config.render_mask.is_empty(),
                environment != Environment::Nether
            );
        }
        let nether = MapConfig::parse(&template("minecraft:the_nether", Environment::Nether, 0));
        assert_eq!(nether.unwrap().name, "The Nether");
    }

    #[test]
    fn ids_are_safe_in_paths_and_urls() {
        assert_eq!(id_for_world("minecraft:the_end"), "the_end");
        for world in ["plugin:My World/../x", "a:ä", ":", "minecraft:"] {
            assert!(is_map_id(&id_for_world(world)), "{world}");
        }
        for bad in ["", "..", "a/b", "A", "a.b", &"x".repeat(65)] {
            assert!(!is_map_id(bad), "{bad}");
        }
    }

    #[test]
    fn mistakes_are_reported() {
        let parse = |line: &str| MapConfig::parse(&format!("world = \"w\"\nname = \"n\"\n{line}"));
        assert!(parse("").is_ok());
        for bad in [
            "sky-color = \"blue\"",
            "ambient-light = 2.0",
            "edge-light-strength = 16",
            "remove-caves = 3",
            "render-mask = [{ minx = 3 }]",
            "enable-flat-view = false\nenable-perspective-view = false\nenable-free-flight-view = false",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse("sorting = \"x\"").unwrap_err().contains("line 3"));
    }

    #[test]
    fn only_changes_that_are_seen_render_again() {
        let config =
            MapConfig::parse(&template("minecraft:overworld", Environment::Normal, 0)).unwrap();
        let hash = |config: &MapConfig| config.render_hash(true, 1);
        let renamed = MapConfig {
            name: "x".to_owned(),
            sorting: 9,
            ..config.clone()
        };
        assert_eq!(hash(&config), hash(&renamed));
        let deeper = MapConfig {
            remove_caves_below_y: 0,
            ..config.clone()
        };
        assert_ne!(hash(&config), hash(&deeper));
        assert_ne!(hash(&config), config.render_hash(true, 2));
    }
}
