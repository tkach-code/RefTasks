//! SVG markup for shapes. The browser's whiteboard and the server's PNG both draw it,
//! so both look the same.

use std::fmt::Write as _;

use super::rough::{self, Rng};
use super::*;

impl Shape {
    /// This shape as SVG markup, in drawing coordinates. Everything but text looks drawn
    /// by hand (see [`rough`](super::rough)), in the shape's own coordinates, moved into
    /// place: moving a shape changes only its `translate`.
    pub fn svg(&self) -> String {
        let mut out = String::new();
        let color = escape(&self.color);
        let mut rng = Rng::new(&self.id);
        let (pairs, _) = self.points.as_chunks::<2>();
        let points: Vec<(f64, f64)> = pairs.iter().map(|[x, y]| (*x, *y)).collect();
        let place = format!(r#"transform="translate({} {})""#, self.x, self.y);
        let mut d = String::new();
        match self.kind {
            ShapeKind::Stroke => {
                rough::pencil(&mut d, &mut rng, &points, self.width);
                if !d.is_empty() {
                    let _ = write!(out, r#"<path d="{d}" fill="{color}" {place}/>"#);
                }
                return out;
            }
            ShapeKind::Line | ShapeKind::Arrow => {
                if let [a, b, ..] = points.as_slice() {
                    rough::line(&mut d, &mut rng, *a, *b, self.width);
                    if self.kind == ShapeKind::Arrow {
                        let (l, r) = arrow_wings(*a, *b, self.width);
                        rough::line(&mut d, &mut rng, *b, l, self.width);
                        rough::line(&mut d, &mut rng, *b, r, self.width);
                    }
                }
            }
            ShapeKind::Rectangle => {
                if let [a, b, ..] = points.as_slice() {
                    rough::rectangle(&mut d, &mut rng, *a, *b, self.width);
                }
            }
            ShapeKind::Ellipse => {
                if let [a, b, ..] = points.as_slice() {
                    rough::ellipse(&mut d, &mut rng, *a, *b, self.width);
                }
            }
            ShapeKind::Text => {
                let size = self.font_size();
                let _ = write!(
                    out,
                    r#"<text x="{}" y="{}" fill="{color}" font-size="{size}" font-family="{TEXT_FONT}, cursive">"#,
                    self.x, self.y
                );
                for line in self.text.as_deref().unwrap_or("").lines() {
                    let _ = write!(
                        out,
                        r#"<tspan x="{}" dy="{}">{}</tspan>"#,
                        self.x,
                        size * TEXT_LINE,
                        escape(line)
                    );
                }
                out.push_str("</text>");
                return out;
            }
        }
        if !d.is_empty() {
            let _ = write!(
                out,
                r#"<path d="{}" fill="none" stroke="{color}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round" {place}/>"#,
                d.trim_end(),
                self.width
            );
        }
        out
    }
}

/// The scene as SVG markup, bottom shape first.
pub fn scene_svg(shapes: &[Shape]) -> String {
    shapes.iter().map(Shape::svg).collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;

    #[test]
    fn svg_escapes_text() {
        let t = Shape {
            kind: ShapeKind::Text,
            text: Some("<b>&\"".into()),
            ..stroke("t", 0.0, 0.0, &[])
        };
        let svg = t.svg();
        assert!(svg.contains("&lt;b&gt;&amp;&quot;"));
        assert!(!svg.contains("<b>"));
        assert!(svg.contains(r#"font-family="Caveat, cursive""#), "{svg}");
    }

    fn every_kind(id: &str, x: f64, y: f64) -> Vec<Shape> {
        let base = rect(id, x, y, 80.0, 50.0);
        let with = |kind| Shape {
            kind,
            ..base.clone()
        };
        vec![
            stroke(id, x, y, &[0.0, 0.0, 10.0, 4.0, 30.0, 12.0, 60.0, 8.0]),
            with(ShapeKind::Line),
            with(ShapeKind::Arrow),
            base.clone(),
            with(ShapeKind::Ellipse),
        ]
    }

    #[test]
    fn a_shape_looks_the_same_every_time_and_unlike_another() {
        for (a, b) in every_kind("one", 10.0, 20.0)
            .iter()
            .zip(every_kind("two", 10.0, 20.0))
        {
            assert_eq!(a.svg(), a.clone().svg());
            assert_ne!(a.svg(), b.svg(), "{:?}", a.kind);
            assert!(!a.svg().contains("NaN"), "{}", a.svg());
        }
    }

    #[test]
    fn moving_a_shape_keeps_its_wobble() {
        for (a, b) in every_kind("one", 10.0, 20.0)
            .iter()
            .zip(every_kind("one", 110.5, -7.0))
        {
            assert_eq!(
                a.svg().replace("translate(10 20)", "translate(110.5 -7)"),
                b.svg(),
            );
        }
    }

    #[test]
    fn shapes_are_rough_paths_and_strokes_are_filled() {
        for s in every_kind("one", 0.0, 0.0) {
            let svg = s.svg();
            assert!(svg.starts_with("<path d=\"M"), "{svg}");
            if s.kind == ShapeKind::Stroke {
                assert!(svg.contains("fill=\"#1e1e1e\""), "{svg}");
            } else {
                assert!(svg.contains("fill=\"none\""), "{svg}");
                assert!(svg.contains(" C"), "curves, not straight lines: {svg}");
            }
        }
    }
}
