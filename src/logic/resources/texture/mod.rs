//! Textures: decoding, their average colour, and the numbered list the web app loads.

mod image;

pub use image::Image;

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pack::{Packs, key, key_path};
use crate::logic::color::Color;

/// The texture of everything that has none; always number 0.
pub const MISSING: &str = "bluemap:block/missing";
/// What data URLs of pictures start with.
const DATA_URL: &str = "data:image/png;base64,";

/// A texture as `textures.json` lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Texture {
    /// Its key, e.g. `minecraft:block/stone`.
    pub resource_path: String,
    /// Its average colour: red, green, blue, opacity.
    pub color: [f32; 4],
    /// Whether it needs blending (stained glass, water).
    pub half_transparent: bool,
    /// The picture as a data URL.
    pub texture: String,
    /// How an animated one plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation: Option<Animation>,
}

/// The `animation` of a texture's `.mcmeta`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Animation {
    interpolate: bool,
    width: i64,
    height: i64,
    frametime: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frames: Option<Vec<Frame>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Frame {
    index: i64,
    time: i64,
}

impl Animation {
    fn new(meta: &Value) -> Option<Animation> {
        let data = meta.get("animation")?;
        let int = |value: &Value, name: &str| value[name].as_f64().map(|v| v as i64);
        let frametime = int(data, "frametime").unwrap_or(1).max(1);
        let frames: Vec<Frame> = data["frames"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|frame| match frame.as_i64() {
                Some(index) => Frame {
                    index,
                    time: frametime,
                },
                None => Frame {
                    index: int(frame, "index").unwrap_or(0),
                    time: int(frame, "time").unwrap_or(frametime),
                },
            })
            .collect();
        Some(Animation {
            interpolate: data["interpolate"].as_bool().unwrap_or(false),
            width: int(data, "width").unwrap_or(1),
            height: int(data, "height").unwrap_or(1),
            frametime,
            frames: (!frames.is_empty()).then_some(frames),
        })
    }
}

impl Texture {
    fn new(key: &str, image: &Image, png: &[u8], animation: Option<Animation>) -> Texture {
        let c = image.average();
        Texture {
            resource_path: key.to_owned(),
            color: [c.r, c.g, c.b, c.a],
            half_transparent: image.half_transparent(),
            texture: format!("{DATA_URL}{}", BASE64.encode(png)),
            animation,
        }
    }

    /// The average colour.
    pub fn average(&self) -> Color {
        let [r, g, b, a] = self.color;
        Color::new(r, g, b, a, false)
    }
}

/// Reads textures by key from packs, the generated ones of the block atlas included.
#[derive(Debug)]
pub struct TextureLoader<'a> {
    packs: &'a Packs,
    sources: Vec<Value>,
}

impl<'a> TextureLoader<'a> {
    /// Reads the block atlas of every pack.
    pub fn new(packs: &'a Packs) -> TextureLoader<'a> {
        let sources = packs
            .read_all("assets/minecraft/atlases/blocks.json")
            .filter_map(|bytes| super::pack::parse_json(&bytes))
            .flat_map(|mut atlas| match atlas["sources"].take() {
                Value::Array(sources) => sources,
                _ => Vec::new(),
            })
            .collect();
        TextureLoader { packs, sources }
    }

    /// Loads a texture; `None` when no pack has it.
    pub fn load(&self, wanted: &str) -> Option<Texture> {
        if let Some((image, png, animation)) = self.file(wanted) {
            return Some(Texture::new(wanted, &image, &png, animation));
        }
        self.sources
            .iter()
            .find_map(|source| self.generate(source, wanted))
    }

    /// The picture file of a key.
    fn file(&self, key: &str) -> Option<(Image, Vec<u8>, Option<Animation>)> {
        let png = self
            .packs
            .read(&key_path("assets", "textures", key, ".png"))?;
        let animation = self
            .packs
            .json(&key_path("assets", "textures", key, ".png.mcmeta"))
            .and_then(|meta| Animation::new(&meta));
        Some((Image::decode(&png)?, png, animation))
    }

    /// The texture an atlas source makes under another name than its file has.
    fn generate(&self, source: &Value, wanted: &str) -> Option<Texture> {
        let text = |value: &Value| value.as_str().map(key);
        let kind = text(&source["type"])?;
        match kind.as_str() {
            "minecraft:directory" => {
                let (namespace, path) = wanted.split_once(':')?;
                let path = path.strip_prefix(source["prefix"].as_str().unwrap_or(""))?;
                let folder = source["source"].as_str()?;
                let (image, png, animation) = self.file(&format!("{namespace}:{folder}/{path}"))?;
                Some(Texture::new(wanted, &image, &png, animation))
            }
            "minecraft:single" => {
                if text(&source["sprite"])? != wanted {
                    return None;
                }
                let (image, png, animation) = self.file(&text(&source["resource"])?)?;
                Some(Texture::new(wanted, &image, &png, animation))
            }
            "minecraft:unstitch" => {
                let regions = source["regions"].as_array()?;
                let region = regions
                    .iter()
                    .find(|r| text(&r["sprite"]).as_deref() == Some(wanted))?;
                let (image, _, animation) = self.file(&text(&source["resource"])?)?;
                let scale = |size: u32, divisor: &str| {
                    let divisor = source[divisor].as_f64().filter(|&d| d > 0.0);
                    f64::from(size) / divisor.unwrap_or(f64::from(size))
                };
                let (fx, fy) = (
                    scale(image.width, "divisor_x"),
                    scale(image.height, "divisor_y"),
                );
                let part = |name: &str, f: f64| region[name].as_f64().map(|v| (v * f) as u32);
                let image = image.crop(
                    part("x", fx)?,
                    part("y", fy)?,
                    part("width", fx)?,
                    part("height", fy)?,
                )?;
                Some(Texture::new(wanted, &image, &image.encode()?, animation))
            }
            "minecraft:paletted_permutations" => self.permute(source, wanted),
            _ => None,
        }
    }

    /// A texture recoloured with a palette (armor trims and the like).
    fn permute(&self, source: &Value, wanted: &str) -> Option<Texture> {
        let separator = source["separator"].as_str().unwrap_or("_");
        let base = source["textures"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(key)
            .find(|base| {
                wanted
                    .strip_prefix(base.as_str())
                    .is_some_and(|s| s.starts_with(separator))
            })?;
        let suffix = wanted
            .strip_prefix(base.as_str())?
            .strip_prefix(separator)?;
        let palette = key(source["permutations"][suffix].as_str()?);
        let (keys, _, _) = self.file(&key(source["palette_key"].as_str()?))?;
        let (values, _, _) = self.file(&palette)?;
        if (keys.width, keys.height) != (values.width, values.height) {
            return None;
        }
        let map: HashMap<u32, u32> = keys
            .argb()
            .map(|c| c | 0xFF00_0000)
            .zip(values.argb())
            .collect();
        let (mut image, _, animation) = self.file(&base)?;
        let recolored: Vec<u8> = image
            .argb()
            .flat_map(|old| {
                let opaque = old | 0xFF00_0000;
                let new = map.get(&opaque).copied().unwrap_or(opaque);
                let alpha = (old >> 24) * (new >> 24) / 255;
                let [_, r, g, b] = new.to_be_bytes();
                [r, g, b, alpha as u8]
            })
            .collect();
        image.rgba = recolored;
        Some(Texture::new(wanted, &image, &image.encode()?, animation))
    }
}

/// The numbered textures. Rendered tiles name textures by number, so a number is never given
/// to another texture, also not after resource packs changed.
#[derive(Clone, Debug, Default)]
pub struct Gallery {
    textures: Vec<Texture>,
    ids: HashMap<String, u32>,
}

impl Gallery {
    /// Continues the list of an earlier `textures.json`.
    pub fn parse(json: &[u8]) -> Option<Gallery> {
        let textures: Vec<Texture> = serde_json::from_slice(json).ok()?;
        if textures.first()?.resource_path != MISSING {
            return None;
        }
        let ids = textures
            .iter()
            .zip(0..)
            .map(|(t, id)| (t.resource_path.clone(), id))
            .collect();
        Some(Gallery { textures, ids })
    }

    /// `textures.json`.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(&self.textures).unwrap_or_default()
    }

    /// Adds textures or replaces their pictures: the missing one first, opaque before
    /// transparent ones (tiles sort their faces by number, and blending needs that order).
    pub fn put(&mut self, textures: BTreeMap<String, Texture>) {
        let mut textures: Vec<Texture> = textures.into_values().collect();
        textures.sort_by_key(|t| (t.resource_path != MISSING, t.color[3] < 1.0));
        for texture in textures {
            if let Some(&id) = self.ids.get(&texture.resource_path) {
                self.textures[id as usize] = texture;
            } else {
                self.ids
                    .insert(texture.resource_path.clone(), self.textures.len() as u32);
                self.textures.push(texture);
            }
        }
    }

    /// The number and picture of a texture.
    pub fn get(&self, key: &str) -> Option<(u32, &Texture)> {
        let &id = self.ids.get(key)?;
        Some((id, self.textures.get(id as usize)?))
    }

    /// How many textures it has.
    pub fn len(&self) -> usize {
        self.textures.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::logic::resources::pack::Pack;

    /// A picture of the same pixel everywhere.
    pub(crate) fn plain(width: u32, height: u32, pixel: [u8; 4]) -> Image {
        Image {
            width,
            height,
            rgba: pixel.repeat((width * height) as usize),
        }
    }

    fn leak(files: Vec<(&'static str, Vec<u8>)>) -> &'static [(&'static str, &'static [u8])] {
        let files: Vec<(&str, &[u8])> = files
            .into_iter()
            .map(|(name, bytes)| (name, &*bytes.leak()))
            .collect();
        files.leak()
    }

    #[test]
    fn images_survive_encoding() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 255],
        };
        assert_eq!(Image::decode(&image.encode().unwrap()), Some(image));
        assert_eq!(Image::decode(b"no picture"), None);
    }

    #[test]
    fn averages_weigh_by_opacity() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 0],
        };
        let c = image.average();
        assert_eq!((c.r, c.g, c.a), (1.0, 0.0, 0.5));
        assert!(!image.half_transparent());
        assert_eq!(plain(3, 7, [9, 9, 9, 255]).average().a, 1.0);
        assert!(plain(1, 1, [0, 0, 0, 128]).half_transparent());
    }

    #[test]
    fn numbers_stay_when_textures_come_and_go() {
        let texture = |key: &str, alpha: u8| {
            let image = plain(1, 1, [0, 0, 0, alpha]);
            (
                key.to_owned(),
                Texture::new(key, &image, &image.encode().unwrap(), None),
            )
        };
        let mut gallery = Gallery::default();
        gallery.put(
            [
                texture("a:glass", 100),
                texture("b:stone", 255),
                texture(MISSING, 255),
            ]
            .into(),
        );
        let id = |g: &Gallery, key: &str| g.get(key).unwrap().0;
        assert_eq!(
            (
                id(&gallery, MISSING),
                id(&gallery, "b:stone"),
                id(&gallery, "a:glass")
            ),
            (0, 1, 2)
        );

        let mut again = Gallery::parse(&gallery.to_json()).unwrap();
        again.put([texture("a:new", 255), texture("b:stone", 9)].into());
        assert_eq!(
            (
                id(&again, "b:stone"),
                id(&again, "a:glass"),
                id(&again, "a:new")
            ),
            (1, 2, 3)
        );
        assert!(again.get("b:stone").unwrap().1.half_transparent);
        assert!(Gallery::parse(b"[]").is_none());
        assert!(Gallery::parse(b"{").is_none());
    }

    #[test]
    fn atlas_sources_make_textures() {
        let palette = Image {
            width: 2,
            height: 1,
            rgba: vec![10, 10, 10, 255, 20, 20, 20, 255],
        };
        let gold = Image {
            width: 2,
            height: 1,
            rgba: vec![250, 200, 0, 255, 200, 150, 0, 128],
        };
        let base = Image {
            width: 2,
            height: 1,
            rgba: vec![20, 20, 20, 255, 10, 10, 10, 0],
        };
        let atlas = br#"{"sources":[
            {"type":"directory","source":"entity/bell","prefix":"bell/"},
            {"type":"minecraft:single","resource":"entity/one","sprite":"renamed"},
            {"type":"unstitch","resource":"entity/one","divisor_x":2,"divisor_y":1,
             "regions":[{"sprite":"left","x":0,"y":0,"width":1,"height":1},
                        {"sprite":"outside","x":5,"y":0,"width":1,"height":1}]},
            {"type":"paletted_permutations","textures":["trim/base"],"palette_key":"trim/key",
             "permutations":{"gold":"trim/gold"}}]}"#;
        let png = |image: &Image| image.encode().unwrap();
        let files = leak(vec![
            ("assets/minecraft/atlases/blocks.json", atlas.to_vec()),
            (
                "assets/minecraft/textures/entity/bell/body.png",
                png(&plain(1, 1, [1, 1, 1, 255])),
            ),
            ("assets/minecraft/textures/entity/one.png", png(&palette)),
            (
                "assets/minecraft/textures/entity/one.png.mcmeta",
                br#"{"animation":{"frametime":2,"frames":[0,{"index":1,"time":5}]}}"#.to_vec(),
            ),
            ("assets/minecraft/textures/trim/base.png", png(&base)),
            ("assets/minecraft/textures/trim/gold.png", png(&gold)),
            ("assets/minecraft/textures/trim/key.png", png(&palette)),
        ]);
        let packs = Packs::new(vec![Pack::embedded("test", files)], 104);
        let loader = TextureLoader::new(&packs);
        let load = |key: &str| loader.load(key);
        assert!(load("minecraft:bell/body").is_some());
        assert_eq!(load("minecraft:renamed").unwrap().average().a, 1.0);
        let animation = load("minecraft:entity/one").unwrap().animation.unwrap();
        assert_eq!(animation.frames.unwrap()[1].time, 5);
        let left = load("minecraft:left").unwrap();
        assert_eq!(left.color[0], 10.0 / 255.0);
        assert!(load("minecraft:outside").is_none());
        let trim = load("minecraft:trim/base_gold").unwrap();
        let png = BASE64
            .decode(trim.texture.strip_prefix(DATA_URL).unwrap())
            .unwrap();
        assert_eq!(
            Image::decode(&png).unwrap().rgba,
            [200, 150, 0, 128, 250, 200, 0, 0]
        );
        assert!(load("minecraft:nothing").is_none());
    }

    #[test]
    fn a_picture_that_claims_a_huge_size_is_not_read() {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 8192, 8192);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let data = vec![0; 1024 * 8192];
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
        assert!(Image::decode(&png).is_none());
    }
}
