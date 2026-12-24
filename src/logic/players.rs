//! Who is on the map: the rules, and the JSON the web app reads.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::logic::render::mask::Mask;

/// Game modes by the server's number.
const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];

/// `[players]`
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Players {
    /// Whether players are on the map at all.
    pub enabled: bool,
    update_interval_ms: u64,
    /// Hidden game modes, lower case.
    pub hide_game_modes: Vec<String>,
    /// Hides players who are hidden from anybody.
    pub hide_vanished: bool,
    /// Does not ask players who see nobody else.
    pub ignore_player_hiders: bool,
    /// Hides players with the invisibility effect.
    pub hide_invisible: bool,
    /// Hides sneaking players.
    pub hide_sneaking: bool,
    /// Least sky light.
    pub hide_below_sky_light: u8,
    /// Least block light.
    pub hide_below_block_light: u8,
    /// Leaves out players in other worlds.
    pub hide_in_other_worlds: bool,
    /// `{name}` and placeholders.
    pub name_format: String,
    /// Whether faces come from Mojang.
    pub skin_download: bool,
}

impl Players {
    /// How often positions are sent.
    pub fn interval(&self) -> Duration {
        Duration::from_millis(self.update_interval_ms.clamp(250, 60_000))
    }
}

/// What only the owner of a player's world can tell; asked once per update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// The sneak key is held.
    pub sneaking: bool,
    /// Has the invisibility effect.
    pub invisible: bool,
    /// Sky light at the head.
    pub sky_light: u8,
    /// Block light at the head.
    pub block_light: u8,
}

/// An online player.
#[derive(Clone, Debug, PartialEq)]
pub struct OnlinePlayer {
    /// The UUID with dashes.
    pub uuid: String,
    /// The name on the map.
    pub label: String,
    /// The key of their world.
    pub world: String,
    /// Where they stand.
    pub position: [f64; 3],
    /// Where they look: yaw and pitch.
    pub rotation: [f32; 2],
    /// The server's number of the game mode.
    pub game_mode: u32,
    /// Hidden with `/soulmap hide` or by the permission.
    pub hidden: bool,
    /// Another plugin hides them from everybody.
    pub vanished: bool,
    /// `None` as long as nobody asked.
    pub details: Option<Details>,
}

/// Whether [`Details`] matter with these rules.
pub fn needs_details(rules: &Players) -> bool {
    rules.hide_sneaking
        || rules.hide_invisible
        || rules.hide_below_sky_light > 0
        || rules.hide_below_block_light > 0
}

/// Whether a player is on the map.
pub fn is_visible(rules: &Players, player: &OnlinePlayer) -> bool {
    if !rules.enabled || player.hidden || (rules.hide_vanished && player.vanished) {
        return false;
    }
    let mode = MODES.get(player.game_mode as usize);
    if mode.is_some_and(|mode| rules.hide_game_modes.iter().any(|m| m == mode)) {
        return false;
    }
    if !needs_details(rules) {
        return true;
    }
    // Unknown is hidden: better a second late than somebody seen who must not be.
    player.details.is_some_and(|d| {
        !(rules.hide_sneaking && d.sneaking
            || rules.hide_invisible && d.invisible
            || d.sky_light < rules.hide_below_sky_light
            || d.block_light < rules.hide_below_block_light)
    })
}

/// What of a map decides about its player list: the world it shows and its render mask.
#[derive(Clone, Copy, Debug)]
pub struct Shows<'a> {
    /// The key of the world.
    pub world: &'a str,
    /// The render mask.
    pub mask: &'a Mask,
}

impl Shows<'_> {
    /// Whether the map shows where a player stands.
    fn uncovers(&self, player: &OnlinePlayer) -> bool {
        let [x, y, z] = player.position.map(|v| v.floor() as i32);
        self.mask.shows(x, y, z)
    }
}

/// Whether a player is in the player list at all: visible by the rules, and where they stand is
/// on a map of their world. Somebody in a world that is left out, or in a place every mask
/// leaves out, is nowhere, or their coordinates would be in other maps' lists.
pub fn is_shown(rules: &Players, player: &OnlinePlayer, maps: &[Shows<'_>]) -> bool {
    is_visible(rules, player)
        && maps
            .iter()
            .any(|map| map.world == player.world && map.uncovers(player))
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// `players.json` of a map; `players` are the shown ones ([`is_shown`]).
pub fn to_json(rules: &Players, map: Shows<'_>, players: &[&OnlinePlayer]) -> String {
    let shown = players.iter().filter(|p| {
        if p.world == map.world {
            map.uncovers(p)
        } else {
            !rules.hide_in_other_worlds
        }
    });
    let players: Vec<Value> = shown
        .map(|p| {
            let [x, y, z] = p.position.map(round);
            let [yaw, pitch] = p.rotation.map(|v| round(f64::from(v)));
            json!({
                "uuid": p.uuid,
                "name": p.label,
                "foreign": p.world != map.world,
                "position": {"x": x, "y": y, "z": z},
                "rotation": {"pitch": pitch, "yaw": yaw, "roll": 0},
            })
        })
        .collect();
    json!({ "players": players }).to_string()
}

/// A text without colour codes (`§a`, `&a`, `&#ff0000`) and MiniMessage tags (`<red>`), which
/// other plugins' placeholders may have.
pub fn plain(text: &str) -> String {
    let is_code = |c: char| {
        c.is_ascii_digit() || matches!(c.to_ascii_lowercase(), 'a'..='f' | 'k'..='o' | 'r' | 'x')
    };
    let is_tag = |tag: &str| {
        let name = tag.strip_prefix('/').unwrap_or(tag);
        name.starts_with(|c: char| c.is_ascii_lowercase() || c == '#')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '#' | ':' | '-'))
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if matches!(c, '§' | '&') {
            let is_hex = after.strip_prefix('#').is_some_and(|hex| {
                hex.len() >= 6 && hex.bytes().take(6).all(|b| b.is_ascii_hexdigit())
            });
            if is_hex {
                rest = &after[7..];
                continue;
            }
            if after.starts_with(is_code) {
                rest = &after[1..];
                continue;
            }
        }
        if c == '<'
            && let Some(end) = after.find('>')
            && is_tag(&after[..end])
        {
            rest = &after[end + 1..];
            continue;
        }
        out.push(c);
        rest = after;
    }
    out
}

/// A UUID as text.
pub fn uuid_text(uuid: u128) -> String {
    let hex = format!("{uuid:032x}");
    [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ]
    .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn rules(text: &str) -> Players {
        Config::parse(&format!("[players]\n{text}"))
            .unwrap()
            .players
    }

    fn player() -> OnlinePlayer {
        OnlinePlayer {
            uuid: uuid_text(1),
            label: "Alex <b>".to_owned(),
            world: "minecraft:overworld".to_owned(),
            position: [1.234_567, 64.0, -3.5],
            rotation: [90.0, -12.345],
            game_mode: 0,
            hidden: false,
            vanished: false,
            details: Some(Details {
                sky_light: 15,
                ..Details::default()
            }),
        }
    }

    #[test]
    fn everybody_ordinary_is_visible() {
        assert!(is_visible(&rules(""), &player()));
        assert!(!is_visible(&rules("enabled = false"), &player()));
    }

    #[test]
    fn hidden_players_stay_hidden() {
        let rules = rules("");
        let hidden = |change: fn(&mut OnlinePlayer)| {
            let mut player = player();
            change(&mut player);
            !is_visible(&rules, &player)
        };
        assert!(hidden(|p| p.hidden = true));
        assert!(hidden(|p| p.vanished = true));
        assert!(hidden(|p| p.game_mode = 3));
        assert!(hidden(|p| p.details = Some(Details {
            invisible: true,
            ..Details::default()
        })));
        assert!(hidden(|p| p.details = None));
        assert!(!hidden(|p| p.details = Some(Details {
            sneaking: true,
            ..Details::default()
        })));
    }

    #[test]
    fn rules_can_be_turned_on_and_off() {
        let sneaking = OnlinePlayer {
            details: Some(Details {
                sneaking: true,
                sky_light: 3,
                ..Details::default()
            }),
            ..player()
        };
        assert!(!is_visible(&rules("hide-sneaking = true"), &sneaking));
        assert!(!is_visible(&rules("hide-below-sky-light = 4"), &sneaking));
        assert!(is_visible(&rules("hide-below-sky-light = 3"), &sneaking));
        assert!(!is_visible(&rules("hide-below-block-light = 1"), &sneaking));
        let open = rules("hide-invisible = false\nhide-vanished = false\nhide-game-modes = []");
        assert!(!needs_details(&open));
        let ghost = OnlinePlayer {
            vanished: true,
            game_mode: 3,
            details: None,
            ..player()
        };
        assert!(is_visible(&open, &ghost));
    }

    #[test]
    fn colour_codes_and_tags_are_removed() {
        for (text, wanted) in [
            ("&c[Admin] &rAlex", "[Admin] Alex"),
            ("§x§f§f§0§0§0§0Alex", "Alex"),
            ("&#ff0000Alex", "Alex"),
            ("<red><bold>[A]</bold></red> <#00ff00>x", "[A] x"),
            (
                "Fish & Chips <3 & more > less",
                "Fish & Chips <3 & more > less",
            ),
            ("§", "§"),
            ("&#ff", "&#ff"),
            ("Ä&äö", "Ä&äö"),
        ] {
            assert_eq!(plain(text), wanted, "{text}");
        }
    }

    #[test]
    fn the_json_has_what_the_web_app_reads() {
        let player = player();
        let everything = Mask::default();
        let nether = Shows {
            world: "minecraft:the_nether",
            mask: &everything,
        };
        let json = to_json(&rules(""), nether, &[&player]);
        let json: Value = serde_json::from_str(&json).unwrap();
        let first = &json["players"][0];
        assert_eq!(first["uuid"], "00000000-0000-0000-0000-000000000001");
        assert_eq!(
            (&first["name"], &first["foreign"]),
            (&json!("Alex <b>"), &json!(true))
        );
        assert_eq!(first["position"]["x"], 1.23);
        assert_eq!(first["rotation"]["yaw"], 90.0);
        let own = rules("hide-in-other-worlds = true");
        assert_eq!(to_json(&own, nether, &[&player]), r#"{"players":[]}"#);
    }

    #[test]
    fn nobody_is_listed_where_no_map_shows_them() {
        let player = player();
        let rules = rules("");
        let everything = Mask::default();
        let far = toml::from_str::<crate::logic::render::mask::MaskEntry>("min-x = 100").unwrap();
        let far = Mask::new(vec![far]);
        let shows = |world, mask| Shows { world, mask };
        let own = shows(player.world.as_str(), &everything);
        let masked = shows(player.world.as_str(), &far);
        let other = shows("minecraft:other", &everything);
        assert!(is_shown(&rules, &player, &[own]));
        assert!(!is_shown(&rules, &player, &[other]));
        assert!(!is_shown(&rules, &player, &[other, masked]));
        // Shown by one map of the world: not on the other one, whose mask leaves them out.
        assert!(is_shown(&rules, &player, &[masked, own]));
        assert_eq!(to_json(&rules, masked, &[&player]), r#"{"players":[]}"#);
        assert_ne!(to_json(&rules, own, &[&player]), r#"{"players":[]}"#);
    }
}
