//! The faces of a tile and their file format, PRBM as the web app reads it.

use crate::logic::math::{Vec3, cross, normalize};

/// The most rectangles in a tile; what is more is left out.
const MAX_QUADS: usize = 500_000;

/// A rectangle (two triangles).
#[derive(Clone, Copy, Debug)]
pub struct Quad {
    /// The corners, relative to the tile.
    pub positions: [Vec3; 4],
    /// Texture coordinates.
    pub uv: [[f32; 2]; 4],
    /// Ambient occlusion of the corners, 1 for none.
    pub ao: [f32; 4],
    /// The tint.
    pub color: [f32; 3],
    /// Block light, 0 to 15.
    pub block_light: u8,
    /// Sky light, 0 to 15.
    pub sun_light: u8,
    /// The number of the texture.
    pub texture: u32,
}

/// The faces of a tile.
#[derive(Debug, Default)]
pub struct Mesh {
    /// The rectangles.
    pub quads: Vec<Quad>,
    /// Whether some were left out.
    pub full: bool,
}

/// The corners of the two triangles.
const TRIANGLES: [[usize; 3]; 2] = [[0, 1, 2], [0, 2, 3]];

/// Attribute types: cardinality (vector size − 1) in bits 4 and 5, normalized in bit 6.
const F32_X3: u8 = 2 << 4 | 1;
const F32_X2: u8 = 1 << 4 | 1;
const I8_X3_NORMALIZED: u8 = 1 << 6 | 2 << 4 | 3;
const U8_X3_NORMALIZED: u8 = 1 << 6 | 2 << 4 | 7;
const U8_NORMALIZED: u8 = 1 << 6 | 7;
const I8: u8 = 3;

impl Mesh {
    /// Adds a rectangle.
    pub fn push(&mut self, quad: Quad) {
        if self.quads.len() < MAX_QUADS {
            self.quads.push(quad);
        } else {
            self.full = true;
        }
    }

    /// Sorts by texture and writes the file.
    pub fn to_prbm(&mut self) -> Vec<u8> {
        self.quads.sort_by_key(|quad| quad.texture);
        let quads = &self.quads;
        let mut out = Vec::with_capacity(quads.len() * 6 * 32 + 256);
        // Version; not indexed, little endian, 7 attributes; the counts of vertices and indices.
        out.extend([1, 0b0000_0111]);
        out.extend(&(quads.len() as u32 * 6).to_le_bytes()[..3]);
        out.extend([0; 3]);

        attribute(&mut out, "position", F32_X3);
        for quad in quads {
            for corner in TRIANGLES.as_flattened() {
                out.extend(quad.positions[*corner].iter().flat_map(|v| v.to_le_bytes()));
            }
        }
        attribute(&mut out, "normal", I8_X3_NORMALIZED);
        for quad in quads {
            for triangle in TRIANGLES {
                let [a, b, c] = triangle.map(|corner| quad.positions[corner]);
                let side = |to: Vec3| -> Vec3 { std::array::from_fn(|i| to[i] - a[i]) };
                let normal = normalize(cross(side(b), side(c)));
                let bytes = normal.map(|v| (f64::from(v * 128.0) - 0.5) as i32 as u8);
                out.extend([bytes; 3].as_flattened());
            }
        }
        attribute(&mut out, "color", U8_X3_NORMALIZED);
        for quad in quads {
            out.extend([quad.color.map(unit_byte); 6].as_flattened());
        }
        attribute(&mut out, "uv", F32_X2);
        for quad in quads {
            for corner in TRIANGLES.as_flattened() {
                out.extend(quad.uv[*corner].iter().flat_map(|v| v.to_le_bytes()));
            }
        }
        attribute(&mut out, "ao", U8_NORMALIZED);
        for quad in quads {
            out.extend(
                TRIANGLES
                    .as_flattened()
                    .iter()
                    .map(|&corner| unit_byte(quad.ao[corner])),
            );
        }
        attribute(&mut out, "blocklight", I8);
        for quad in quads {
            out.extend([quad.block_light; 6]);
        }
        attribute(&mut out, "sunlight", I8);
        for quad in quads {
            out.extend([quad.sun_light; 6]);
        }

        pad(&mut out);
        let mut start = 0;
        for group in quads.chunk_by(|a, b| a.texture == b.texture) {
            let count = group.len() as u32 * 6;
            for value in [group[0].texture, start, count] {
                out.extend(value.to_le_bytes());
            }
            start += count;
        }
        out.extend((-1i32).to_le_bytes());
        out
    }
}

fn unit_byte(value: f32) -> u8 {
    (value * 255.0) as i32 as u8
}

/// The head of an attribute: its name, its type, then zeros up to a multiple of 4 bytes.
fn attribute(out: &mut Vec<u8>, name: &str, kind: u8) {
    out.extend(name.as_bytes());
    out.extend([0, kind]);
    pad(out);
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A decoded file, read the way the web app's `PRBMLoader.js` does.
    pub(crate) struct Decoded {
        pub vertices: usize,
        pub attributes: Vec<(String, u8, Vec<u8>)>,
        pub groups: Vec<[u32; 3]>,
    }

    pub(crate) fn decode(file: &[u8]) -> Decoded {
        assert_eq!(file[0], 1);
        let count = (file[1] & 0x1F) as usize;
        assert_eq!(file[1] >> 5, 0, "not indexed, little endian");
        let vertices = u32::from_le_bytes([file[2], file[3], file[4], 0]) as usize;
        let mut at = 8;
        let mut attributes = Vec::new();
        for _ in 0..count {
            let end = at + file[at..].iter().position(|&b| b == 0).unwrap();
            let name = String::from_utf8(file[at..end].to_vec()).unwrap();
            let kind = file[end + 1];
            at = (end + 2).next_multiple_of(4);
            let size =
                if kind & 15 == 1 { 4 } else { 1 } * (usize::from(kind >> 4 & 3) + 1) * vertices;
            attributes.push((name, kind, file[at..at + size].to_vec()));
            at += size;
        }
        at = at.next_multiple_of(4);
        let mut groups = Vec::new();
        let int = |at: usize| i32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        while int(at) != -1 {
            groups.push([0, 4, 8].map(|o| int(at + o) as u32));
            at += 12;
        }
        assert_eq!(at + 4, file.len());
        Decoded {
            vertices,
            attributes,
            groups,
        }
    }

    fn quad(texture: u32) -> Quad {
        Quad {
            positions: [
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            uv: [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            ao: [1.0, 0.75, 0.5, 0.25],
            color: [1.0, 0.5, 0.0],
            block_light: 3,
            sun_light: 15,
            texture,
        }
    }

    #[test]
    fn an_empty_tile_is_a_valid_file() {
        let file = decode(&Mesh::default().to_prbm());
        assert_eq!(
            (file.vertices, file.attributes.len(), file.groups.len()),
            (0, 7, 0)
        );
    }

    #[test]
    fn faces_are_grouped_by_texture() {
        let mut mesh = Mesh::default();
        for texture in [5, 2, 5] {
            mesh.push(quad(texture));
        }
        let file = decode(&mesh.to_prbm());
        assert_eq!(file.vertices, 18);
        assert_eq!(file.groups, [[2, 0, 6], [5, 6, 12]]);
    }

    #[test]
    fn attributes_hold_what_the_shaders_expect() {
        let mut mesh = Mesh::default();
        mesh.push(quad(0));
        let file = decode(&mesh.to_prbm());
        let names: Vec<&str> = file
            .attributes
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "position",
                "normal",
                "color",
                "uv",
                "ao",
                "blocklight",
                "sunlight"
            ]
        );
        let data = |i: usize| &file.attributes[i].2;
        assert_eq!(
            data(0)[..12],
            [0f32, 1.0, 1.0].map(f32::to_le_bytes).concat()
        );
        assert_eq!(data(1)[..6], [0, 127, 0, 0, 127, 0], "a top faces up");
        assert_eq!(data(2)[..3], [255, 127, 0]);
        assert_eq!(data(4)[..], [255, 191, 127, 255, 127, 63]);
        assert_eq!((data(5)[0], data(6)[5]), (3, 15));
    }
}
