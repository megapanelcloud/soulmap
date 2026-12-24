//! BlueMap's own files: block settings, tints and default states.

use super::*;

/// The overrides of `blockProperties.json`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PropsOverride {
    pub(super) culling: Option<bool>,
    pub(super) occluding: Option<bool>,
    pub(super) always_waterlogged: Option<bool>,
    pub(super) random_offset: Option<bool>,
    pub(super) culling_identical: Option<bool>,
}

/// Settings by block: the first entry whose properties a state has applies.
pub(super) type ByBlock<T> = HashMap<String, Vec<(Vec<(String, String)>, T)>>;

pub(super) fn find<'a, T>(map: &'a ByBlock<T>, state: &BlockState) -> Option<&'a T> {
    let entries = map.get(&state.id)?;
    entries
        .iter()
        .find(|(properties, _)| state.has_all(properties))
        .map(|(_, value)| value)
}

pub(super) fn color_map(packs: &Packs, name: &str) -> Option<ColorMap> {
    let image = Image::decode(&packs.read(&key_path("assets", "textures", &key(name), ".png"))?)?;
    (image.width == 256).then(|| ColorMap(image.argb().collect()))
}

/// Reads a JSON object by block state from every pack; what an important pack sets stays.
pub(super) fn read_by_block<T>(
    packs: &Packs,
    file: &str,
    parse: impl Fn(&Value) -> Option<T>,
) -> ByBlock<T> {
    let mut found: ByBlock<T> = HashMap::new();
    for bytes in packs.read_in_namespaces("assets", file) {
        let Some(Value::Object(entries)) = parse_json(&bytes) else {
            continue;
        };
        for (name, value) in &entries {
            let (Some(state), Some(value)) = (BlockState::parse(name), parse(value)) else {
                continue;
            };
            let list = found.entry(state.id).or_default();
            if !list
                .iter()
                .any(|(properties, _)| *properties == state.properties)
            {
                list.push((state.properties, value));
            }
        }
    }
    found
}

pub(super) fn read_props(packs: &Packs) -> ByBlock<PropsOverride> {
    read_by_block(packs, "blockProperties.json", |value| {
        Some(PropsOverride {
            culling: value["culling"].as_bool(),
            occluding: value["occluding"].as_bool(),
            always_waterlogged: value["alwaysWaterlogged"].as_bool(),
            random_offset: value["randomOffset"].as_bool(),
            culling_identical: value["cullingIdentical"].as_bool(),
        })
    })
}

pub(super) fn read_tints(packs: &Packs) -> ByBlock<Tint> {
    read_by_block(packs, "blockColors.json", |value| {
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Some(
            match text
                .trim_start_matches("@minecraft:")
                .trim_start_matches('@')
            {
                "water" => Tint::Water,
                "grass" => Tint::Grass,
                "foliage" => Tint::Foliage,
                "dry_foliage" => Tint::DryFoliage,
                other => match Color::parse(other) {
                    Some(color) => Tint::Fixed(color.premultiplied()),
                    None => Tint::Map(Arc::new(color_map(packs, other)?)),
                },
            },
        )
    })
}

pub(super) fn read_defaults(packs: &Packs) -> HashMap<String, Vec<(String, String)>> {
    let mut defaults = HashMap::new();
    for bytes in packs.read_in_namespaces("data", "defaultBlockstates.json") {
        let Some(Value::Object(entries)) = parse_json(&bytes) else {
            continue;
        };
        for (id, state) in entries {
            if let Some(state) = state.as_str().and_then(BlockState::parse) {
                defaults.entry(key(&id)).or_insert(state.properties);
            }
        }
    }
    defaults
}
