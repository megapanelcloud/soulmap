//! The far view: pictures of 500×500 columns with colour, height and block light, and coarser
//! levels averaged from them (BlueMap's `LowresLayer` and its PNG layout).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::logic::color::Color;
use crate::logic::grid::{Cell, cell_path};
use crate::logic::render::Column;
use crate::logic::resources::texture::Image;
use crate::storage::files;

/// Columns per side of a picture.
pub const SIZE: i32 = 500;
/// How many levels there are.
pub const LODS: usize = 3;
/// How many columns of a level become one of the next, per side.
pub const FACTOR: i32 = 5;
/// Pixels per side: one more, so neighbours join without a gap.
const PIXELS: usize = SIZE as usize + 1;
/// How many clean pictures of a level stay in memory (2 MB each).
const KEEP: usize = 8;

/// A picture: colours in the upper half, light and height in the lower.
#[derive(Debug)]
struct Picture {
    pixels: Vec<u32>,
    changed: bool,
    /// When it was last used, for [`KEEP`].
    used: u64,
}

impl Picture {
    fn empty() -> Picture {
        Picture {
            pixels: vec![0; PIXELS * PIXELS * 2],
            changed: false,
            used: 0,
        }
    }

    fn load(path: &Path) -> Option<Picture> {
        let image = Image::decode(&std::fs::read(path).ok()?)?;
        let fits = image.width as usize == PIXELS && image.height as usize == PIXELS * 2;
        fits.then(|| Picture {
            pixels: image.argb().collect(),
            ..Picture::empty()
        })
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let rgba = self
            .pixels
            .iter()
            .flat_map(|p| p.rotate_left(8).to_be_bytes())
            .collect();
        Image {
            width: PIXELS as u32,
            height: PIXELS as u32 * 2,
            rgba,
        }
        .encode()
    }

    fn set(&mut self, x: usize, z: usize, color: u32, meta: u32) {
        let at = z * PIXELS + x;
        let low = at + PIXELS * PIXELS;
        if self.pixels[at] != color || self.pixels[low] != meta {
            self.pixels[at] = color;
            self.pixels[low] = meta;
            self.changed = true;
        }
    }

    fn column(&self, x: usize, z: usize) -> Column {
        let at = z * PIXELS + x;
        let meta = self.pixels[at + PIXELS * PIXELS];
        Column {
            color: Color::from_argb(self.pixels[at], false),
            height: i32::from(meta as u16 as i16),
            light: (meta >> 16) as u8,
        }
    }

    /// The average of [`FACTOR`]² columns.
    fn average(&self, x: usize, z: usize) -> Column {
        let count = FACTOR * FACTOR;
        let (mut color, mut height, mut light) = (Color::NONE, 0, 0);
        for dz in 0..FACTOR as usize {
            for dx in 0..FACTOR as usize {
                let column = self.column(x + dx, z + dz);
                color = color.plus(column.color);
                height += column.height;
                light += i32::from(column.light);
            }
        }
        Column {
            color: color.divided(count as u32),
            height: height / count,
            light: (light / count) as u8,
        }
    }
}

/// The pictures of a map.
#[derive(Debug)]
pub struct Lowres {
    /// `tiles/` of the map.
    root: PathBuf,
    levels: [HashMap<Cell, Picture>; LODS],
    clock: u64,
}

/// Where a level's picture is saved; levels count from 1 there.
fn picture_path(root: &Path, level: usize, cell: Cell) -> PathBuf {
    root.join((level + 1).to_string())
        .join(cell_path(cell) + ".png")
}

impl Lowres {
    /// The pictures below a map's `tiles/` folder.
    pub fn new(root: PathBuf) -> Lowres {
        Lowres {
            root,
            levels: Default::default(),
            clock: 0,
        }
    }

    /// Sets a column.
    pub fn set(&mut self, x: i32, z: i32, column: Column) {
        self.set_level(0, x, z, column);
    }

    fn set_level(&mut self, level: usize, x: i32, z: i32, column: Column) {
        let color = column.color.straight().to_argb();
        let meta = 0xFF00_0000 | u32::from(column.light) << 16 | u32::from(column.height as u16);
        let cell = Cell::new(x.div_euclid(SIZE), z.div_euclid(SIZE));
        let (px, pz) = (x.rem_euclid(SIZE) as usize, z.rem_euclid(SIZE) as usize);
        self.picture(level, cell).set(px, pz, color, meta);
        // The first row and column are also the last ones of the neighbours.
        let last = SIZE as usize;
        if px == 0 {
            self.picture(level, Cell::new(cell.x - 1, cell.z))
                .set(last, pz, color, meta);
        }
        if pz == 0 {
            self.picture(level, Cell::new(cell.x, cell.z - 1))
                .set(px, last, color, meta);
        }
        if px == 0 && pz == 0 {
            self.picture(level, Cell::new(cell.x - 1, cell.z - 1))
                .set(last, last, color, meta);
        }
    }

    fn picture(&mut self, level: usize, cell: Cell) -> &mut Picture {
        self.clock += 1;
        let root = &self.root;
        let picture = self.levels[level].entry(cell).or_insert_with(|| {
            Picture::load(&picture_path(root, level, cell)).unwrap_or_else(Picture::empty)
        });
        picture.used = self.clock;
        picture
    }

    /// Whether a flush has something to write.
    pub fn is_changed(&self) -> bool {
        self.levels
            .iter()
            .flat_map(HashMap::values)
            .any(|p| p.changed)
    }

    /// Writes what changed, level by level, and lets old pictures go. Returns the level (from
    /// 1) and cell of every written picture. A picture that could not be written stays changed.
    pub fn flush(&mut self) -> io::Result<Vec<(usize, Cell)>> {
        let mut written = Vec::new();
        let mut result = Ok(());
        for level in 0..LODS {
            let changed: Vec<Cell> = self.levels[level]
                .iter()
                .filter(|(_, p)| p.changed)
                .map(|(&cell, _)| cell)
                .collect();
            for cell in changed {
                let Some(picture) = self.levels[level].get(&cell) else {
                    continue;
                };
                if level + 1 < LODS {
                    let columns: Vec<Column> = (0..SIZE / FACTOR)
                        .flat_map(|z| (0..SIZE / FACTOR).map(move |x| (x, z)))
                        .map(|(x, z)| picture.average((x * FACTOR) as usize, (z * FACTOR) as usize))
                        .collect();
                    let first = |v: i32| v.saturating_mul(SIZE / FACTOR);
                    for (i, column) in (0..).zip(columns) {
                        let (dx, dz) = (i % (SIZE / FACTOR), i / (SIZE / FACTOR));
                        let (x, z) = (first(cell.x) + dx, first(cell.z) + dz);
                        self.set_level(level + 1, x, z, column);
                    }
                }
                let Some(picture) = self.levels[level].get_mut(&cell) else {
                    continue;
                };
                let Some(png) = picture.encode() else {
                    continue;
                };
                match files::write(&picture_path(&self.root, level, cell), &png) {
                    Ok(()) => {
                        picture.changed = false;
                        written.push((level + 1, cell));
                    }
                    Err(error) => result = Err(error),
                }
            }
        }
        self.forget();
        result.map(|()| written)
    }

    fn forget(&mut self) {
        for level in &mut self.levels {
            let mut clean: Vec<(u64, Cell)> = level
                .iter()
                .filter(|(_, p)| !p.changed)
                .map(|(&cell, p)| (p.used, cell))
                .collect();
            clean.sort_unstable();
            let surplus = clean.len().saturating_sub(KEEP);
            for (_, cell) in &clean[..surplus] {
                level.remove(cell);
            }
        }
    }

    /// Drops everything that is not written (the map is deleted).
    pub fn discard(&mut self) {
        self.levels = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::files::tests::TempDir;

    fn column(color: u32, height: i32, light: u8) -> Column {
        Column {
            color: Color::from_argb(color, false),
            height,
            light,
        }
    }

    fn pixel(root: &Path, level: usize, cell: Cell, x: usize, z: usize) -> (u32, i32, u8) {
        let column = Picture::load(&picture_path(root, level - 1, cell))
            .unwrap()
            .column(x, z);
        (column.color.to_argb(), column.height, column.light)
    }

    #[test]
    fn columns_are_saved_where_the_web_app_reads_them() {
        let dir = TempDir::new("lowres-save");
        let mut lowres = Lowres::new(dir.path().to_owned());
        lowres.set(3, 504, column(0xFF12_3456, -60, 7));
        assert!(lowres.is_changed());
        let written = lowres.flush().unwrap();
        assert!(!lowres.is_changed());
        let cell = Cell::new(0, 1);
        assert_eq!(pixel(dir.path(), 1, cell, 3, 4), (0xFF12_3456, -60, 7));
        assert!(written.contains(&(1, cell)) && written.contains(&(3, Cell::new(0, 0))));
        assert!(lowres.flush().unwrap().is_empty());
    }

    #[test]
    fn the_first_row_is_the_last_of_the_neighbour() {
        let dir = TempDir::new("lowres-edge");
        let mut lowres = Lowres::new(dir.path().to_owned());
        lowres.set(0, 0, column(0xFFFF_0000, 5, 0));
        lowres.flush().unwrap();
        for (cell, x, z) in [
            ((0, 0), 0, 0),
            ((-1, 0), 500, 0),
            ((0, -1), 0, 500),
            ((-1, -1), 500, 500),
        ] {
            assert_eq!(
                pixel(dir.path(), 1, Cell::new(cell.0, cell.1), x, z).0,
                0xFFFF_0000
            );
        }
    }

    #[test]
    fn coarser_levels_average_and_continue_after_a_restart() {
        let dir = TempDir::new("lowres-average");
        for half in 0..2 {
            // The second half comes from another run: the first is read back from the file.
            let mut lowres = Lowres::new(dir.path().to_owned());
            for z in 0..25 {
                for x in 0..25 {
                    if (x + z) % 2 == half {
                        let color = if half == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 };
                        lowres.set(
                            x - 25,
                            z,
                            column(color, if half == 0 { 100 } else { 50 }, 10),
                        );
                    }
                }
            }
            lowres.flush().unwrap();
        }
        let (color, height, light) = pixel(dir.path(), 2, Cell::new(-1, 0), 499, 0);
        assert!((0x70..0x90).contains(&(color & 255)), "{color:08x}");
        assert!((74..=76).contains(&height) && light == 10);
        let (color, ..) = pixel(dir.path(), 3, Cell::new(-1, 0), 499, 0);
        assert!((0x70..0x90).contains(&(color & 255)), "{color:08x}");
    }

    #[test]
    fn damaged_pictures_start_empty() {
        let dir = TempDir::new("lowres-damaged");
        let path = picture_path(dir.path(), 0, Cell::new(0, 0));
        files::write(&path, b"no picture").unwrap();
        let mut lowres = Lowres::new(dir.path().to_owned());
        lowres.set(1, 1, column(0xFF00_FF00, 1, 1));
        lowres.flush().unwrap();
        assert_eq!(pixel(dir.path(), 1, Cell::new(0, 0), 1, 1).0, 0xFF00_FF00);
    }

    #[test]
    fn memory_stays_small() {
        let dir = TempDir::new("lowres-memory");
        let mut lowres = Lowres::new(dir.path().to_owned());
        for i in 0..12 {
            lowres.set(i * SIZE + 9, 9, column(0xFFFF_FFFF, 1, 1));
        }
        assert_eq!(lowres.levels[0].len(), 12);
        lowres.flush().unwrap();
        assert_eq!(lowres.levels[0].len(), KEEP);
    }
}
