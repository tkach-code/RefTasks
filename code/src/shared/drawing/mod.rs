mod crdt;
mod geometry;
mod rough;
mod shape;
mod svg;
mod view;

pub use crdt::*;
pub use geometry::*;
pub use shape::*;
pub use svg::*;
pub use view::*;

#[cfg(test)]
mod fixtures {
    use super::*;
    use yrs::{Doc, Transact};

    pub fn stroke(id: &str, x: f64, y: f64, points: &[f64]) -> Shape {
        Shape {
            id: id.into(),
            kind: ShapeKind::Stroke,
            x,
            y,
            points: points.to_vec(),
            color: "#1e1e1e".into(),
            width: 4.0,
            z: 1.0,
            text: None,
        }
    }

    pub fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape {
            kind: ShapeKind::Rectangle,
            points: vec![0.0, 0.0, w, h],
            ..stroke(id, x, y, &[])
        }
    }

    pub fn shapes_of(doc: &Doc) -> Vec<Shape> {
        read_shapes(&shapes_ref(doc), &doc.transact())
    }
}
