//! Drawing water and lava (BlueMap's `LiquidModelRenderer`).

use super::Area;
use super::mesh::{Mesh, Quad};
use crate::logic::chunk::Block;
use crate::logic::color::Color;
use crate::logic::math::Vec3;
use crate::logic::resources::BlockInfo;
use crate::logic::resources::model::{DIRECTIONS, Direction, Liquid};

/// How far faces lie inside the block, so they do not flicker with a block's face there.
const INSET: f32 = 0.016 / 16.0;

/// The height of a liquid's surface in 16ths of a block.
fn base_height(info: &BlockInfo) -> f32 {
    let level = info.liquid_level;
    if level >= 8 {
        16.0
    } else {
        14.0 - f32::from(level) * 1.9
    }
}

fn same_liquid(liquid: &BlockInfo, other: &BlockInfo) -> bool {
    if liquid.is_water {
        other.has_water()
    } else {
        liquid.state.id == other.state.id
    }
}

impl Area<'_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of one block, passed on"
    )]
    pub(super) fn render_liquid(
        &self,
        textures: &Liquid,
        info: &BlockInfo,
        block: Block<'_>,
        [x, y, z]: [i32; 3],
        offset: Vec3,
        cave: bool,
        mesh: &mut Mesh,
    ) -> Color {
        let seen = if self.settings.cave_detection_uses_block_light {
            block.sky.max(block.light)
        } else {
            block.sky
        };
        if cave && seen == 0 {
            return Color::NONE;
        }
        let near = |dx: i32, dy: i32, dz: i32| self.block(x + dx, y + dy, z + dz);

        // The heights of the corners at (0,0), (0,1), (1,0), (1,1).
        let level = info.liquid_level;
        let full = level >= 8 || (level == 0 && same_liquid(info, near(0, 1, 0).info));
        let heights: [[f32; 2]; 2] = std::array::from_fn(|cx| {
            std::array::from_fn(|cz| {
                if full {
                    16.0
                } else {
                    corner_height(info, &near, cx as i32 - 1, cz as i32 - 1)
                }
            })
        });

        let tint = self.tint(info, x, y, z);
        let mut surface = false;
        for direction in DIRECTIONS {
            let [dx, dy, dz] = direction.vector();
            let up = direction == Direction::Up;
            if self.settings.top_only && !up {
                continue;
            }
            let neighbor = near(dx, dy, dz);
            if same_liquid(info, neighbor.info) || (!up && neighbor.info.props.culling) {
                continue;
            }
            let mut uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            let turn = if up {
                flow_angle(info, &near)
            } else {
                (direction != Direction::Down).then_some(0.0)
            };
            if let Some(degrees) = turn {
                // Flowing textures are twice as large and turned downhill.
                let (sin, cos) = (-degrees).to_radians().sin_cos();
                uv = uv.map(|[u, v]: [f32; 2]| {
                    let (u, v) = ((u - 0.5) * 0.5, (v - 0.5) * 0.5);
                    [u * cos - v * sin + 0.5, u * sin + v * cos + 0.5]
                });
            }
            let light = if up { block } else { neighbor };
            let inset = [dx, dy, dz].map(|d| d as f32 * -INSET);
            mesh.push(Quad {
                positions: direction.corners().map(|[cx, cy, cz]| {
                    let height = if cy == 0 { 0.0 } else { heights[cx][cz] / 16.0 };
                    let point = [cx as f32, height, cz as f32];
                    std::array::from_fn(|i| point[i] + inset[i] + offset[i])
                }),
                uv,
                ao: [1.0; 4],
                color: [tint.r, tint.g, tint.b],
                block_light: light.light,
                sun_light: light.sky,
                texture: if turn.is_some() {
                    textures.flow
                } else {
                    textures.still
                },
            });
            surface |= up;
        }
        match textures.color {
            Some(color) if surface => {
                let ambient = self.settings.ambient_light;
                let light = f32::from(block.sky.max(block.light)) / 15.0;
                color
                    .multiply(tint)
                    .shade((ambient + light) / (ambient + 1.0))
            }
            _ => Color::NONE,
        }
    }
}

/// The height of a corner: the average of the four blocks around it, starting at `x`, `z`.
fn corner_height<'a>(
    info: &BlockInfo,
    near: &impl Fn(i32, i32, i32) -> Block<'a>,
    x: i32,
    z: i32,
) -> f32 {
    let around = [(x, z), (x, z + 1), (x + 1, z), (x + 1, z + 1)];
    if around
        .iter()
        .any(|&(x, z)| same_liquid(info, near(x, 1, z).info))
    {
        return 16.0;
    }
    let (mut sum, mut count) = (0.0, 0.0);
    for (x, z) in around {
        let neighbor = near(x, 0, z).info;
        if same_liquid(info, neighbor) {
            if neighbor.liquid_level == 0 {
                return 14.0;
            }
            sum += base_height(neighbor);
            count += 1.0;
        } else if neighbor.is_air {
            count += 1.0;
        }
    }
    if sum == 0.0 { 3.0 } else { sum / count }
}

/// The direction a surface flows to, in degrees; `None` when it stands.
fn flow_angle<'a>(info: &BlockInfo, near: &impl Fn(i32, i32, i32) -> Block<'a>) -> Option<f32> {
    let own = base_height(info) / 16.0;
    if own > 0.8 {
        return None;
    }
    let lower = |dx: i32, dz: i32| {
        let neighbor = near(dx, 0, dz).info;
        if neighbor.is_air || !same_liquid(info, neighbor) {
            return 0.0;
        }
        base_height(neighbor) / 16.0 - own
    };
    let x = lower(-1, 0) - lower(1, 0);
    let z = lower(0, 1) - lower(0, -1);
    if x == 0.0 && z == 0.0 {
        return None;
    }
    let angle = (-z / x.hypot(z))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
        .trunc();
    Some(if x < 0.0 { angle } else { -angle })
}
