//! Block states: their text form, and the blockstate files that choose models for them.

use std::fmt;

use serde_json::Value;

use super::pack::key;

/// A block with its properties, sorted by name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockState {
    /// The block's key, e.g. `minecraft:oak_stairs`.
    pub id: String,
    /// Its properties, sorted by name.
    pub properties: Vec<(String, String)>,
}

impl BlockState {
    /// A state of a block.
    pub fn new(id: &str, mut properties: Vec<(String, String)>) -> BlockState {
        properties.sort();
        BlockState {
            id: key(id),
            properties,
        }
    }

    /// Reads `minecraft:oak_log[axis=x]`.
    pub fn parse(text: &str) -> Option<BlockState> {
        let (id, properties) = match text.trim().split_once('[') {
            Some((id, rest)) => (id, rest.strip_suffix(']')?),
            None => (text.trim(), ""),
        };
        if id.is_empty() {
            return None;
        }
        Some(BlockState::new(id.trim(), parse_properties(properties)?))
    }

    /// The value of a property.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Whether it has all of some properties.
    pub fn has_all(&self, properties: &[(String, String)]) -> bool {
        properties
            .iter()
            .all(|(name, value)| self.get(name) == Some(value))
    }
}

impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)?;
        for (i, (name, value)) in self.properties.iter().enumerate() {
            write!(f, "{}{name}={value}", if i == 0 { '[' } else { ',' })?;
        }
        f.write_str(if self.properties.is_empty() { "" } else { "]" })
    }
}

fn parse_properties(text: &str) -> Option<Vec<(String, String)>> {
    text.split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let (name, value) = part.split_once('=')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// When a part of a blockstate file applies.
#[derive(Clone, Debug, PartialEq)]
enum Condition {
    /// The property has one of the values.
    Property(String, Vec<String>),
    And(Vec<Condition>),
    Or(Vec<Condition>),
}

impl Condition {
    fn matches(&self, state: &BlockState) -> bool {
        match self {
            Condition::Property(name, values) => state
                .get(name)
                .is_some_and(|v| values.iter().any(|value| value == v)),
            Condition::And(all) => all.iter().all(|c| c.matches(state)),
            Condition::Or(any) => any.iter().any(|c| c.matches(state)),
        }
    }

    /// The `when` of a multipart entry.
    fn parse(value: &Value, depth: u32) -> Condition {
        let list = |value: &Value| -> Vec<Condition> {
            let items = value.as_array().into_iter().flatten();
            // Vanilla nests one level; a hostile pack must not exhaust the stack.
            items
                .filter(|_| depth < 16)
                .map(|v| Condition::parse(v, depth + 1))
                .collect()
        };
        let entries = value.as_object().into_iter().flatten();
        Condition::And(
            entries
                .map(|(name, value)| match name.as_str() {
                    "OR" => Condition::Or(list(value)),
                    "AND" => Condition::And(list(value)),
                    _ => {
                        let text = match value {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        };
                        let values = text.split('|').map(str::to_lowercase).collect();
                        Condition::Property(name.to_lowercase(), values)
                    }
                })
                .collect(),
        )
    }
}

/// One model a state may show.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// The model's key.
    pub model: String,
    /// Whether it is drawn as a liquid.
    pub liquid: bool,
    /// Rotation in degrees by axis.
    pub rotation: [f32; 3],
    /// Whether textures keep their direction in the world.
    pub uv_lock: bool,
    /// How often it is chosen.
    pub weight: f64,
}

impl Variant {
    fn parse(value: &Value) -> Variant {
        let number = |name: &str| value[name].as_f64().unwrap_or(0.0) as f32;
        Variant {
            model: key(value["model"].as_str().unwrap_or("bluemap:block/missing")),
            liquid: value["renderer"].as_str() == Some("bluemap:liquid"),
            rotation: [number("x"), number("y"), number("z")],
            uv_lock: value["uvlock"].as_bool().unwrap_or(false),
            weight: value["weight"].as_f64().unwrap_or(1.0).max(0.0),
        }
    }

    /// `apply` or a variant: one model, or a list to choose from.
    fn parse_list(value: &Value) -> Vec<Variant> {
        match value {
            Value::Array(list) => list.iter().map(Variant::parse).collect(),
            _ => vec![Variant::parse(value)],
        }
    }
}

/// Names and values.
type Properties = Vec<(String, String)>;

/// A blockstate file.
#[derive(Clone, Debug)]
pub struct StateFile {
    /// The first entry that matches is shown, else the default, else the first.
    variants: Vec<(Properties, Vec<Variant>)>,
    default: Option<Vec<Variant>>,
    /// Every entry that matches is shown.
    multipart: Vec<(Condition, Vec<Variant>)>,
}

impl StateFile {
    /// Reads a blockstate file.
    pub fn parse(json: &Value) -> StateFile {
        let mut file = StateFile {
            variants: Vec::new(),
            default: None,
            multipart: Vec::new(),
        };
        for (name, value) in json["variants"].as_object().into_iter().flatten() {
            let variants = Variant::parse_list(value);
            if matches!(name.as_str(), "" | "default" | "normal") {
                file.default = Some(variants);
            } else if let Some(condition) = parse_properties(&name.to_lowercase()) {
                file.variants.push((condition, variants));
            }
        }
        for part in json["multipart"].as_array().into_iter().flatten() {
            if part["apply"].is_null() {
                continue;
            }
            let condition = Condition::parse(&part["when"], 0);
            file.multipart
                .push((condition, Variant::parse_list(&part["apply"])));
        }
        file
    }

    /// What a state shows: of every list, the renderer picks one variant by position.
    pub fn select(&self, state: &BlockState) -> Vec<&[Variant]> {
        let variant = self
            .variants
            .iter()
            .find(|(condition, _)| state.has_all(condition))
            .map(|(_, variants)| variants)
            .or(self.default.as_ref())
            .or(self.variants.first().map(|(_, variants)| variants));
        let parts = self
            .multipart
            .iter()
            .filter(|(c, _)| c.matches(state))
            .map(|(_, v)| v);
        variant
            .into_iter()
            .chain(parts)
            .map(Vec::as_slice)
            .collect()
    }

    /// Every variant it names.
    pub fn all(&self) -> impl Iterator<Item = &Variant> {
        let variants = self.variants.iter().map(|(_, v)| v).chain(&self.default);
        variants
            .chain(self.multipart.iter().map(|(_, v)| v))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state(text: &str) -> BlockState {
        BlockState::parse(text).unwrap()
    }

    fn models(file: &StateFile, text: &str) -> Vec<String> {
        let state = state(text);
        let lists = file.select(&state);
        lists
            .iter()
            .map(|v| v[0].model.trim_start_matches("minecraft:").to_owned())
            .collect()
    }

    #[test]
    fn states_read_and_write_sorted() {
        assert_eq!(
            state("oak_log[b=2, a=1]").to_string(),
            "minecraft:oak_log[a=1,b=2]"
        );
        assert_eq!(state("minecraft:stone"), state("stone[]"));
        assert_eq!(state("x:y[a=1]").get("a"), Some("1"));
        for bad in ["", "[a=1]", "stone[a=1", "stone[a]"] {
            assert_eq!(BlockState::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn variants_show_the_first_match_or_the_default() {
        let file = StateFile::parse(&json!({"variants": {
            "axis=x,lit=true": {"model": "a", "x": 90},
            "axis=x": {"model": "b"},
            "": [{"model": "c", "weight": 3}, {"model": "d"}]}}));
        assert_eq!(models(&file, "log[axis=x,lit=true]"), ["a"]);
        assert_eq!(models(&file, "log[axis=x,lit=false]"), ["b"]);
        assert_eq!(models(&file, "log[axis=y]"), ["c"]);
        assert_eq!(file.all().count(), 4);
    }

    #[test]
    fn without_a_match_or_default_the_first_shows() {
        let file = StateFile::parse(
            &json!({"variants": {"a=1": {"model": "one"}, "a=2": {"model": "two"}}}),
        );
        assert_eq!(models(&file, "x"), ["one"]);
        assert!(StateFile::parse(&json!({})).select(&state("x")).is_empty());
    }

    #[test]
    fn multipart_shows_every_match() {
        let file = StateFile::parse(&json!({"multipart": [
            {"apply": {"model": "post"}},
            {"when": {"north": "true"}, "apply": {"model": "north"}},
            {"when": {"east": true}, "apply": {"model": "east", "uvlock": true}},
            {"when": {"OR": [{"south": "low|tall"}, {"west": "low", "up": "true"}]}, "apply": {"model": "or"}},
            {"when": {"AND": [{"north": "true"}, {"east": "true"}]}, "apply": {"model": "and"}},
            {"when": {"north": "true"}}]}));
        assert_eq!(
            models(&file, "wall[north=true,east=true]"),
            ["post", "north", "east", "and"]
        );
        assert_eq!(models(&file, "wall[south=tall]"), ["post", "or"]);
        assert_eq!(models(&file, "wall[west=low]"), ["post"]);
        assert_eq!(models(&file, "wall[west=low,up=true]"), ["post", "or"]);
    }
}
