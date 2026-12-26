//! Fixed markers from a map's file, as the JSON the web app reads. Labels and details may have
//! placeholders; their values are escaped where the web app shows HTML.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::logic::color::Color;

/// A group of markers.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct MarkerSet {
    /// Its name in the menu.
    pub label: String,
    /// Whether viewers can turn it off.
    #[serde(default = "yes")]
    pub toggleable: bool,
    /// Whether it starts turned off.
    #[serde(default)]
    pub default_hidden: bool,
    /// Sets with lower numbers come first.
    #[serde(default)]
    pub sorting: i32,
    /// The markers by id.
    #[serde(default)]
    pub markers: BTreeMap<String, Marker>,
}

fn yes() -> bool {
    true
}

/// A marker as a list names it.
#[derive(Debug, PartialEq)]
pub struct Listed<'a> {
    /// The id of its set.
    pub set: &'a str,
    /// Its id.
    pub id: &'a str,
    /// `poi`, `html`, `line`, `shape` or `extrude`.
    pub kind: &'static str,
    /// Its label as written.
    pub label: &'a str,
    /// Where it is.
    pub position: [f64; 3],
}

/// The markers the map shows.
pub fn list(sets: &BTreeMap<String, MarkerSet>) -> impl Iterator<Item = Listed<'_>> {
    sets.iter().flat_map(|(set, markers)| {
        let shown = markers
            .markers
            .iter()
            .filter(|(_, m)| m.problem().is_none());
        shown.map(|(id, marker)| Listed {
            set,
            id,
            kind: marker.kind.word(),
            label: &marker.label,
            position: marker.place(),
        })
    })
}

/// A marker.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Marker {
    #[serde(rename = "type")]
    kind: Kind,
    label: String,
    /// Where it is; the middle of its points when it has some.
    position: Option<[f64; 3]>,
    /// HTML shown on a click.
    detail: Option<String>,
    /// HTML of an `html` marker.
    html: Option<String>,
    /// Address of a picture.
    icon: Option<String>,
    /// The pixel of the picture (or HTML) that lies on the position.
    anchor: Option<[i32; 2]>,
    #[serde(default)]
    classes: Vec<String>,
    #[serde(default = "yes")]
    listed: bool,
    #[serde(default)]
    sorting: i32,
    min_distance: Option<f64>,
    max_distance: Option<f64>,
    /// Points of a line.
    line: Option<Vec<[f64; 3]>>,
    /// Corners of a shape, x and z.
    shape: Option<Vec<[f64; 2]>>,
    /// Shapes cut out of it.
    #[serde(default)]
    holes: Vec<Vec<[f64; 2]>>,
    /// Height of a `shape`.
    shape_y: Option<f64>,
    /// Lower end of an `extrude`.
    shape_min_y: Option<f64>,
    /// Upper end of an `extrude`.
    shape_max_y: Option<f64>,
    line_width: Option<f64>,
    line_color: Option<String>,
    fill_color: Option<String>,
    /// Whether blocks hide it.
    #[serde(default)]
    depth_test: bool,
    /// Address opened on a click.
    link: Option<String>,
    #[serde(default)]
    new_tab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Poi,
    Html,
    Line,
    Shape,
    Extrude,
}

impl Kind {
    /// Its name in files and for the web app.
    fn word(self) -> &'static str {
        match self {
            Kind::Poi => "poi",
            Kind::Html => "html",
            Kind::Line => "line",
            Kind::Shape => "shape",
            Kind::Extrude => "extrude",
        }
    }
}

/// Makes a text safe inside HTML.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Replaces the placeholders of a text that is HTML itself: only their values are escaped.
/// `resolve` replaces placeholders in a text.
fn resolve_html(html: &str, resolve: &dyn Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('%') {
        let Some(length) = rest[start + 1..].find('%') else {
            break;
        };
        let end = start + 1 + length;
        let token = &rest[start..=end];
        let value = resolve(token);
        out.push_str(&rest[..start]);
        if value == token || token.contains(char::is_whitespace) {
            // No placeholder ("50% of 100%"): the second sign may start one.
            out.push_str(&rest[start..end]);
            rest = &rest[end..];
        } else {
            out.push_str(&escape_html(&value));
            rest = &rest[end + 1..];
        }
    }
    out + rest
}

fn color(text: &Option<String>, default: u32) -> Value {
    let c = text
        .as_deref()
        .and_then(Color::parse)
        .unwrap_or(Color::from_argb(default, false));
    let byte = |v: f32| (v * 255.0).round() as u8;
    json!({"r": byte(c.r), "g": byte(c.g), "b": byte(c.b), "a": c.a})
}

fn xyz([x, y, z]: [f64; 3]) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn xz(points: &[[f64; 2]]) -> Value {
    points
        .iter()
        .map(|[x, z]| json!({"x": x, "z": z}))
        .collect()
}

impl Marker {
    /// What is wrong with it, for the log.
    fn problem(&self) -> Option<&'static str> {
        let points = |list: Option<usize>, least: usize| list.unwrap_or(0) < least;
        match self.kind {
            Kind::Poi | Kind::Html if self.position.is_none() => Some("needs a position"),
            Kind::Html if self.html.is_none() => Some("needs html"),
            Kind::Line if points(self.line.as_ref().map(Vec::len), 2) => {
                Some("needs a line of at least two points")
            }
            Kind::Shape | Kind::Extrude if points(self.shape.as_ref().map(Vec::len), 3) => {
                Some("needs a shape of at least three corners")
            }
            Kind::Shape if self.shape_y.is_none() => Some("needs shape-y"),
            Kind::Extrude if self.shape_min_y.is_none() || self.shape_max_y.is_none() => {
                Some("needs shape-min-y and shape-max-y")
            }
            _ if [&self.line_color, &self.fill_color]
                .iter()
                .any(|c| c.as_deref().is_some_and(|c| Color::parse(c).is_none())) =>
            {
                Some("has a colour that is not like #ff0000 or #ff000080")
            }
            _ => None,
        }
    }

    /// Where it is on the map.
    fn place(&self) -> [f64; 3] {
        self.position.unwrap_or_else(|| self.middle())
    }

    /// The middle of its points.
    fn middle(&self) -> [f64; 3] {
        let y = self.shape_y.or(self.shape_max_y).unwrap_or(0.0);
        let points: Vec<[f64; 3]> = match (&self.line, &self.shape) {
            (Some(line), _) => line.clone(),
            (_, Some(shape)) => shape.iter().map(|&[x, z]| [x, y, z]).collect(),
            _ => Vec::new(),
        };
        let count = points.len().max(1) as f64;
        std::array::from_fn(|i| points.iter().map(|p| p[i]).sum::<f64>() / count)
    }

    fn to_json(&self, resolve: &dyn Fn(&str) -> String) -> Value {
        let label = resolve(&self.label);
        let mut out = Map::new();
        let mut put = |name: &str, value: Value| {
            if !value.is_null() {
                out.insert(name.to_owned(), value);
            }
        };
        put("type", json!(self.kind.word()));
        put("position", xyz(self.place()));
        // The web app shows the detail as HTML and takes the label when there is none.
        // An empty detail must not be sent: the web app would show the label as HTML.
        let detail = self.detail.as_deref().map(|d| resolve_html(d, resolve));
        let detail = detail
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| escape_html(&label));
        put("label", json!(label));
        put("detail", json!(detail));
        put("listed", json!(self.listed));
        put("sorting", json!(self.sorting));
        put("minDistance", json!(self.min_distance));
        put("maxDistance", json!(self.max_distance));
        match self.kind {
            Kind::Poi | Kind::Html => {
                put("classes", json!(self.classes));
                put("icon", json!(self.icon));
                put(
                    "html",
                    json!(self.html.as_deref().map(|h| resolve_html(h, resolve))),
                );
                let anchor = self.anchor.map(|[x, y]| json!({"x": x, "y": y}));
                let default = (self.icon.is_none() && self.kind == Kind::Poi)
                    .then(|| json!({"x": 25, "y": 45}));
                put(
                    "anchor",
                    anchor.or(default).unwrap_or(json!({"x": 0, "y": 0})),
                );
            }
            Kind::Line | Kind::Shape | Kind::Extrude => {
                put(
                    "line",
                    json!(
                        self.line
                            .as_ref()
                            .map(|l| l.iter().map(|&p| xyz(p)).collect::<Vec<_>>())
                    ),
                );
                put("shape", json!(self.shape.as_deref().map(xz)));
                put("holes", self.holes.iter().map(|hole| xz(hole)).collect());
                put("shapeY", json!(self.shape_y));
                put("shapeMinY", json!(self.shape_min_y));
                put("shapeMaxY", json!(self.shape_max_y));
                put("lineWidth", json!(self.line_width));
                put("lineColor", color(&self.line_color, 0xFFFF_0000));
                put("fillColor", color(&self.fill_color, 0x32C8_0000));
                put("depthTest", json!(self.depth_test));
                put("link", json!(self.link));
                put("newTab", json!(self.new_tab));
            }
        }
        Value::Object(out)
    }
}

/// What is wrong with markers, one line each. Those markers are left out.
pub fn problems(sets: &BTreeMap<String, MarkerSet>) -> Vec<String> {
    let markers = sets
        .iter()
        .flat_map(|(set, s)| s.markers.iter().map(move |(id, m)| (set, id, m)));
    markers
        .filter_map(|(set, id, marker)| Some(format!("marker {set}.{id} {}", marker.problem()?)))
        .collect()
}

/// `markers.json` of a map.
pub fn to_json(sets: &BTreeMap<String, MarkerSet>, resolve: &dyn Fn(&str) -> String) -> Value {
    let sets = sets.iter().map(|(id, set)| {
        let markers = set.markers.iter().filter(|(_, m)| m.problem().is_none());
        let markers: Map<String, Value> = markers
            .map(|(id, marker)| (id.clone(), marker.to_json(resolve)))
            .collect();
        let set = json!({
            "label": resolve(&set.label),
            "toggleable": set.toggleable,
            "defaultHidden": set.default_hidden,
            "sorting": set.sorting,
            "markers": markers,
        });
        (id.clone(), set)
    });
    Value::Object(sets.collect())
}

/// The spawn as a marker set, for maps that do not define one with this id.
pub fn spawn_set(label: &str, [x, y, z]: [f64; 3]) -> Value {
    json!({
        "label": label, "toggleable": true, "defaultHidden": false, "sorting": -10,
        "markers": {"spawn": {
            "type": "poi", "label": label, "detail": escape_html(label), "classes": [],
            "position": {"x": x, "y": y, "z": z}, "anchor": {"x": 25, "y": 45},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets(toml: &str) -> BTreeMap<String, MarkerSet> {
        toml::from_str(toml).unwrap()
    }

    fn resolve(text: &str) -> String {
        text.replace("%server_online%", "7")
            .replace("%evil_name%", "<img src=x>")
    }

    #[test]
    fn the_example_in_the_docs_works_and_every_field_is_explained() {
        #[derive(Deserialize)]
        #[serde(rename_all = "kebab-case")]
        struct File {
            marker_sets: BTreeMap<String, MarkerSet>,
        }
        let docs = include_str!("../../docs/markers.md");
        let example = docs.split("```toml\n").nth(1).unwrap();
        let file: File = toml::from_str(example.split("```").next().unwrap()).unwrap();
        assert_eq!(file.marker_sets["places"].markers.len(), 3);
        assert_eq!(problems(&file.marker_sets), Vec::<String>::new());

        // An unknown field is answered with the names of all.
        let error = toml::from_str::<Marker>("nothing = 1")
            .unwrap_err()
            .to_string();
        let names: Vec<&str> = error.split('`').skip(3).step_by(2).collect();
        assert!(names.len() > 20, "{error}");
        for name in names {
            assert!(docs.contains(&format!("`{name}`")), "{name} is missing");
        }
    }

    #[test]
    fn the_list_names_what_the_map_shows() {
        let sets = sets(
            r#"
            [a]
            label = "A"
            [a.markers.line]
            type = "line"
            label = "L"
            line = [[0, 1, 0], [2, 3, 4]]
            [a.markers.broken]
            type = "poi"
            label = "no position"
            "#,
        );
        let listed: Vec<Listed<'_>> = list(&sets).collect();
        let line = Listed {
            set: "a",
            id: "line",
            kind: "line",
            label: "L",
            position: [1.0, 2.0, 2.0],
        };
        assert_eq!(listed, [line]);
    }

    #[test]
    fn markers_become_the_json_of_the_web_app() {
        let sets = sets(
            r##"
            [places]
            label = "Places (%server_online%)"
            [places.markers.spawn]
            type = "poi"
            label = "Spawn"
            position = [0.5, 70, 1]
            [places.markers.border]
            type = "extrude"
            label = "Zone"
            shape = [[0, 0], [10, 0], [10, 20], [0, 20]]
            shape-min-y = 10
            shape-max-y = 90
            fill-color = "#00ff0080"
            "##,
        );
        assert!(problems(&sets).is_empty());
        let json = to_json(&sets, &resolve);
        let places = &json["places"];
        assert_eq!(places["label"], "Places (7)");
        assert_eq!(
            places["markers"]["spawn"]["position"],
            json!({"x": 0.5, "y": 70.0, "z": 1.0})
        );
        assert_eq!(places["markers"]["spawn"]["classes"], json!([]));
        let zone = &places["markers"]["border"];
        assert_eq!(zone["position"], json!({"x": 5.0, "y": 90.0, "z": 10.0}));
        assert_eq!(
            (&zone["shapeMinY"], &zone["fillColor"]["g"]),
            (&json!(10.0), &json!(255))
        );
        assert!(zone.get("minDistance").is_none());
    }

    #[test]
    fn values_of_placeholders_cannot_add_html() {
        let sets = sets(
            r##"
            [a]
            label = "a"
            [a.markers.x]
            type = "poi"
            label = "%evil_name%"
            position = [0, 0, 0]
            [a.markers.y]
            type = "html"
            label = "y"
            html = "<b>%evil_name%</b> 50% of 100% for %server_online%"
            position = [0, 0, 0]
            "##,
        );
        let markers = &to_json(&sets, &resolve)["a"]["markers"];
        assert_eq!(markers["x"]["detail"], "&lt;img src=x&gt;");
        assert_eq!(
            markers["y"]["html"],
            "<b>&lt;img src=x&gt;</b> 50% of 100% for 7"
        );
    }

    #[test]
    fn incomplete_markers_are_named_and_left_out() {
        let sets = sets(
            r##"
            [a]
            label = "a"
            markers.p = { type = "poi", label = "p" }
            markers.l = { type = "line", label = "l", line = [[0, 0, 0]] }
            markers.s = { type = "shape", label = "s", shape = [[0, 0], [1, 1], [2, 0]] }
            markers.c = { type = "line", label = "c", line = [[0, 0, 0], [1, 1, 1]], line-color = "red" }
            markers.ok = { type = "line", label = "ok", line = [[0, 0, 0], [2, 4, 6]] }
            "##,
        );
        let problems = problems(&sets);
        assert_eq!(problems.len(), 4);
        assert!(problems.iter().any(|p| p == "marker a.p needs a position"));
        let json = to_json(&sets, &|t| t.to_owned());
        assert_eq!(json["a"]["markers"].as_object().unwrap().len(), 1);
        assert_eq!(json["a"]["markers"]["ok"]["position"]["y"], 2.0);
    }

    #[test]
    fn an_empty_detail_does_not_show_the_label_as_html() {
        let sets = sets(
            r#"
            [a]
            label = "A"
            [a.markers.b]
            type = "poi"
            label = "%evil_name%"
            position = [0, 0, 0]
            detail = ""
            "#,
        );
        let json = to_json(&sets, &resolve);
        assert_eq!(json["a"]["markers"]["b"]["detail"], "&lt;img src=x&gt;");
    }
}
