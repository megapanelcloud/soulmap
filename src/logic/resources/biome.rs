//! Biome colours: the climate and effects of a biome's data file, the colour maps, and the two
//! grass modifiers of Vanilla.

use serde_json::Value;

use crate::logic::color::Color;

/// Vanilla's water colour for biomes that name none.
const DEFAULT_WATER: u32 = 0xFF3F_76E4;

/// What a biome does to its grass colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrassModifier {
    /// Nothing.
    None,
    /// Darker (dark forests).
    DarkForest,
    /// Two colours in patches (swamps).
    Swamp,
}

/// A biome's colours, computed once.
#[derive(Clone, Debug)]
pub struct Biome {
    /// Climate, for colour maps.
    pub temperature: f32,
    /// Climate, for colour maps.
    pub downfall: f32,
    /// Water.
    pub water: Color,
    /// Grass before the modifier.
    pub grass: Color,
    /// Leaves.
    pub foliage: Color,
    /// Leaf litter.
    pub dry_foliage: Color,
    /// Changes `grass` by position.
    pub modifier: GrassModifier,
}

/// The three colour maps every biome uses.
#[derive(Debug, Default)]
pub struct ColorMaps {
    /// `colormap/grass`.
    pub grass: Option<ColorMap>,
    /// `colormap/foliage`.
    pub foliage: Option<ColorMap>,
    /// `colormap/dry_foliage`.
    pub dry_foliage: Option<ColorMap>,
}

/// A 256×256 picture of colours by climate.
#[derive(Clone, Debug)]
pub struct ColorMap(pub Vec<u32>);

impl ColorMap {
    /// The colour of a climate.
    pub fn color(&self, temperature: f32, downfall: f32) -> Option<Color> {
        let temperature = f64::from(temperature.clamp(0.0, 1.0));
        let downfall = f64::from(downfall.clamp(0.0, 1.0)) * temperature;
        let x = ((1.0 - temperature) * 255.0) as usize;
        let y = ((1.0 - downfall) * 255.0) as usize;
        self.0
            .get(y << 8 | x)
            .map(|&c| Color::from_argb(c | 0xFF00_0000, true))
    }
}

/// A colour as biome files write it: `#rrggbb` or a number.
fn color(value: &Value) -> Option<Color> {
    match value {
        Value::String(text) => Color::parse(text),
        Value::Number(_) => Color::parse(&value.as_i64()?.to_string()),
        _ => None,
    }
}

impl Biome {
    /// Reads a biome's data file (`Value::Null`: Vanilla's defaults).
    pub fn new(data: &Value, maps: &ColorMaps) -> Biome {
        let number = |name: &str, default: f32| data[name].as_f64().map_or(default, |v| v as f32);
        let (temperature, downfall) = (number("temperature", 0.5), number("downfall", 0.5));
        let effects = &data["effects"];
        let mapped = |name: &str, map: &Option<ColorMap>, default: u32| {
            color(&effects[name])
                .or_else(|| map.as_ref()?.color(temperature, downfall))
                .unwrap_or(Color::from_argb(default, true))
                .premultiplied()
        };
        Biome {
            temperature,
            downfall,
            water: Color {
                a: 1.0,
                premultiplied: true,
                ..color(&effects["water_color"]).unwrap_or(Color::from_argb(DEFAULT_WATER, true))
            },
            grass: mapped("grass_color", &maps.grass, 0xFF52_952F),
            foliage: mapped("foliage_color", &maps.foliage, 0xFF48_B518),
            dry_foliage: mapped("dry_foliage_color", &maps.dry_foliage, 0xFF8F_5F33),
            modifier: match effects["grass_color_modifier"].as_str() {
                Some("dark_forest") => GrassModifier::DarkForest,
                Some("swamp") => GrassModifier::Swamp,
                _ => GrassModifier::None,
            },
        }
    }

    /// The grass colour at a block.
    pub fn grass_at(&self, x: i32, z: i32, noise: &SimplexNoise) -> Color {
        match self.modifier {
            GrassModifier::None => self.grass,
            GrassModifier::DarkForest => {
                let c = ((self.grass.to_argb() & 0xFE_FEFE) + 0x28_340A) >> 1;
                Color::from_argb(c | 0xFF00_0000, true)
            }
            GrassModifier::Swamp => {
                let n = noise.value(f64::from(x) * 0.0225, f64::from(z) * 0.0225);
                Color::from_argb(if n < -0.1 { 0xFF4C_763C } else { 0xFF6A_7039 }, true)
            }
        }
    }
}

/// `java.util.Random`, as far as the noise needs it.
struct JavaRandom(i64);

impl JavaRandom {
    fn new(seed: i64) -> JavaRandom {
        JavaRandom((seed ^ 0x5_DEEC_E66D) & ((1 << 48) - 1))
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(0x5_DEEC_E66D).wrapping_add(0xB) & ((1 << 48) - 1);
        (self.0 >> (48 - bits)) as i32
    }

    fn next_int(&mut self, bound: i32) -> i32 {
        if bound.isolate_lowest_one() == bound {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

/// Vanilla's two-dimensional simplex noise (swamp grass).
#[derive(Debug)]
pub struct SimplexNoise([u8; 256]);

const GRADIENT: [[f64; 2]; 12] = [
    [1.0, 1.0],
    [-1.0, 1.0],
    [1.0, -1.0],
    [-1.0, -1.0],
    [1.0, 0.0],
    [-1.0, 0.0],
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [0.0, 1.0],
    [0.0, -1.0],
];

impl SimplexNoise {
    /// The noise of swamp grass.
    pub fn swamp_grass() -> SimplexNoise {
        let mut random = JavaRandom::new(2345);
        // Three doubles Vanilla draws first: two `next` calls each.
        for _ in 0..6 {
            random.next(27);
        }
        let mut p = [0u8; 256];
        for (i, p) in (0..=255).zip(&mut p) {
            *p = i;
        }
        for i in 0..256usize {
            let offset = random.next_int(256 - i as i32) as usize;
            p.swap(i, i + offset);
        }
        SimplexNoise(p)
    }

    fn p(&self, index: i64) -> i64 {
        i64::from(self.0[(index & 255) as usize])
    }

    /// The noise at a point, from -1 to 1.
    pub fn value(&self, x: f64, y: f64) -> f64 {
        let f2 = 0.5 * (3f64.sqrt() - 1.0);
        let g2 = (3.0 - 3f64.sqrt()) / 6.0;
        let skew = (x + y) * f2;
        let (i, j) = ((x + skew).floor(), (y + skew).floor());
        let unskew = (i + j) * g2;
        let (x0, y0) = (x - (i - unskew), y - (j - unskew));
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let (ii, jj) = (i as i64 & 255, j as i64 & 255);
        let corner = |gradient: i64, x: f64, y: f64| {
            let t = 0.5 - x * x - y * y;
            if t < 0.0 {
                return 0.0;
            }
            let [gx, gy] = GRADIENT[(gradient % 12) as usize];
            t * t * t * t * (gx * x + gy * y)
        };
        let n0 = corner(self.p(ii + self.p(jj)), x0, y0);
        let n1 = corner(
            self.p(ii + i1 + self.p(jj + j1)),
            x0 - i1 as f64 + g2,
            y0 - j1 as f64 + g2,
        );
        let n2 = corner(
            self.p(ii + 1 + self.p(jj + 1)),
            x0 - 1.0 + 2.0 * g2,
            y0 - 1.0 + 2.0 * g2,
        );
        70.0 * (n0 + n1 + n2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A map where the colour tells its position: red is x, green is y.
    fn map() -> ColorMap {
        ColorMap(
            (0..65536)
                .map(|i: u32| (i & 255) << 16 | (i >> 8) << 8)
                .collect(),
        )
    }

    #[test]
    fn java_random_matches_java() {
        // `new Random(42)`: nextInt(10) gives 0, 3, 8, 4, 0; nextInt(256) of seed 0 gives 187.
        let mut random = JavaRandom::new(42);
        let drawn: Vec<i32> = (0..5).map(|_| random.next_int(10)).collect();
        assert_eq!(drawn, [0, 3, 8, 4, 0]);
        assert_eq!(JavaRandom::new(0).next_int(256), 187);
    }

    #[test]
    fn colour_maps_are_read_by_climate() {
        let at = |t, d| map().color(t, d).unwrap().to_argb();
        assert_eq!(at(1.0, 1.0), 0xFF00_0000);
        assert_eq!(at(0.0, 1.0), 0xFFFF_FF00);
        assert_eq!(at(2.0, 0.0), 0xFF00_FF00);
        assert!(ColorMap(Vec::new()).color(0.5, 0.5).is_none());
    }

    #[test]
    fn a_biome_file_overrides_the_map() {
        let maps = ColorMaps {
            grass: Some(map()),
            ..ColorMaps::default()
        };
        let data = json!({"temperature": 1.0, "downfall": 1.0, "effects": {
            "water_color": "#617b64", "foliage_color": 6975545}});
        let biome = Biome::new(&data, &maps);
        assert_eq!(biome.water.to_argb(), 0xFF61_7B64);
        assert_eq!(biome.foliage.to_argb(), 0xFF00_0000 | 6975545);
        assert_eq!(biome.grass.to_argb(), 0xFF00_0000);
        assert_eq!(biome.dry_foliage.to_argb(), 0xFF8F_5F33);
        let unknown = Biome::new(&Value::Null, &ColorMaps::default());
        assert_eq!(unknown.water.to_argb(), DEFAULT_WATER);
    }

    #[test]
    fn grass_modifiers() {
        let noise = SimplexNoise::swamp_grass();
        let biome = |modifier: &str| {
            let data = json!({"effects": {"grass_color": "#507a32",
                "grass_color_modifier": modifier}});
            Biome::new(&data, &ColorMaps::default())
        };
        assert_eq!(biome("none").grass_at(0, 0, &noise).to_argb(), 0xFF50_7A32);
        assert_eq!(
            biome("dark_forest").grass_at(0, 0, &noise).to_argb(),
            0xFF3C_571E
        );
        let swamp = biome("swamp");
        let colors: std::collections::BTreeSet<u32> = (0..400)
            .map(|x| swamp.grass_at(x, 7, &noise).to_argb())
            .collect();
        assert_eq!(
            colors.into_iter().collect::<Vec<_>>(),
            [0xFF4C_763C, 0xFF6A_7039]
        );
    }

    #[test]
    fn noise_stays_in_range() {
        let noise = SimplexNoise::swamp_grass();
        for i in -500..500 {
            let v = noise.value(f64::from(i) * 0.37, f64::from(i) * -0.11);
            assert!((-1.0..=1.0).contains(&v));
        }
    }
}
