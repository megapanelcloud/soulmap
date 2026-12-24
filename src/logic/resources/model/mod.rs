//! Block models: parsed from their JSON with parents and texture variables resolved, then baked
//! per variant into faces that only need the light and neighbours of a block (BlueMap's
//! `ResourceModelRenderer`, with everything that does not depend on the block done once).

mod bake;
mod direction;

pub use bake::{BakedFace, Liquid};
pub use direction::{DIRECTIONS, Direction};

use std::collections::HashMap;

use serde_json::Value;

use super::pack::key;
use super::texture::{Gallery, MISSING};
use crate::logic::color::Color;
use crate::logic::math::{Mat4, Vec3, cross, dot, normalize};

/// How deep models may inherit: a loop ends here.
const MAX_PARENTS: usize = 32;

/// A face of an element.
#[derive(Clone, Debug)]
struct Face {
    direction: Direction,
    uv: [f32; 4],
    texture: String,
    cullface: Option<Direction>,
    rotation: i64,
    tinted: bool,
}

/// A box of a model.
#[derive(Clone, Debug)]
struct Element {
    from: Vec3,
    to: Vec3,
    rotation: Mat4,
    light_emission: u8,
    faces: Vec<Face>,
}

/// A model with its parents merged in.
#[derive(Clone, Debug, Default)]
pub struct Model {
    textures: HashMap<String, String>,
    elements: Option<Vec<Element>>,
    ambient_occlusion: Option<bool>,
}

fn vec3(value: &Value) -> Option<Vec3> {
    let mut out = [0.0; 3];
    for (out, v) in out.iter_mut().zip(value.as_array()?) {
        *out = v.as_f64()? as f32;
    }
    Some(out)
}

/// A texture reference as models write it: `#name`, a key, or an object with `sprite`. A word
/// without a slash is a variable, too (old packs).
fn texture_ref(value: &Value) -> Option<String> {
    let text = value.as_str().or_else(|| value["sprite"].as_str())?;
    if text.starts_with('#') {
        Some(text.to_owned())
    } else if text.contains([':', '/']) {
        Some(key(text))
    } else {
        (!text.is_empty()).then(|| format!("#{text}"))
    }
}

/// An element's `rotation`: an axis and an angle, or angles by axis, around an origin.
fn element_rotation(value: &Value) -> Mat4 {
    let number = |name: &str| value[name].as_f64().unwrap_or(0.0) as f32;
    let angle = number("angle");
    let [x, y, z] = match value["axis"].as_str() {
        Some("x" | "X") if angle != 0.0 => [angle, 0.0, 0.0],
        Some("z" | "Z") if angle != 0.0 => [0.0, 0.0, angle],
        _ if angle != 0.0 => [0.0, angle, 0.0],
        _ => [number("x"), number("y"), number("z")],
    };
    if [x, y, z] == [0.0; 3] {
        return Mat4::IDENTITY;
    }
    let origin = vec3(&value["origin"]).unwrap_or([8.0; 3]);
    let mut matrix = Mat4::IDENTITY.translate(origin.map(|v| -v));
    if value["rescale"].as_bool() == Some(true) {
        // Stretched so that the rotated box still reaches the block's sides.
        let rotation = Mat4::IDENTITY.rotate_yxz(x, y, z);
        let stretch = |axis: Vec3| {
            let longest = rotation
                .direction(axis)
                .into_iter()
                .fold(0f32, |a, b| a.max(b.abs()));
            if longest > 0.0 { 1.0 / longest } else { 1.0 }
        };
        matrix = matrix.scale([
            stretch([1.0, 0.0, 0.0]),
            stretch([0.0, 1.0, 0.0]),
            stretch([0.0, 0.0, 1.0]),
        ]);
    }
    matrix.rotate_yxz(x, y, z).translate(origin)
}

impl Element {
    fn parse(value: &Value) -> Element {
        let from = vec3(&value["from"]).unwrap_or([0.0; 3]);
        let to = vec3(&value["to"]).unwrap_or([16.0; 3]);
        let faces = value["faces"].as_object().into_iter().flatten();
        let faces = faces
            .filter_map(|(name, face)| {
                let direction = Direction::parse(name)?;
                let uv = face["uv"].as_array().and_then(|uv| {
                    let uv: Vec<f32> = uv.iter().filter_map(|v| Some(v.as_f64()? as f32)).collect();
                    uv.try_into().ok()
                });
                Some(Face {
                    direction,
                    uv: uv.unwrap_or_else(|| default_uv(direction, from, to)),
                    texture: texture_ref(&face["texture"]).unwrap_or_else(|| MISSING.to_owned()),
                    cullface: face["cullface"].as_str().and_then(Direction::parse),
                    rotation: face["rotation"].as_i64().unwrap_or(0),
                    tinted: face["tintindex"].as_i64().unwrap_or(-1) >= 0,
                })
            })
            .collect();
        Element {
            from,
            to,
            rotation: element_rotation(&value["rotation"]),
            light_emission: value["light_emission"].as_u64().unwrap_or(0).min(15) as u8,
            faces,
        }
    }

    fn is_full_cube(&self) -> bool {
        self.from == [0.0; 3]
            && self.to == [16.0; 3]
            && DIRECTIONS
                .iter()
                .all(|d| self.faces.iter().any(|f| f.direction == *d))
    }
}

/// The part of the texture a face shows when it names none: what the box covers.
fn default_uv(direction: Direction, from: Vec3, to: Vec3) -> [f32; 4] {
    let ([x0, y0, z0], [x1, y1, z1]) = (from, to);
    match direction {
        Direction::Up => [x0, z0, x1, z1],
        Direction::Down => [x0, 16.0 - z1, x1, 16.0 - z0],
        Direction::North => [16.0 - x1, 16.0 - y1, 16.0 - x0, 16.0 - y0],
        Direction::South => [x0, 16.0 - y1, x1, 16.0 - y0],
        Direction::East => [16.0 - z1, 16.0 - y1, 16.0 - z0, 16.0 - y0],
        Direction::West => [z0, 16.0 - y1, z1, 16.0 - y0],
    }
}

impl Model {
    /// Loads a model and its parents; `read` gives the JSON of a key.
    pub fn load(name: &str, read: &dyn Fn(&str) -> Option<Value>) -> Option<Model> {
        let mut model = Model::default();
        let mut next = Some(key(name));
        for depth in 0..MAX_PARENTS {
            let Some(json) = next.take().and_then(|name| read(&name)) else {
                // A missing model is no model; a missing parent leaves what there is.
                return (depth > 0).then_some(model);
            };
            for (name, value) in json["textures"].as_object().into_iter().flatten() {
                if let Some(texture) = texture_ref(value) {
                    model.textures.entry(name.clone()).or_insert(texture);
                }
            }
            if model.elements.is_none() {
                model.elements = json["elements"]
                    .as_array()
                    .map(|list| list.iter().map(Element::parse).collect());
            }
            if model.ambient_occlusion.is_none() {
                model.ambient_occlusion = json["ambientocclusion"].as_bool();
            }
            next = json["parent"].as_str().map(key);
        }
        Some(model)
    }

    /// The texture key a reference leads to; `None` for a variable nobody sets.
    fn resolve<'a>(&'a self, mut texture: &'a str) -> Option<&'a str> {
        for _ in 0..MAX_PARENTS {
            let Some(variable) = texture.strip_prefix('#') else {
                return Some(texture);
            };
            texture = self.textures.get(variable)?;
        }
        None
    }

    /// The keys of the textures its faces show (and of a liquid's `still` and `flow`).
    pub fn used_textures(&self) -> impl Iterator<Item = &str> {
        let faces = self.elements.iter().flatten().flat_map(|e| &e.faces);
        faces
            .map(|face| face.texture.as_str())
            .chain(["#still", "#flow"])
            .filter_map(|texture| self.resolve(texture))
    }

    /// Whether it fills the block, and whether it also hides everything behind it.
    pub fn occluding_culling(&self, gallery: &Gallery) -> (bool, bool) {
        let Some(cube) = self.elements.iter().flatten().find(|e| e.is_full_cube()) else {
            return (false, false);
        };
        let opaque = cube.faces.iter().all(|face| {
            let texture = self.resolve(&face.texture).and_then(|t| gallery.get(t));
            texture.is_some_and(|(_, t)| t.color[3] >= 1.0)
        });
        (true, opaque)
    }

    /// The textures of a liquid.
    pub fn liquid(&self, gallery: &Gallery) -> Liquid {
        let (still, color) = self.texture("#still", gallery);
        let (flow, _) = self.texture("#flow", gallery);
        Liquid { still, flow, color }
    }

    /// Bakes its faces for one rotation of a block state's variant.
    pub fn bake(&self, rotation: Option<Mat4>, uv_lock: bool, gallery: &Gallery) -> Vec<BakedFace> {
        let occlusion = self.ambient_occlusion.unwrap_or(true);
        let mut faces = Vec::new();
        for element in self.elements.iter().flatten() {
            // The order of the directions, not of the file: tiles stay the same bytes.
            for direction in DIRECTIONS {
                let Some(face) = element.faces.iter().find(|f| f.direction == direction) else {
                    continue;
                };
                faces.push(self.bake_face(element, face, rotation, uv_lock, occlusion, gallery));
            }
        }
        faces
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::resources::texture::{Texture, tests::plain};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn gallery() -> Gallery {
        let mut textures = BTreeMap::new();
        for (key, alpha) in [
            ("minecraft:block/stone", 255),
            ("minecraft:block/glass", 100),
        ] {
            let png = plain(1, 1, [255, 0, 0, alpha]).encode().unwrap();
            let texture = json!({"resourcePath": key, "color": [1.0, 0.0, 0.0, f64::from(alpha) / 255.0],
                "halfTransparent": alpha < 255, "texture": format!("{}", png.len())});
            textures.insert(
                key.to_owned(),
                serde_json::from_value::<Texture>(texture).unwrap(),
            );
        }
        let mut gallery = Gallery::default();
        gallery.put(textures);
        gallery
    }

    fn files(name: &str) -> Option<Value> {
        let faces: serde_json::Map<String, Value> =
            ["down", "up", "north", "south", "west", "east"]
                .iter()
                .map(|d| ((*d).to_owned(), json!({"texture": "#all", "cullface": d})))
                .collect();
        Some(match name {
            "minecraft:block/cube" => {
                json!({"elements": [{"from": [0, 0, 0], "to": [16, 16, 16], "faces": faces}]})
            }
            "minecraft:block/stone" => {
                json!({"parent": "block/cube", "textures": {"all": "block/stone"}})
            }
            "minecraft:block/glass" => json!({"parent": "block/cube", "ambientocclusion": false,
                "textures": {"all": {"sprite": "minecraft:block/glass", "force_translucent": true}}}),
            "minecraft:block/slab" => json!({"textures": {"side": "#all", "all": "block/stone"},
                "elements": [{"from": [0, 0, 0], "to": [16, 8, 16], "faces": {
                    "up": {"texture": "#side"}, "north": {"texture": "#side", "rotation": 90}}}]}),
            "minecraft:block/loop" => {
                json!({"parent": "block/loop", "textures": {"a": "#b", "b": "#a"},
                "elements": [{"faces": {"up": {"texture": "#a"}}}]})
            }
            "minecraft:block/orphan" => json!({"parent": "block/gone"}),
            _ => return None,
        })
    }

    fn load(name: &str) -> Model {
        Model::load(name, &files).unwrap()
    }

    #[test]
    fn parents_give_elements_and_children_textures() {
        let model = load("block/stone");
        assert_eq!(model.used_textures().next(), Some("minecraft:block/stone"));
        assert_eq!(model.occluding_culling(&gallery()), (true, true));
        // Glass fills the block but does not hide what is behind it.
        assert_eq!(
            load("block/glass").occluding_culling(&gallery()),
            (true, false)
        );
        assert_eq!(
            load("block/slab").occluding_culling(&gallery()),
            (false, false)
        );
    }

    #[test]
    fn broken_models_do_no_harm() {
        assert!(Model::load("block/gone", &files).is_none());
        assert!(
            load("block/orphan")
                .bake(None, false, &gallery())
                .is_empty()
        );
        let faces = load("block/loop").bake(None, false, &gallery());
        assert_eq!((faces[0].texture, faces[0].color), (0, None));
    }

    #[test]
    fn a_slab_has_its_top_at_half_height() {
        let faces = load("block/slab").bake(None, false, &gallery());
        assert_eq!(faces.len(), 2);
        let top = &faces[0];
        assert!(top.positions.iter().all(|p| p[1] == 0.5));
        assert_eq!((top.up, top.neighbor, top.cull), (1.0, [0, 1, 0], None));
        // Without `uv` the texture shows what the box covers: the lower half on the side.
        let north = &faces[1];
        let (low, high) = north
            .uv
            .iter()
            .fold((1f32, 0f32), |(l, h), uv| (l.min(uv[1]), h.max(uv[1])));
        assert_eq!((low, high), (0.5, 1.0));
        // Turned by a quarter: the first corner has what the second had.
        assert_eq!(north.uv[0], [1.0, 1.0]);
    }

    #[test]
    fn rotated_variants_look_at_rotated_neighbours() {
        let rotation = Mat4::IDENTITY
            .translate([-0.5; 3])
            .rotate_yxz(0.0, -90.0, 0.0)
            .translate([0.5; 3]);
        let faces = load("block/stone").bake(Some(rotation), false, &gallery());
        let north = &faces[2];
        assert_eq!((north.neighbor, north.cull), ([1, 0, 0], Some([1, 0, 0])));
        assert!(north.positions.iter().all(|p| (p[0] - 1.0).abs() < 1e-5));
        // Every corner of a full side is darkened by blocks on the side it now looks to.
        for corner in north.occluders.unwrap() {
            assert_eq!(corner.iter().flatten().count(), 3);
            assert!(corner.iter().flatten().all(|v| v[0] == 1));
        }
        assert!(
            load("block/glass").bake(None, false, &gallery())[0]
                .occluders
                .is_none()
        );
    }

    #[test]
    fn uv_lock_keeps_the_direction_of_a_top_texture() {
        let rotation = Mat4::IDENTITY
            .translate([-0.5; 3])
            .rotate_yxz(0.0, -90.0, 0.0)
            .translate([0.5; 3]);
        let plain = &load("block/stone").bake(None, false, &gallery())[1];
        let locked = &load("block/stone").bake(Some(rotation), true, &gallery())[1];
        // The same corner of the world has the same corner of the texture.
        for (position, uv) in locked.positions.iter().zip(locked.uv) {
            let same = plain
                .positions
                .iter()
                .zip(plain.uv)
                .find(|(p, _)| p.iter().zip(position).all(|(a, b)| (a - b).abs() < 1e-4));
            let (_, expected) = same.unwrap();
            assert!(
                uv.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4),
                "{uv:?} {expected:?}"
            );
        }
    }

    #[test]
    fn rescaled_rotations_reach_the_corners() {
        // The cross of grass: 45 degrees around the middle, stretched back to full width.
        let m = element_rotation(
            &json!({"origin": [8, 8, 8], "axis": "y", "angle": 45, "rescale": true}),
        );
        let p = m.point([0.0, 0.0, 8.0]);
        assert!(
            (p[0] - 0.0).abs() < 1e-4 && (p[2] - 16.0).abs() < 1e-4,
            "{p:?}"
        );
        assert_eq!(element_rotation(&Value::Null), Mat4::IDENTITY);
        let tilted = element_rotation(&json!({"x": 90, "origin": [0, 0, 0]}));
        assert!((tilted.point([0.0, 1.0, 0.0])[2] - 1.0).abs() < 1e-5);
    }
}
