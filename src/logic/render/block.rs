//! Drawing a block from its baked model (BlueMap's `BlockStateModelRenderer` and
//! `ResourceModelRenderer`).

use super::Area;
use super::mesh::{Mesh, Quad};
use crate::logic::chunk::{Block, Chunk};
use crate::logic::color::Color;
use crate::logic::math::Vec3;
use crate::logic::resources::model::BakedFace;
use crate::logic::resources::{BlockInfo, Choice, Shape};

/// A random number from 0 to 1 that belongs to a position.
fn position_hash(hash: i64) -> f32 {
    let mixed = hash.wrapping_mul(hash.wrapping_add(456_149)) & 0x00FF_FFFF;
    mixed as f32 / 16_777_216.0
}

fn variant_hash(x: i32, y: i32, z: i32) -> f32 {
    let part = |v: i32, factor: i64| i64::from(v).wrapping_mul(factor);
    position_hash(part(x, 73_438_747) ^ part(y, 9_357_269) ^ part(z, 4_335_792))
}

/// How far a plant stands off the middle of its block along one axis.
fn plant_offset(x: i32, z: i32, seed: i64) -> f32 {
    let part = |v: i32, factor: i64| i64::from(v).wrapping_mul(factor);
    let hash = part(x, 73_428_767) ^ part(z, 4_382_893) ^ (seed * 457);
    (position_hash(hash) - 0.5) * 0.75
}

impl Choice {
    /// The shape a position shows.
    fn at(&self, [x, y, z]: [i32; 3]) -> Option<&Shape> {
        let mut left = f64::from(variant_hash(x, y, z)) * self.total;
        let chosen = self.shapes.iter().find(|(weight, _)| {
            left -= weight;
            left <= 0.0
        });
        chosen.or(self.shapes.last()).map(|(_, shape)| &**shape)
    }
}

/// The colour of a sum of parts that together cover `opacity`.
fn mixed(sum: Color, opacity: f32) -> Color {
    if sum.a <= 0.0 {
        return Color::NONE;
    }
    let c = sum.flatten();
    Color::new(c.r, c.g, c.b, opacity, false).premultiplied()
}

impl Area<'_> {
    /// Draws a block, with the water in it. Returns its colour from above (premultiplied).
    pub(super) fn render_block(
        &self,
        chunk: &Chunk,
        block: Block<'_>,
        pos: [i32; 3],
        offset: Vec3,
        mesh: &mut Mesh,
    ) -> Color {
        if block.info.is_air {
            return Color::NONE;
        }
        let cave = self.is_cave(chunk, pos[0], pos[1], pos[2]);
        let color = self.render_state(block.info, block, pos, offset, cave, mesh);
        if !block.info.in_water {
            return color;
        }
        self.render_state(&self.resources.water, block, pos, offset, cave, mesh)
            .overlay(color)
    }

    fn render_state(
        &self,
        info: &BlockInfo,
        block: Block<'_>,
        pos: [i32; 3],
        offset: Vec3,
        cave: bool,
        mesh: &mut Mesh,
    ) -> Color {
        let (mut sum, mut opacity) = (Color::NONE, 0f32);
        for choice in &info.choices {
            let color = match choice.at(pos) {
                Some(Shape::Faces(faces)) => {
                    self.render_faces(faces, info, block, pos, offset, cave, mesh)
                }
                Some(Shape::Liquid(liquid)) => {
                    self.render_liquid(liquid, info, block, pos, offset, cave, mesh)
                }
                None => Color::NONE,
            };
            opacity = opacity.max(color.a);
            sum = sum.plus(color);
        }
        mixed(sum, opacity)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of one block, passed on"
    )]
    fn render_faces(
        &self,
        faces: &[BakedFace],
        info: &BlockInfo,
        block: Block<'_>,
        [x, y, z]: [i32; 3],
        mut offset: Vec3,
        cave: bool,
        mesh: &mut Mesh,
    ) -> Color {
        if info.props.random_offset {
            offset[0] += plant_offset(x, z, 123_984);
            offset[2] += plant_offset(x, z, 345_542);
        }
        let near = |[dx, dy, dz]: [i32; 3]| self.block(x + dx, y + dy, z + dz);
        let mut tint = None;
        let (mut sum, mut opacity) = (Color::NONE, 0f32);
        for face in faces {
            let neighbor = near(face.neighbor);
            let sun_light = block.sky.max(neighbor.sky);
            let block_light = block.light.max(neighbor.light);
            let seen = if self.settings.cave_detection_uses_block_light {
                sun_light.max(block_light)
            } else {
                sun_light
            };
            if (cave && seen == 0) || (self.settings.top_only && face.up < 0.01) {
                continue;
            }
            if let Some(cull) = face.cull {
                let hiding = if cull == face.neighbor {
                    neighbor
                } else {
                    near(cull)
                };
                let props = hiding.info.props;
                if props.culling
                    || (props.culling_identical && hiding.info.state == block.info.state)
                {
                    continue;
                }
            }
            let color = if face.tinted {
                Some(*tint.get_or_insert_with(|| self.tint(info, x, y, z)))
            } else {
                None
            };
            let ao = face.occluders.map_or([1.0; 4], |corners| {
                corners.map(|corner| {
                    let dark = corner
                        .iter()
                        .flatten()
                        .filter(|&&d| near(d).info.props.occluding);
                    1.0 - dark.count().min(3) as f32 * 0.25
                })
            });
            mesh.push(Quad {
                positions: face
                    .positions
                    .map(|p| std::array::from_fn(|i| p[i] + offset[i])),
                uv: face.uv,
                ao,
                color: color.map_or([1.0; 3], |c| [c.r, c.g, c.b]),
                block_light: block_light.max(face.light_emission),
                sun_light,
                texture: face.texture,
            });
            if let (true, Some(texture)) = (face.up > 0.01, face.color) {
                let ambient = self.settings.ambient_light;
                let light = f32::from(sun_light.max(block_light)) / 15.0;
                let light = (1.0 - ambient) * light + ambient;
                let seen = color
                    .map_or(texture, |tint| texture.multiply(tint))
                    .shade(light);
                opacity = opacity.max(seen.a);
                sum = sum.plus(seen);
            }
        }
        mixed(sum, opacity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn variants_are_chosen_by_weight_and_always_the_same() {
        let shape = |n: usize| Arc::new(Shape::Faces(Vec::with_capacity(n)));
        let choice = Choice {
            shapes: vec![(3.0, shape(0)), (1.0, shape(0))],
            total: 4.0,
        };
        let second = &*choice.shapes[1].1;
        let mut count = 0;
        for x in 0..100 {
            for z in 0..100 {
                let shape = choice.at([x, 64, z]).unwrap();
                assert!(std::ptr::eq(shape, choice.at([x, 64, z]).unwrap()));
                count += usize::from(std::ptr::eq(shape, second));
            }
        }
        assert!((2000..3000).contains(&count), "{count} of 10000");
        assert!(
            Choice {
                shapes: Vec::new(),
                total: 0.0
            }
            .at([0, 0, 0])
            .is_none()
        );
    }

    #[test]
    fn plants_stay_inside_their_surroundings() {
        for x in -200..200 {
            let offset = plant_offset(x, x * 7, 123_984);
            assert!(offset.abs() <= 0.375);
        }
        assert!(plant_offset(i32::MIN, i32::MAX, 345_542).abs() <= 0.375);
    }
}
