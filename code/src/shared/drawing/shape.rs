//! Shapes: what a Drawing is made of, and the limits a page keeps to.

use serde::{Deserialize, Serialize};

keyed_enum! {
    /// What a shape is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub enum ShapeKind {
        /// Freehand: a polyline through its points.
        Stroke = "stroke",
        /// From the first point to the second.
        Line = "line",
        /// A line with a head at the second point.
        Arrow = "arrow",
        /// Spanning its two points.
        Rectangle = "rectangle",
        /// Inside the box spanned by its two points.
        Ellipse = "ellipse",
        /// Text whose top-left corner is the origin.
        Text = "text",
    }
}

/// One shape of a Drawing, in drawing coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    /// Unique within the Drawing; made by the client that drew it.
    pub id: String,
    pub kind: ShapeKind,
    /// Origin; `points` are relative to it.
    pub x: f64,
    pub y: f64,
    /// Flat `[x0, y0, x1, y1, ...]`, relative to the origin.
    pub points: Vec<f64>,
    /// A CSS color such as `#1e1e1e`.
    pub color: String,
    /// Stroke width (for text: the font size is derived from it).
    pub width: f64,
    /// Order on the page: higher is drawn later, on top.
    pub z: f64,
    pub text: Option<String>,
}

/// The colors a member can pick: name and CSS value. All read well on white.
pub const COLORS: [(&str, &str); 6] = [
    ("Black", "#1e1e1e"),
    ("Red", "#e03131"),
    ("Orange", "#e8590c"),
    ("Green", "#2f9e44"),
    ("Blue", "#1971c2"),
    ("Violet", "#9c36b5"),
];

/// The stroke widths a member can pick: width and name.
pub const WIDTHS: [(f64, &str); 3] = [(2.0, "Thin"), (4.0, "Medium"), (8.0, "Thick")];

/// The handwriting font text shapes are drawn in (bundled for the PNG, served to the
/// browser at [`TEXT_FONT_PATH`]).
pub const TEXT_FONT: &str = "Caveat";

/// Where the browser loads [`TEXT_FONT`] from.
pub const TEXT_FONT_PATH: &str = "/fonts/caveat.ttf";

/// A text shape's average character width, as a share of its font size: enough to
/// size the text box and a text shape's bounds before the font has measured anything.
pub const TEXT_ADVANCE: f64 = 0.45;

/// A text shape's line height, as a share of its font size.
pub const TEXT_LINE: f64 = 1.25;

/// The most characters a text shape holds.
pub const TEXT_MAX: usize = 2_000;

/// The most numbers one shape's `points` holds: 10,000 points. A long pen stroke has a
/// few hundred.
pub const POINTS_MAX: usize = 20_000;

/// The most numbers all of a Drawing's `points` hold together.
pub const DRAWING_POINTS_MAX: usize = 1_000_000;

/// The longest shape id, in bytes. Pages make 32-character ones.
pub const SHAPE_ID_MAX: usize = 128;

/// The stroke widths a stored shape may have; others are clamped when read.
pub(super) const WIDTH_RANGE: (f64, f64) = (1.0, 32.0);

/// The color of a shape whose stored color isn't one of [`COLORS`].
pub(super) const DEFAULT_COLOR: &str = "#1e1e1e";

/// Keep stored coordinates short: a tenth of a unit is plenty.
pub fn round(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Shape {
    /// Absolute points as pairs.
    pub fn absolute_points(&self) -> Vec<(f64, f64)> {
        let (pairs, _) = self.points.as_chunks::<2>();
        pairs
            .iter()
            .map(|[px, py]| (self.x + px, self.y + py))
            .collect()
    }

    /// A shape drawn by dragging from `from` to `to` (line, arrow, rectangle or ellipse).
    /// `None` when the drag is too short to draw anything.
    pub fn dragged(
        kind: ShapeKind,
        from: (f64, f64),
        to: (f64, f64),
        style: (&str, f64),
    ) -> Option<Shape> {
        let (x, y) = (round(from.0), round(from.1));
        let (dx, dy) = (round(to.0 - x), round(to.1 - y));
        let long_enough = match kind {
            ShapeKind::Line | ShapeKind::Arrow => dx.hypot(dy) >= 2.0,
            ShapeKind::Rectangle | ShapeKind::Ellipse => dx.abs() >= 2.0 && dy.abs() >= 2.0,
            ShapeKind::Stroke | ShapeKind::Text => false,
        };
        long_enough.then(|| Shape {
            id: String::new(),
            kind,
            x,
            y,
            points: vec![0.0, 0.0, dx, dy],
            color: style.0.to_string(),
            width: style.1,
            z: 0.0,
            text: None,
        })
    }

    /// The font size of a text shape. Caveat's letters are small for their size (a
    /// lowercase x is two thirds as tall as Open Sans's), so it is scaled up to read as
    /// large as text did before.
    pub fn font_size(&self) -> f64 {
        round((8.0 + self.width * 4.0) * 1.4)
    }
}

/// A z-order above every shape.
pub fn next_z(shapes: &[Shape]) -> f64 {
    shapes.iter().map(|s| s.z).fold(0.0, f64::max) + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip() {
        for k in ShapeKind::ALL {
            assert_eq!(ShapeKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ShapeKind::parse("blob"), None);
    }

    #[test]
    fn dragged_shapes_need_a_real_drag() {
        let style = ("#e03131", 4.0);
        let line = Shape::dragged(ShapeKind::Arrow, (10.0, 10.0), (40.0, 50.0), style).unwrap();
        assert_eq!((line.x, line.y), (10.0, 10.0));
        assert_eq!(line.points, [0.0, 0.0, 30.0, 40.0]);
        assert_eq!((line.color.as_str(), line.width), style);
        // A click is no line; a flat drag is no rectangle (but is a line).
        assert!(Shape::dragged(ShapeKind::Line, (1.0, 1.0), (1.5, 1.0), style).is_none());
        assert!(Shape::dragged(ShapeKind::Rectangle, (0.0, 0.0), (50.0, 1.0), style).is_none());
        assert!(Shape::dragged(ShapeKind::Line, (0.0, 0.0), (50.0, 1.0), style).is_some());
        // Dragging up and left still spans the right box.
        let r = Shape::dragged(ShapeKind::Ellipse, (50.0, 50.0), (10.0, 20.0), style).unwrap();
        let b = r.bounds();
        assert_eq!(
            (b.min_x, b.min_y, b.max_x, b.max_y),
            (8.0, 18.0, 52.0, 52.0)
        );
    }
}
