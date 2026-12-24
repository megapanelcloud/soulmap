//! Colours with alpha, straight or premultiplied, with the operations BlueMap's renderer uses.

/// A colour with components from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Opacity.
    pub a: f32,
    /// Whether the components are already multiplied with `a`.
    pub premultiplied: bool,
}

impl Color {
    /// Nothing: the start of sums and layers.
    pub const NONE: Color = Color::new(0.0, 0.0, 0.0, 0.0, true);
    /// Opaque white.
    pub const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0, true);

    /// A colour of its components.
    pub const fn new(r: f32, g: f32, b: f32, a: f32, premultiplied: bool) -> Color {
        Color {
            r,
            g,
            b,
            a,
            premultiplied,
        }
    }

    /// A colour of `0xAARRGGBB`.
    pub fn from_argb(argb: u32, premultiplied: bool) -> Color {
        let part = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
        Color::new(part(16), part(8), part(0), part(24), premultiplied)
    }

    /// `0xAARRGGBB` of the components as they are.
    pub fn to_argb(self) -> u32 {
        let part = |v: f32| ((v * 255.0) as i32 & 0xFF) as u32;
        part(self.a) << 24 | part(self.r) << 16 | part(self.g) << 8 | part(self.b)
    }

    /// Reads `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` or a decimal `0xRRGGBB` number.
    pub fn parse(text: &str) -> Option<Color> {
        let Some(hex) = text.strip_prefix('#') else {
            let mut number = text.parse::<i64>().ok()? as u32;
            if number & 0xFF00_0000 == 0 {
                number |= 0xFF00_0000;
            }
            return Some(Color::from_argb(number, false));
        };
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let full = match hex.len() {
            3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => hex.to_owned(),
            _ => return None,
        };
        let full = if full.len() == 6 { full + "ff" } else { full };
        let rgba = u32::from_str_radix(&full, 16).ok()?;
        Some(Color::from_argb(rgba.rotate_right(8), false))
    }

    /// With components multiplied with the opacity.
    #[must_use]
    pub fn premultiplied(self) -> Color {
        if self.premultiplied {
            return self;
        }
        Color::new(
            self.r * self.a,
            self.g * self.a,
            self.b * self.a,
            self.a,
            true,
        )
    }

    /// With components not multiplied with the opacity.
    #[must_use]
    pub fn straight(self) -> Color {
        if !self.premultiplied {
            return self;
        }
        let m = if self.a > 0.0 { 1.0 / self.a } else { 1.0 };
        Color::new(self.r * m, self.g * m, self.b * m, self.a, false)
    }

    /// The sum of two colours (premultiplied).
    #[must_use]
    pub fn plus(self, other: Color) -> Color {
        let (a, b) = (self.premultiplied(), other.premultiplied());
        Color::new(a.r + b.r, a.g + b.g, a.b + b.b, a.a + b.a, true)
    }

    /// Every component divided (premultiplied): the end of an average.
    #[must_use]
    pub fn divided(self, divisor: u32) -> Color {
        let (c, p) = (self.premultiplied(), 1.0 / divisor.max(1) as f32);
        Color::new(c.r * p, c.g * p, c.b * p, c.a * p, true)
    }

    /// Tinted by `other`, in the form `other` has.
    #[must_use]
    pub fn multiply(self, other: Color) -> Color {
        let c = if other.premultiplied {
            self.premultiplied()
        } else {
            self.straight()
        };
        Color::new(
            c.r * other.r,
            c.g * other.g,
            c.b * other.b,
            c.a * other.a,
            other.premultiplied,
        )
    }

    /// Darkened: the colour components scaled, not the opacity.
    #[must_use]
    pub fn shade(self, light: f32) -> Color {
        Color {
            r: self.r * light,
            g: self.g * light,
            b: self.b * light,
            ..self
        }
    }

    /// With `top` laid over it.
    #[must_use]
    pub fn overlay(self, top: Color) -> Color {
        let (c, top) = (self.premultiplied(), top.premultiplied());
        let p = 1.0 - top.a;
        Color::new(
            p * c.r + top.r,
            p * c.g + top.g,
            p * c.b + top.b,
            p * c.a + top.a,
            true,
        )
    }

    /// Opaque, with the colour it has where it covers.
    #[must_use]
    pub fn flatten(self) -> Color {
        let m = if self.premultiplied && self.a > 0.0 && self.a != 1.0 {
            1.0 / self.a
        } else {
            1.0
        };
        Color::new(self.r * m, self.g * m, self.b * m, 1.0, self.premultiplied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_form() {
        for text in ["#7dabff", "#7dabffff"] {
            assert_eq!(Color::parse(text).unwrap().to_argb(), 0xFF7D_ABFF, "{text}");
        }
        assert_eq!(Color::parse("#fff").unwrap().to_argb(), 0xFFFF_FFFF);
        assert_eq!(Color::parse("#f008").unwrap().to_argb(), 0x88FF_0000);
        assert_eq!(
            Color::parse("8431445").unwrap().to_argb(),
            0xFF00_0000 | 8431445
        );
        for bad in ["", "#", "#12345", "#gggggg", "red", "#äöü"] {
            assert_eq!(Color::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn argb_survives_a_round_trip() {
        for argb in [0, 0xFFFF_FFFF, 0x8012_3456, 0xFF00_80FF] {
            assert_eq!(Color::from_argb(argb, false).to_argb(), argb);
        }
    }

    #[test]
    fn overlay_of_an_opaque_colour_hides_what_is_below() {
        let red = Color::new(1.0, 0.0, 0.0, 1.0, true);
        assert_eq!(Color::WHITE.overlay(red), red);
        assert_eq!(red.overlay(Color::NONE), red);
    }

    #[test]
    fn half_transparent_layers_mix() {
        let glass = Color::new(0.0, 0.0, 1.0, 0.5, false);
        let mixed = Color::new(1.0, 0.0, 0.0, 1.0, true).overlay(glass);
        assert_eq!((mixed.r, mixed.b, mixed.a), (0.5, 0.5, 1.0));
        assert_eq!(glass.premultiplied().straight(), glass);
    }

    #[test]
    fn averages_ignore_the_colour_of_invisible_parts() {
        let sum = Color::NONE
            .plus(Color::new(1.0, 1.0, 1.0, 1.0, true))
            .plus(Color::NONE);
        let average = sum.divided(2);
        assert_eq!(average.a, 0.5);
        assert_eq!(average.straight().r, 1.0);
        assert_eq!(average.flatten().r, 1.0);
    }
}
