//! Render masks: which part of a world a map shows. Shapes are layered; the last one that
//! contains a block decides whether it is drawn.

use serde::Deserialize;

/// A shape in a map's `render-mask` list.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct MaskEntry {
    /// `box` (default), `circle`, `ellipse` or `polygon`.
    #[serde(rename = "type")]
    pub kind: Kind,
    /// Removes the shape instead of adding it.
    pub subtract: bool,
    /// Lowest block of a box.
    pub min_x: Option<i32>,
    /// Highest block of a box.
    pub max_x: Option<i32>,
    /// Lowest block of a box.
    pub min_z: Option<i32>,
    /// Highest block of a box.
    pub max_z: Option<i32>,
    /// Lowest block of every shape.
    pub min_y: Option<i32>,
    /// Highest block of every shape.
    pub max_y: Option<i32>,
    /// Middle of a circle or ellipse.
    pub center_x: f64,
    /// Middle of a circle or ellipse.
    pub center_z: f64,
    /// Radius of a circle.
    pub radius: f64,
    /// Radius of an ellipse along x.
    pub radius_x: f64,
    /// Radius of an ellipse along z.
    pub radius_z: f64,
    /// Corners of a polygon: `[[x, z], …]`.
    pub shape: Vec<[f64; 2]>,
}

/// The kinds of shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Between two corners.
    #[default]
    Box,
    /// Around a middle.
    Circle,
    /// Around a middle, with two radii.
    Ellipse,
    /// Between corners.
    Polygon,
}

impl MaskEntry {
    /// Whether it applies at a height.
    fn has_y(&self, y: i32) -> bool {
        self.min_y.is_none_or(|min| y >= min) && self.max_y.is_none_or(|max| y <= max)
    }

    fn has_column(&self, x: i32, z: i32) -> bool {
        let (fx, fz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let ellipse = |rx: f64, rz: f64| {
            let (dx, dz) = ((fx - self.center_x) / rx, (fz - self.center_z) / rz);
            rx > 0.0 && rz > 0.0 && dx * dx + dz * dz <= 1.0
        };
        match self.kind {
            Kind::Box => {
                self.min_x.is_none_or(|min| x >= min)
                    && self.max_x.is_none_or(|max| x <= max)
                    && self.min_z.is_none_or(|min| z >= min)
                    && self.max_z.is_none_or(|max| z <= max)
            }
            Kind::Circle => ellipse(self.radius, self.radius),
            Kind::Ellipse => ellipse(self.radius_x, self.radius_z),
            Kind::Polygon => {
                // A ray to one side crosses the outline an odd number of times from inside.
                let corners = self.shape.iter().zip(self.shape.iter().cycle().skip(1));
                corners.fold(false, |inside, (&[ax, az], &[bx, bz])| {
                    let crosses =
                        (az > fz) != (bz > fz) && fx < (bx - ax) * (fz - az) / (bz - az) + ax;
                    inside != crosses
                })
            }
        }
    }

    /// The columns it can contain: `[min x, min z, max x, max z]`.
    fn bounds(&self) -> [f64; 4] {
        let around = |rx: f64, rz: f64| {
            let (x, z) = (self.center_x, self.center_z);
            [x - rx, z - rz, x + rx, z + rz]
        };
        let or = |v: Option<i32>, default: f64| v.map_or(default, f64::from);
        match self.kind {
            Kind::Box => [
                or(self.min_x, f64::NEG_INFINITY),
                or(self.min_z, f64::NEG_INFINITY),
                or(self.max_x, f64::INFINITY),
                or(self.max_z, f64::INFINITY),
            ],
            Kind::Circle => around(self.radius, self.radius),
            Kind::Ellipse => around(self.radius_x, self.radius_z),
            Kind::Polygon => self.shape.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |[x0, z0, x1, z1], &[x, z]| [x0.min(x), z0.min(z), x1.max(x), z1.max(z)],
            ),
        }
    }
}

/// The layers of a map.
#[derive(Clone, Debug, Default)]
pub struct Mask(Vec<MaskEntry>);

impl Mask {
    /// A mask of its layers; none show everything.
    pub fn new(mut layers: Vec<MaskEntry>) -> Mask {
        if layers.first().is_some_and(|layer| layer.subtract) {
            layers.insert(0, MaskEntry::default());
        }
        Mask(layers)
    }

    /// Whether it shows everything.
    pub fn is_everything(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a block is shown.
    pub fn shows(&self, x: i32, y: i32, z: i32) -> bool {
        let layer = self
            .0
            .iter()
            .rev()
            .find(|layer| layer.has_y(y) && layer.has_column(x, z));
        layer.map_or(self.0.is_empty(), |layer| !layer.subtract)
    }

    /// Whether nothing between two columns can be shown (`false` when that is not certain).
    pub fn hides_area(&self, min: (i32, i32), max: (i32, i32)) -> bool {
        !self.0.is_empty()
            && self.0.iter().filter(|layer| !layer.subtract).all(|layer| {
                let [x0, z0, x1, z1] = layer.bounds();
                x0 > f64::from(max.0) + 1.0
                    || z0 > f64::from(max.1) + 1.0
                    || x1 < f64::from(min.0)
                    || z1 < f64::from(min.1)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(toml: &str) -> Mask {
        #[derive(Deserialize)]
        struct File {
            mask: Vec<MaskEntry>,
        }
        Mask::new(toml::from_str::<File>(toml).unwrap().mask)
    }

    #[test]
    fn no_mask_shows_everything() {
        let mask = Mask::default();
        assert!(mask.shows(i32::MIN, 0, i32::MAX) && !mask.hides_area((0, 0), (31, 31)));
    }

    #[test]
    fn the_last_layer_with_the_block_decides() {
        let mask = mask(
            "mask = [{min-x = -10, max-x = 10}, {subtract = true, min-y = 90, max-y = 127},
                     {min-x = 0, max-x = 0, min-y = 100, max-y = 100}]",
        );
        assert!(mask.shows(10, 64, 9999));
        assert!(!mask.shows(11, 64, 0));
        assert!(!mask.shows(5, 90, 0));
        assert!(mask.shows(5, 128, 0));
        assert!(mask.shows(0, 100, 0));
        assert!(mask.hides_area((12, 0), (40, 40)) && !mask.hides_area((10, 0), (40, 40)));
    }

    #[test]
    fn a_mask_that_starts_with_a_hole_shows_the_rest() {
        let mask = mask("mask = [{subtract = true, min-y = 90, max-y = 127}]");
        assert!(mask.shows(0, 89, 0) && !mask.shows(0, 100, 0) && mask.shows(0, 128, 0));
        assert!(!mask.hides_area((0, 0), (31, 31)));
    }

    #[test]
    fn round_shapes_and_polygons() {
        let circle = mask("mask = [{type = 'circle', center-x = 100, center-z = 0, radius = 10}]");
        assert!(circle.shows(107, 0, 6) && !circle.shows(108, 0, 8));
        assert!(circle.hides_area((-50, -50), (0, 0)));
        let ellipse = mask("mask = [{type = 'ellipse', radius-x = 20, radius-z = 5}]");
        assert!(ellipse.shows(18, 0, 0) && !ellipse.shows(0, 0, 6));
        let polygon = mask(
            "mask = [{type = 'polygon', shape = [[0, 0], [20, 0], [20, 20], [10, 5], [0, 20]]}]",
        );
        assert!(polygon.shows(1, 0, 15) && !polygon.shows(10, 0, 15) && !polygon.shows(-1, 0, 1));
        assert!(!mask("mask = [{type = 'polygon'}]").shows(0, 0, 0));
    }

    #[test]
    fn mistakes_in_the_config_are_errors() {
        assert!(toml::from_str::<MaskEntry>("minx = 4").is_err());
        assert!(toml::from_str::<MaskEntry>("type = 'star'").is_err());
    }
}
