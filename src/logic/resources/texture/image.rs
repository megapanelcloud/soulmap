//! Decoded pictures.

use super::*;

/// Decoded pixels, 4 bytes (red, green, blue, opacity) each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row by row from the top.
    pub rgba: Vec<u8>,
}

/// The largest side of a texture; animated ones are high.
pub(super) const MAX_SIDE: u32 = 16384;

/// The most pixels of a texture (4096 × 4096): a tiny broken file can claim any size.
pub(super) const MAX_PIXELS: u64 = 1 << 24;

impl Image {
    /// Decodes a PNG of any colour type.
    pub fn decode(png: &[u8]) -> Option<Image> {
        let mut decoder = png::Decoder::new(Cursor::new(png));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().ok()?;
        let (width, height) = (reader.info().width, reader.info().height);
        if width > MAX_SIDE
            || height > MAX_SIDE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return None;
        }
        let mut data = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut data).ok()?;
        data.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => data,
            png::ColorType::Rgb => data
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            png::ColorType::Grayscale => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
            png::ColorType::Indexed => return None,
        };
        Some(Image {
            width: info.width,
            height: info.height,
            rgba,
        })
    }

    /// Encodes as PNG.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .write_header()
            .ok()?
            .write_image_data(&self.rgba)
            .ok()?;
        Some(out)
    }

    /// The pixels as `0xAARRGGBB`.
    pub fn argb(&self) -> impl Iterator<Item = u32> + '_ {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]]))
    }

    /// The average colour (straight); opacity is exactly 1 only when every pixel is opaque.
    pub(super) fn average(&self) -> Color {
        let (mut sum, mut opaque, mut count) = ([0f64; 3], 0f64, 0f64);
        for p in self.rgba.as_chunks::<4>().0 {
            let a = f64::from(p[3]) / 255.0;
            for (sum, &v) in sum.iter_mut().zip(p) {
                *sum += f64::from(v) / 255.0 * a;
            }
            opaque += a;
            count += 1.0;
        }
        if opaque == 0.0 {
            return Color::new(0.0, 0.0, 0.0, 0.0, false);
        }
        let [r, g, b] = sum.map(|v| (v / opaque) as f32);
        Color::new(r, g, b, (opaque / count) as f32, false)
    }

    /// Whether a pixel is neither opaque nor invisible.
    pub(super) fn half_transparent(&self) -> bool {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| !matches!(p[3], 0 | 255))
    }

    /// A part of the picture.
    pub(super) fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Option<Image> {
        if x.checked_add(width)? > self.width || y.checked_add(height)? > self.height || width == 0
        {
            return None;
        }
        let row = |line: u32| {
            let start = ((y + line) as usize * self.width as usize + x as usize) * 4;
            self.rgba.get(start..start + width as usize * 4)
        };
        let rows: Option<Vec<&[u8]>> = (0..height).map(row).collect();
        Some(Image {
            width,
            height,
            rgba: rows?.concat(),
        })
    }
}
