//! The six sides of a block.

use super::*;

/// A side of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// −Y
    Down,
    /// +Y
    Up,
    /// −Z
    North,
    /// +Z
    South,
    /// −X
    West,
    /// +X
    East,
}

/// Every side, in the order faces are written.
pub const DIRECTIONS: [Direction; 6] = [
    Direction::Down,
    Direction::Up,
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

impl Direction {
    pub(super) fn parse(name: &str) -> Option<Direction> {
        Some(match name.to_ascii_lowercase().as_str() {
            // `bottom` is an old name some packs still use.
            "down" | "bottom" => Direction::Down,
            "up" => Direction::Up,
            "north" => Direction::North,
            "south" => Direction::South,
            "west" => Direction::West,
            "east" => Direction::East,
            _ => return None,
        })
    }

    /// As a vector.
    pub const fn vector(self) -> [i32; 3] {
        match self {
            Direction::Down => [0, -1, 0],
            Direction::Up => [0, 1, 0],
            Direction::North => [0, 0, -1],
            Direction::South => [0, 0, 1],
            Direction::West => [-1, 0, 0],
            Direction::East => [1, 0, 0],
        }
    }

    pub(super) fn float(self) -> Vec3 {
        self.vector().map(|v| v as f32)
    }

    /// What is up on a texture on this side.
    pub(super) fn local_up(self) -> Direction {
        match self {
            Direction::Up => Direction::North,
            Direction::Down => Direction::South,
            _ => Direction::Up,
        }
    }

    /// The corners of the side of a box, each axis 0 (from) or 1 (to), counterclockwise.
    pub const fn corners(self) -> [[usize; 3]; 4] {
        const C: [[usize; 3]; 8] = [
            [0, 0, 0],
            [0, 0, 1],
            [1, 0, 0],
            [1, 0, 1],
            [0, 1, 0],
            [0, 1, 1],
            [1, 1, 0],
            [1, 1, 1],
        ];
        match self {
            Direction::Down => [C[0], C[2], C[3], C[1]],
            Direction::Up => [C[5], C[7], C[6], C[4]],
            Direction::North => [C[2], C[0], C[4], C[6]],
            Direction::South => [C[1], C[3], C[7], C[5]],
            Direction::West => [C[0], C[1], C[5], C[4]],
            Direction::East => [C[3], C[2], C[6], C[7]],
        }
    }
}
