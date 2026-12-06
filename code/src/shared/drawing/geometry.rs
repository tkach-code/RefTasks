//! Geometry: bounds, hit testing and the eraser.

use super::*;

/// An axis-aligned box in drawing coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl Bounds {
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }

    pub fn union(self, other: Bounds) -> Bounds {
        Bounds {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    pub fn grow(self, by: f64) -> Bounds {
        Bounds {
            min_x: self.min_x - by,
            min_y: self.min_y - by,
            max_x: self.max_x + by,
            max_y: self.max_y + by,
        }
    }

    pub fn contains(&self, px: f64, py: f64) -> bool {
        (self.min_x..=self.max_x).contains(&px) && (self.min_y..=self.max_y).contains(&py)
    }
}

impl Shape {
    /// The lines the shape is drawn with, as polylines in drawing coordinates. Text counts
    /// as the outline of its box.
    pub fn outline(&self) -> Vec<Vec<(f64, f64)>> {
        let points = self.absolute_points();
        let corners = |b: Bounds| {
            vec![
                (b.min_x, b.min_y),
                (b.max_x, b.min_y),
                (b.max_x, b.max_y),
                (b.min_x, b.max_y),
                (b.min_x, b.min_y),
            ]
        };
        match (self.kind, points.as_slice()) {
            (ShapeKind::Stroke, _) => vec![points],
            (ShapeKind::Text, _) => vec![corners(self.bounds())],
            (ShapeKind::Line, [a, b, ..]) => vec![vec![*a, *b]],
            (ShapeKind::Arrow, [a, b, ..]) => {
                let (l, r) = arrow_wings(*a, *b, self.width);
                vec![vec![*a, *b], vec![l, *b, r]]
            }
            (ShapeKind::Rectangle, [a, b, ..]) => vec![corners(Bounds {
                min_x: a.0.min(b.0),
                min_y: a.1.min(b.1),
                max_x: a.0.max(b.0),
                max_y: a.1.max(b.1),
            })],
            (ShapeKind::Ellipse, [a, b, ..]) => {
                let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let (rx, ry) = ((b.0 - a.0).abs() / 2.0, (b.1 - a.1).abs() / 2.0);
                const STEPS: usize = 48;
                vec![
                    (0..=STEPS)
                        .map(|i| {
                            let t = i as f64 / STEPS as f64 * std::f64::consts::TAU;
                            (cx + rx * t.cos(), cy + ry * t.sin())
                        })
                        .collect(),
                ]
            }
            _ => Vec::new(),
        }
    }

    /// Whether an eraser of the given radius, swept from `a` to `b`, touches the lines
    /// of the shape. Unlike [`Shape::hits`], the inside of a rectangle or ellipse doesn't
    /// count, so erasing near a big frame doesn't remove it.
    pub fn touched_by(&self, a: (f64, f64), b: (f64, f64), radius: f64) -> bool {
        let reach = self.width / 2.0 + radius;
        self.outline().iter().any(|line| match line.as_slice() {
            [] => false,
            [only] => segment_distance(*only, a, b) <= reach,
            _ => line
                .windows(2)
                .any(|s| segments_distance((a, b), (s[0], s[1])) <= reach),
        })
    }

    /// The box the shape covers, including half its stroke width.
    pub fn bounds(&self) -> Bounds {
        if self.kind == ShapeKind::Text {
            let size = self.font_size();
            let text = self.text.as_deref().unwrap_or("");
            let lines = text.lines().count().max(1) as f64;
            let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
            return Bounds {
                min_x: self.x,
                min_y: self.y,
                max_x: self.x + (longest * size * TEXT_ADVANCE).max(size * 0.5),
                max_y: self.y + lines * size * TEXT_LINE,
            };
        }
        let points = self.absolute_points();
        let mut bounds = Bounds {
            min_x: self.x,
            min_y: self.y,
            max_x: self.x,
            max_y: self.y,
        };
        for (px, py) in points {
            bounds = bounds.union(Bounds {
                min_x: px,
                min_y: py,
                max_x: px,
                max_y: py,
            });
        }
        bounds.grow(self.width / 2.0)
    }

    /// Whether the point is on the shape, within `tolerance`. Strokes and lines count
    /// near their segments; rectangles, ellipses and text anywhere inside their box.
    pub fn hits(&self, px: f64, py: f64, tolerance: f64) -> bool {
        let reach = self.width / 2.0 + tolerance;
        match self.kind {
            ShapeKind::Stroke | ShapeKind::Line | ShapeKind::Arrow => {
                let points = self.absolute_points();
                match points.as_slice() {
                    [] => false,
                    [only] => distance(*only, (px, py)) <= reach,
                    _ => points
                        .windows(2)
                        .any(|s| segment_distance((px, py), s[0], s[1]) <= reach),
                }
            }
            ShapeKind::Rectangle | ShapeKind::Ellipse | ShapeKind::Text => {
                self.bounds().grow(tolerance).contains(px, py)
            }
        }
    }
}

/// The box around every shape, if there are any.
pub fn scene_bounds(shapes: &[Shape]) -> Option<Bounds> {
    shapes.iter().map(Shape::bounds).reduce(Bounds::union)
}

/// The topmost shape at a point.
pub fn shape_at(shapes: &[Shape], px: f64, py: f64, tolerance: f64) -> Option<&Shape> {
    shapes.iter().rev().find(|s| s.hits(px, py, tolerance))
}

/// The ids of the shapes an eraser swept from `a` to `b` touches.
pub fn erased_by(shapes: &[Shape], a: (f64, f64), b: (f64, f64), radius: f64) -> Vec<String> {
    shapes
        .iter()
        .filter(|s| s.touched_by(a, b, radius))
        .map(|s| s.id.clone())
        .collect()
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return distance(p, a);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    distance(p, (a.0 + t * dx, a.1 + t * dy))
}

/// The shortest distance between two segments.
fn segments_distance(
    (a1, a2): ((f64, f64), (f64, f64)),
    (b1, b2): ((f64, f64), (f64, f64)),
) -> f64 {
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let (d1, d2) = (cross(b1, b2, a1), cross(b1, b2, a2));
    let (d3, d4) = (cross(a1, a2, b1), cross(a1, a2, b2));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return 0.0;
    }
    segment_distance(a1, b1, b2)
        .min(segment_distance(a2, b1, b2))
        .min(segment_distance(b1, a1, a2))
        .min(segment_distance(b2, a1, a2))
}

/// The ends of an arrow head's two wings.
pub(super) fn arrow_wings(
    from: (f64, f64),
    to: (f64, f64),
    width: f64,
) -> ((f64, f64), (f64, f64)) {
    let angle = (to.1 - from.1).atan2(to.0 - from.0);
    let length = (width * 4.0).max(10.0);
    let wing = |turn: f64| {
        let a = angle + std::f64::consts::PI + turn;
        (to.0 + length * a.cos(), to.1 + length * a.sin())
    };
    (wing(0.45), wing(-0.45))
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;

    #[test]
    fn hit_testing_and_bounds() {
        let s = stroke("s", 0.0, 0.0, &[0.0, 0.0, 100.0, 0.0]);
        assert!(s.hits(50.0, 3.0, 2.0));
        assert!(!s.hits(50.0, 10.0, 2.0));
        assert!(!s.hits(120.0, 0.0, 2.0));
        let r = rect("r", 10.0, 10.0, 20.0, 20.0);
        assert!(r.hits(20.0, 20.0, 0.0), "inside counts");
        assert!(!r.hits(40.0, 40.0, 2.0));
        assert_eq!(
            s.bounds(),
            Bounds {
                min_x: -2.0,
                min_y: -2.0,
                max_x: 102.0,
                max_y: 2.0
            }
        );
        let shapes = [s, r];
        assert_eq!(
            shape_at(&shapes, 20.0, 20.0, 2.0).map(|s| s.id.as_str()),
            Some("r")
        );
        assert_eq!(scene_bounds(&shapes).unwrap().max_y, 32.0);
        assert_eq!(scene_bounds(&[]), None);
        assert_eq!(next_z(&shapes), 2.0);
    }

    #[test]
    fn the_eraser_touches_lines_not_insides() {
        let line = stroke("s", 0.0, 0.0, &[0.0, 0.0, 100.0, 0.0]);
        // Crossing the line between two pointer events still counts.
        assert!(line.touched_by((50.0, -30.0), (50.0, 30.0), 1.0));
        assert!(
            line.touched_by((50.0, 6.0), (60.0, 6.0), 4.0),
            "within reach"
        );
        assert!(!line.touched_by((50.0, 10.0), (60.0, 10.0), 4.0));
        let r = rect("r", 0.0, 0.0, 100.0, 100.0);
        assert!(
            !r.touched_by((40.0, 40.0), (60.0, 60.0), 4.0),
            "inside is safe"
        );
        assert!(
            r.touched_by((40.0, 98.0), (60.0, 98.0), 1.0),
            "near an edge"
        );
        let e = Shape {
            kind: ShapeKind::Ellipse,
            ..rect("e", 0.0, 0.0, 100.0, 50.0)
        };
        assert!(!e.touched_by((50.0, 25.0), (51.0, 25.0), 4.0), "the middle");
        assert!(e.touched_by((50.0, 0.0), (50.0, 0.0), 1.0), "the top");
        assert!(!e.touched_by((2.0, 2.0), (2.0, 2.0), 1.0), "the box corner");
        let t = Shape {
            kind: ShapeKind::Text,
            text: Some("Hello".into()),
            ..stroke("t", 0.0, 0.0, &[])
        };
        assert!(t.touched_by((-5.0, 5.0), (5.0, 5.0), 1.0), "text's box");
        let arrow = Shape {
            kind: ShapeKind::Arrow,
            ..rect("a", 0.0, 0.0, 100.0, 0.0)
        };
        // The head reaches back from the tip.
        assert!(arrow.touched_by((90.0, 6.0), (90.0, 6.0), 1.0));
        let shapes = [line, r, e];
        assert_eq!(
            erased_by(&shapes, (-10.0, 0.0), (10.0, 0.0), 2.0),
            ["s", "r"].map(String::from),
            "the ellipse curves away from the corner"
        );
        assert!(erased_by(&shapes, (200.0, 200.0), (300.0, 300.0), 2.0).is_empty());
    }
}
