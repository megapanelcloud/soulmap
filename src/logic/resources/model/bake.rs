//! Turns a model into the faces the renderer draws.

use super::*;

/// The textures of a liquid.
#[derive(Clone, Copy, Debug, Default)]
pub struct Liquid {
    /// Of standing liquid.
    pub still: u32,
    /// Of flowing liquid.
    pub flow: u32,
    /// The average colour of `still` (premultiplied).
    pub color: Option<Color>,
}

/// One rectangle of a block, ready to be placed in a tile.
#[derive(Clone, Debug)]
pub struct BakedFace {
    /// Its corners in the block (0 to 1).
    pub positions: [Vec3; 4],
    /// Texture coordinates of the corners.
    pub uv: [[f32; 2]; 4],
    /// The number of the texture.
    pub texture: u32,
    /// The texture's average colour (premultiplied).
    pub color: Option<Color>,
    /// Whether the block's tint colours it.
    pub tinted: bool,
    /// The light it shines with itself.
    pub light_emission: u8,
    /// How far it faces up, 1 for a top.
    pub up: f32,
    /// The block it looks at; its light counts.
    pub neighbor: [i32; 3],
    /// The block that hides the face when it is a full block.
    pub cull: Option<[i32; 3]>,
    /// The blocks that darken each corner; `None` without ambient occlusion.
    pub occluders: Option<[[Option<[i32; 3]>; 4]; 4]>,
}

impl Model {
    pub(super) fn texture(&self, texture: &str, gallery: &Gallery) -> (u32, Option<Color>) {
        match self.resolve(texture).and_then(|t| gallery.get(t)) {
            Some((id, texture)) => (id, Some(texture.average().premultiplied())),
            None => (0, None),
        }
    }

    pub(super) fn bake_face(
        &self,
        element: &Element,
        face: &Face,
        rotation: Option<Mat4>,
        uv_lock: bool,
        occlusion: bool,
        gallery: &Gallery,
    ) -> BakedFace {
        let turn = |v: Vec3| rotation.map_or(v, |m| m.direction(v));
        let turn_int = |v: [i32; 3]| turn(v.map(|v| v as f32)).map(|v| v.round() as i32);
        let scale = 1.0 / 16.0;
        let transform = element
            .rotation
            .scale([scale; 3])
            .then(rotation.unwrap_or(Mat4::IDENTITY));
        let corners = face.direction.corners().map(|corner| {
            let mut point = [0.0; 3];
            for (axis, &end) in corner.iter().enumerate() {
                point[axis] = if end == 0 {
                    element.from[axis]
                } else {
                    element.to[axis]
                };
            }
            point
        });

        let [u0, v0, u1, v1] = face.uv.map(|v| v / 16.0);
        let raw = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
        let steps = face.rotation.div_euclid(90).rem_euclid(4) as usize;
        let mut uv: [[f32; 2]; 4] = std::array::from_fn(|i| raw[(steps + i) % 4]);
        if let (true, Some(m)) = (uv_lock, rotation) {
            let (sin, cos) = uv_lock_rotation(&m, face.direction).sin_cos();
            for uv in &mut uv {
                let [u, v] = uv.map(|v| v - 0.5);
                *uv = [u * cos - v * sin + 0.5, v * cos + u * sin + 0.5];
            }
        }

        let (texture, color) = self.texture(&face.texture, gallery);
        BakedFace {
            positions: corners.map(|corner| transform.point(corner)),
            uv,
            texture,
            color,
            tinted: face.tinted,
            light_emission: element.light_emission,
            up: turn(element.rotation.direction(face.direction.float()))[1],
            neighbor: turn_int(face.direction.vector()),
            cull: face.cullface.map(|d| turn_int(d.vector())),
            occluders: occlusion.then(|| {
                corners
                    .map(|corner| corner_occluders(corner, face.direction).map(|v| v.map(turn_int)))
            }),
        }
    }
}

/// The blocks that darken a corner of a face: up to three beside it and one diagonal, all on
/// the side the face looks to.
pub(super) fn corner_occluders(corner: Vec3, direction: Direction) -> [Option<[i32; 3]>; 4] {
    let [x, y, z] = corner.map(|v| {
        if v == 16.0 {
            1
        } else if v == 0.0 {
            -1
        } else {
            0
        }
    });
    let d = direction.vector();
    [[x, y, 0], [x, 0, z], [0, y, z], [x, y, z]].map(|v: [i32; 3]| {
        let faces_it = v[0] * d[0] + v[1] * d[1] + v[2] * d[2] > 0;
        faces_it.then_some(v)
    })
}

/// How far a texture is turned back so that it keeps its direction in the world.
pub(super) fn uv_lock_rotation(rotation: &Mat4, direction: Direction) -> f32 {
    let normal = rotation.direction(direction.float());
    let up = rotation.direction(direction.local_up().float());
    let world_up: Vec3 = [0.0, 1.0, 0.0];
    let along = dot(world_up, normal);
    let projected: Vec3 = std::array::from_fn(|i| world_up[i] - normal[i] * along);
    let projected = if dot(projected, projected) < 0.01 {
        let side = if normal[1] > 0.0 {
            Direction::Up
        } else {
            Direction::Down
        };
        side.local_up().float()
    } else {
        normalize(projected)
    };
    dot(cross(up, projected), normal).atan2(dot(up, projected))
}
