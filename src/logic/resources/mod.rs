//! Everything the renderer knows about blocks and biomes: built once from resource packs, the
//! extensions built into the plugin and the client jar, then read by every render thread.

pub mod biome;
mod extras;
pub mod model;
pub mod pack;
pub mod state;
pub mod texture;

use extras::{ByBlock, PropsOverride, color_map, find, read_defaults, read_props, read_tints};

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, PoisonError, RwLock};

use serde_json::Value;

use crate::logic::color::Color;
use crate::logic::math::Mat4;
use biome::{Biome, ColorMap, ColorMaps, SimplexNoise};
use model::{BakedFace, Liquid, Model};
use pack::{Packs, key, key_path, parse_json};
use state::{BlockState, StateFile, Variant};
use texture::{Gallery, Image, MISSING, Texture, TextureLoader};

/// What gives a block its tint.
#[derive(Clone, Debug)]
pub enum Tint {
    /// Always the same.
    Fixed(Color),
    /// The biome's water colour.
    Water,
    /// The biome's grass colour.
    Grass,
    /// The biome's leaf colour.
    Foliage,
    /// The biome's leaf litter colour.
    DryFoliage,
    /// A colour map of a resource pack.
    Map(Arc<ColorMap>),
}

/// How a block's neighbours see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockProps {
    /// Hides the faces of neighbours.
    pub culling: bool,
    /// Darkens the corners of neighbours.
    pub occluding: bool,
    /// Is always in water (kelp, seagrass).
    pub always_waterlogged: bool,
    /// Stands a little off the middle (flowers).
    pub random_offset: bool,
    /// Hides the faces to the same block (glass).
    pub culling_identical: bool,
}

/// What one variant of a block draws.
#[derive(Clone, Debug)]
pub enum Shape {
    /// The faces of a model.
    Faces(Vec<BakedFace>),
    /// A liquid.
    Liquid(Liquid),
}

/// Shapes of which one is chosen by position.
#[derive(Clone, Debug)]
pub struct Choice {
    /// The shapes and how often each is chosen.
    pub shapes: Vec<(f64, Arc<Shape>)>,
    /// The sum of the weights.
    pub total: f64,
}

/// Everything about a block state, resolved.
#[derive(Clone, Debug)]
pub struct BlockInfo {
    /// The state.
    pub state: BlockState,
    /// Its effect on neighbours.
    pub props: BlockProps,
    /// What it draws: one shape of every choice.
    pub choices: Vec<Choice>,
    /// Its tint.
    pub tint: Tint,
    /// Whether it is an air block.
    pub is_air: bool,
    /// Whether it is water itself.
    pub is_water: bool,
    /// Whether water is drawn in it, too.
    pub in_water: bool,
    /// The `level` of a liquid.
    pub liquid_level: u8,
}

impl BlockInfo {
    /// Whether it holds water.
    pub fn has_water(&self) -> bool {
        self.is_water || self.in_water
    }
}

/// Blocks, biomes and textures.
#[derive(Debug)]
pub struct Resources {
    files: HashMap<String, StateFile>,
    models: HashMap<String, Model>,
    /// The numbered textures.
    pub gallery: Gallery,
    props: ByBlock<PropsOverride>,
    tints: ByBlock<Tint>,
    /// The properties of blocks that chunks store by name alone.
    defaults: HashMap<String, Vec<(String, String)>>,
    biomes: HashMap<String, Arc<Biome>>,
    default_biome: Arc<Biome>,
    /// Swamp grass.
    pub noise: SimplexNoise,
    blocks: RwLock<HashMap<BlockState, Arc<BlockInfo>>>,
    /// Air.
    pub air: Arc<BlockInfo>,
    /// Water as it stands in waterlogged blocks.
    pub water: Arc<BlockInfo>,
}

impl Resources {
    /// Loads everything. `gallery` holds the textures numbered by earlier runs.
    pub fn load(packs: &Packs, mut gallery: Gallery) -> Resources {
        let mut files = HashMap::new();
        for name in packs.keys("assets", "blockstates", ".json") {
            if let Some(json) = packs.json(&key_path("assets", "blockstates", &name, ".json")) {
                files.insert(name, StateFile::parse(&json));
            }
        }

        let read = |name: &str| packs.json(&key_path("assets", "models", name, ".json"));
        let mut models: HashMap<String, Model> = HashMap::new();
        for variant in files.values().flat_map(StateFile::all) {
            if !models.contains_key(&variant.model)
                && let Some(model) = Model::load(&variant.model, &read)
            {
                models.insert(variant.model.clone(), model);
            }
        }

        let loader = TextureLoader::new(packs);
        let mut textures: BTreeMap<String, Texture> = BTreeMap::new();
        for name in models
            .values()
            .flat_map(Model::used_textures)
            .chain([MISSING])
        {
            if !textures.contains_key(name)
                && let Some(texture) = loader.load(name)
            {
                textures.insert(name.to_owned(), texture);
            }
        }
        gallery.put(textures);

        let maps = ColorMaps {
            grass: color_map(packs, "colormap/grass"),
            foliage: color_map(packs, "colormap/foliage"),
            dry_foliage: color_map(packs, "colormap/dry_foliage"),
        };
        let biomes = packs
            .keys("data", "worldgen/biome", ".json")
            .into_iter()
            .filter_map(|name| {
                let data = packs.json(&key_path("data", "worldgen/biome", &name, ".json"))?;
                let biome = Arc::new(Biome::new(&data, &maps));
                Some((name, biome))
            })
            .collect();

        let air = Arc::new(BlockInfo {
            state: BlockState::new("minecraft:air", Vec::new()),
            props: BlockProps::default(),
            choices: Vec::new(),
            tint: Tint::Fixed(Color::WHITE),
            is_air: true,
            is_water: false,
            in_water: false,
            liquid_level: 0,
        });
        let mut resources = Resources {
            files,
            models,
            gallery,
            props: read_props(packs),
            tints: read_tints(packs),
            defaults: read_defaults(packs),
            biomes,
            default_biome: Arc::new(Biome::new(&Value::Null, &maps)),
            noise: SimplexNoise::swamp_grass(),
            blocks: RwLock::new(HashMap::new()),
            water: air.clone(),
            air,
        };
        resources.water = resources.block(&BlockState::new("minecraft:water", Vec::new()));
        resources
    }

    /// Whether there is anything to draw blocks with.
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Counts for the log: blocks, models, textures, biomes.
    pub fn counts(&self) -> [usize; 4] {
        [
            self.files.len(),
            self.models.len(),
            self.gallery.len(),
            self.biomes.len(),
        ]
    }

    /// The state a chunk means with a block's name alone: since 26.1 that is the default state.
    pub fn default_state(&self, id: &str) -> BlockState {
        let id = key(id);
        let properties = self.defaults.get(&id).cloned().unwrap_or_default();
        BlockState { id, properties }
    }

    /// A biome by key.
    pub fn biome(&self, id: &str) -> Arc<Biome> {
        self.biomes.get(id).unwrap_or(&self.default_biome).clone()
    }

    /// A block state, resolved on first use.
    pub fn block(&self, state: &BlockState) -> Arc<BlockInfo> {
        // The map stays whole if a thread died holding the lock: every entry is inserted ready.
        if let Some(info) = self
            .blocks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(state)
        {
            return info.clone();
        }
        let info = Arc::new(self.resolve(state));
        let mut blocks = self.blocks.write().unwrap_or_else(PoisonError::into_inner);
        blocks.entry(state.clone()).or_insert(info).clone()
    }

    fn resolve(&self, state: &BlockState) -> BlockInfo {
        let is_air = matches!(
            state.id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        );
        let file = self.files.get(&state.id).filter(|_| !is_air);
        let lists = file.map(|file| file.select(state)).unwrap_or_default();

        let set = find(&self.props, state).copied().unwrap_or_default();
        // The first model decides what the pack does not say.
        let first = lists
            .iter()
            .flat_map(|l| l.iter())
            .find_map(|v| self.models.get(&v.model));
        let (occluding, culling) = first.map_or((false, false), |model| {
            model.occluding_culling(&self.gallery)
        });
        let props = BlockProps {
            culling: set.culling.unwrap_or(culling),
            occluding: set.occluding.unwrap_or(occluding),
            always_waterlogged: set.always_waterlogged.unwrap_or(false),
            random_offset: set.random_offset.unwrap_or(false),
            culling_identical: set.culling_identical.unwrap_or(false),
        };
        let level = |name: &str| {
            state
                .get(name)
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(0)
                .min(15)
        };
        let tint = if state.id == "minecraft:redstone_wire" {
            Tint::Fixed(Color::new(
                (f32::from(level("power")) + 5.0) / 20.0,
                0.0,
                0.0,
                1.0,
                true,
            ))
        } else {
            find(&self.tints, state)
                .cloned()
                .unwrap_or(Tint::Fixed(Color::WHITE))
        };
        BlockInfo {
            state: state.clone(),
            props,
            choices: lists
                .into_iter()
                .filter_map(|list| self.choice(list))
                .collect(),
            tint,
            is_air,
            is_water: state.id == "minecraft:water",
            in_water: props.always_waterlogged || state.get("waterlogged") == Some("true"),
            liquid_level: level("level"),
        }
    }

    fn choice(&self, variants: &[Variant]) -> Option<Choice> {
        let shapes: Vec<(f64, Arc<Shape>)> = variants
            .iter()
            .map(|variant| (variant.weight, Arc::new(self.shape(variant))))
            .collect();
        let total = shapes.iter().map(|(weight, _)| weight).sum();
        (!shapes.is_empty()).then_some(Choice { shapes, total })
    }

    fn shape(&self, variant: &Variant) -> Shape {
        let Some(model) = self.models.get(&variant.model) else {
            return Shape::Faces(Vec::new());
        };
        if variant.liquid {
            return Shape::Liquid(model.liquid(&self.gallery));
        }
        let [x, y, z] = variant.rotation;
        let rotation = (variant.rotation != [0.0; 3]).then(|| {
            Mat4::IDENTITY
                .translate([-0.5; 3])
                .rotate_yxz(-x, -y, -z)
                .translate([0.5; 3])
        });
        Shape::Faces(model.bake(rotation, variant.uv_lock, &self.gallery))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::logic::resources::pack::Pack;
    use crate::logic::resources::texture::tests::plain;

    /// A small world of blocks: stone, glass, grass, water, kelp, a flower, a lamp.
    pub(crate) fn test_resources() -> Resources {
        Resources::load(&test_packs(), Gallery::default())
    }

    pub(crate) fn test_packs() -> Packs {
        let png =
            |pixel: [u8; 4]| -> &'static [u8] { plain(16, 16, pixel).encode().unwrap().leak() };
        let cube = br##"{"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{
            "down":{"texture":"#all","cullface":"down","tintindex":0},"up":{"texture":"#all","cullface":"up","tintindex":0},
            "north":{"texture":"#all","cullface":"north","tintindex":0},"south":{"texture":"#all","cullface":"south","tintindex":0},
            "west":{"texture":"#all","cullface":"west","tintindex":0},"east":{"texture":"#all","cullface":"east","tintindex":0}}}]}"##;
        let files: Vec<(&'static str, &'static [u8])> = vec![
            ("assets/minecraft/blockProperties.json", br#"{"minecraft:kelp":{"alwaysWaterlogged":true},
                "flower":{"randomOffset":true},"glass":{"cullingIdentical":true}}"#),
            ("assets/minecraft/blockColors.json", br##"{"grass_block":"@grass","water":"@water",
                "wool[color=red]":"#ff0000","wool":255}"##),
            ("assets/minecraft/blockstates/stone.json", br#"{"variants":{"":{"model":"block/stone"}}}"#),
            ("assets/minecraft/blockstates/lamp.json", br#"{"variants":{"lit=true":{"model":"block/lamp"},"lit=false":{"model":"block/stone"}}}"#),
            ("assets/minecraft/blockstates/glass.json", br#"{"variants":{"":{"model":"block/glass"}}}"#),
            ("assets/minecraft/blockstates/grass_block.json", br#"{"variants":{"":[{"model":"block/stone"},{"model":"block/stone","y":90}]}}"#),
            ("assets/minecraft/blockstates/wool.json", br#"{"variants":{"":{"model":"block/stone"}}}"#),
            ("assets/minecraft/blockstates/kelp.json", br#"{"variants":{"":{"model":"block/flower"}}}"#),
            ("assets/minecraft/blockstates/flower.json", br#"{"variants":{"":{"model":"block/flower"}}}"#),
            ("assets/minecraft/blockstates/water.json", br#"{"variants":{"":{"renderer":"bluemap:liquid","model":"block/water"}}}"#),
            ("assets/minecraft/models/block/cube.json", cube),
            ("assets/minecraft/models/block/stone.json", br#"{"parent":"block/cube","textures":{"all":"block/stone"}}"#),
            ("assets/minecraft/models/block/glass.json", br#"{"parent":"block/cube","textures":{"all":"block/glass"}}"#),
            ("assets/minecraft/models/block/lamp.json", br##"{"textures":{"all":"block/stone"},"elements":[{"light_emission":15,
                "from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#all"}}}]}"##),
            ("assets/minecraft/models/block/flower.json", br##"{"textures":{"all":"block/glass"},"elements":[
                {"from":[0,0,8],"to":[16,16,8],"faces":{"north":{"texture":"#all"}}}]}"##),
            ("assets/minecraft/models/block/water.json", br#"{"textures":{"still":"block/water_still","flow":"block/water_flow"}}"#),
            ("assets/minecraft/textures/block/stone.png", png([100, 100, 100, 255])),
            ("assets/minecraft/textures/block/glass.png", png([200, 200, 255, 51])),
            ("assets/minecraft/textures/block/water_still.png", png([180, 180, 180, 153])),
            ("assets/minecraft/textures/block/water_flow.png", png([180, 180, 180, 153])),
            ("assets/bluemap/textures/block/missing.png", png([255, 0, 255, 255])),
            ("data/minecraft/defaultBlockstates.json", br#"{"minecraft:lamp":"minecraft:lamp[lit=false]"}"#),
            ("data/minecraft/worldgen/biome/plains.json", br##"{"temperature":0.8,"downfall":0.4,
                "effects":{"water_color":"#0000ff","grass_color":"#00ff00"}}"##),
            ("data/minecraft/worldgen/biome/desert.json", br##"{"effects":{"water_color":"#ff0000","grass_color":"#ff0000"}}"##),
        ];
        Packs::new(vec![Pack::embedded("test", files.leak())], 104)
    }

    fn block(resources: &Resources, text: &str) -> Arc<BlockInfo> {
        resources.block(&BlockState::parse(text).unwrap())
    }

    #[test]
    fn blocks_are_resolved_with_their_models() {
        let resources = test_resources();
        let stone = block(&resources, "stone");
        assert!(stone.props.culling && stone.props.occluding);
        let glass = block(&resources, "glass");
        assert!(!glass.props.culling && glass.props.occluding && glass.props.culling_identical);
        assert_eq!(block(&resources, "grass_block").choices[0].shapes.len(), 2);
        assert!(block(&resources, "kelp").has_water());
        assert!(block(&resources, "stone[waterlogged=true]").in_water);
        assert_eq!(block(&resources, "water[level=99]").liquid_level, 15);
        assert!(Arc::ptr_eq(&stone, &block(&resources, "stone")));
    }

    #[test]
    fn unknown_blocks_draw_nothing() {
        let resources = test_resources();
        let unknown = block(&resources, "mod:machine[on=true]");
        assert!(unknown.choices.is_empty() && !unknown.props.culling);
        assert!(block(&resources, "cave_air").is_air);
    }

    #[test]
    fn tints_follow_the_most_exact_block_state_first_listed() {
        let resources = test_resources();
        let fixed = |text: &str| match block(&resources, text).tint {
            Tint::Fixed(color) => color.to_argb(),
            _ => 0,
        };
        assert_eq!(fixed("wool[color=red]"), 0xFFFF_0000);
        assert_eq!(fixed("wool[color=blue]"), 0xFF00_00FF);
        assert_eq!(fixed("stone"), 0xFFFF_FFFF);
        assert_eq!(fixed("redstone_wire[power=15]"), 0xFFFF_0000);
        assert!(matches!(block(&resources, "grass_block").tint, Tint::Grass));
    }

    #[test]
    fn names_alone_mean_the_default_state() {
        let resources = test_resources();
        assert_eq!(
            resources.default_state("minecraft:lamp").to_string(),
            "minecraft:lamp[lit=false]"
        );
        assert_eq!(
            resources.default_state("stone").to_string(),
            "minecraft:stone"
        );
    }

    #[test]
    fn biomes_are_found_by_key() {
        let resources = test_resources();
        assert_eq!(
            resources.biome("minecraft:plains").water.to_argb(),
            0xFF00_00FF
        );
        assert_eq!(resources.biome("mod:unknown").temperature, 0.5);
    }
}
