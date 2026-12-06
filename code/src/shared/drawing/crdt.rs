//! The yrs side: shapes stored in a map keyed by shape id, each a nested map.

use std::sync::Arc;

use yrs::types::map::MapPrelim;
use yrs::{Any, Doc, In, Map, MapRef, Out, ReadTxn, TransactionMut};

use super::*;

/// The name of the root map of shapes in a Drawing's yrs document.
const SHAPES: &str = "shapes";

/// The Drawing's root map of shapes.
pub fn shapes_ref(doc: &Doc) -> MapRef {
    doc.get_or_insert_map(SHAPES)
}

fn number(map: &MapRef, txn: &impl ReadTxn, key: &str) -> Option<f64> {
    match map.get(txn, key)? {
        Out::Any(Any::Number(n)) => n.as_f64(),
        _ => None,
    }
}

fn string(map: &MapRef, txn: &impl ReadTxn, key: &str) -> Option<String> {
    match map.get(txn, key)? {
        Out::Any(Any::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

/// Every well-formed shape, bottom first (by z-order, then id). Entries that aren't
/// shapes, or have a number that isn't finite, are skipped. Values outside what a page
/// can make are tamed: a color not in [`COLORS`] becomes [`DEFAULT_COLOR`], a width is
/// clamped to [`WIDTH_RANGE`], text and points are cut to their limits. So nothing a
/// page writes can reach the browser's or the PNG's renderer unchecked.
pub fn read_shapes(shapes: &MapRef, txn: &impl ReadTxn) -> Vec<Shape> {
    let mut list: Vec<Shape> = shapes
        .iter(txn)
        .filter_map(|(id, value)| {
            let Out::YMap(map) = value else { return None };
            let points: Vec<f64> = match map.get(txn, "points") {
                Some(Out::Any(Any::Array(items))) => items
                    .iter()
                    .take(POINTS_MAX)
                    .filter_map(|v| match v {
                        Any::Number(n) => n.as_f64(),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let finite = |v: f64| v.is_finite().then_some(v);
            if !points.iter().all(|p| p.is_finite()) {
                return None;
            }
            let color = string(&map, txn, "color")
                .filter(|c| COLORS.iter().any(|(_, known)| known == c))
                .unwrap_or_else(|| DEFAULT_COLOR.into());
            let width = number(&map, txn, "width")
                .and_then(finite)
                .map_or(2.0, |w| w.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1));
            Some(Shape {
                id: id.to_string(),
                kind: ShapeKind::parse(&string(&map, txn, "kind")?)?,
                x: number(&map, txn, "x").and_then(finite)?,
                y: number(&map, txn, "y").and_then(finite)?,
                points,
                color,
                width,
                z: number(&map, txn, "z").and_then(finite).unwrap_or(0.0),
                text: string(&map, txn, "text").map(|t| t.chars().take(TEXT_MAX).collect()),
            })
        })
        .collect();
    list.sort_by(|a, b| a.z.total_cmp(&b.z).then_with(|| a.id.cmp(&b.id)));
    list
}

/// How many entries the map holds (what the limit counts).
pub fn shape_count(shapes: &MapRef, txn: &impl ReadTxn) -> usize {
    shapes.len(txn) as usize
}

/// Whether every entry keeps to the size limits: [`SHAPE_ID_MAX`], [`POINTS_MAX`],
/// [`TEXT_MAX`] and, all together, [`DRAWING_POINTS_MAX`]. The server refuses an update
/// that breaks one.
pub fn shapes_within_limits(shapes: &MapRef, txn: &impl ReadTxn) -> bool {
    let mut all_points = 0;
    for (id, value) in shapes.iter(txn) {
        if id.len() > SHAPE_ID_MAX {
            return false;
        }
        let Out::YMap(map) = value else { continue };
        if let Some(Out::Any(Any::Array(items))) = map.get(txn, "points") {
            all_points += items.len();
            if items.len() > POINTS_MAX || all_points > DRAWING_POINTS_MAX {
                return false;
            }
        }
        if let Some(Out::Any(Any::String(text))) = map.get(txn, "text")
            && text.chars().count() > TEXT_MAX
        {
            return false;
        }
    }
    true
}

/// Add a shape (or replace one with the same id).
pub fn insert_shape(shapes: &MapRef, txn: &mut TransactionMut, shape: &Shape) {
    let points: Arc<[Any]> = shape.points.iter().map(|&p| Any::from(round(p))).collect();
    let mut fields: Vec<(&str, In)> = vec![
        ("kind", Any::from(shape.kind.as_str()).into()),
        ("x", Any::from(round(shape.x)).into()),
        ("y", Any::from(round(shape.y)).into()),
        ("points", Any::Array(points).into()),
        ("color", Any::from(shape.color.as_str()).into()),
        ("width", Any::from(shape.width).into()),
        ("z", Any::from(shape.z).into()),
    ];
    if let Some(text) = &shape.text {
        fields.push(("text", Any::from(text.as_str()).into()));
    }
    shapes.insert(txn, shape.id.as_str(), MapPrelim::from_iter(fields));
}

/// Move a shape by an offset: only its origin changes. False if it no longer exists.
pub fn move_shape(shapes: &MapRef, txn: &mut TransactionMut, id: &str, dx: f64, dy: f64) -> bool {
    let Some(Out::YMap(map)) = shapes.get(txn, id) else {
        return false;
    };
    let (Some(x), Some(y)) = (number(&map, txn, "x"), number(&map, txn, "y")) else {
        return false;
    };
    map.insert(txn, "x", Any::from(round(x + dx)));
    map.insert(txn, "y", Any::from(round(y + dy)));
    true
}

/// Change a shape's color and/or width. False if it no longer exists.
pub fn restyle_shape(
    shapes: &MapRef,
    txn: &mut TransactionMut,
    id: &str,
    color: Option<&str>,
    width: Option<f64>,
) -> bool {
    let Some(Out::YMap(map)) = shapes.get(txn, id) else {
        return false;
    };
    if let Some(color) = color {
        map.insert(txn, "color", Any::from(color));
    }
    if let Some(width) = width {
        map.insert(txn, "width", Any::from(width));
    }
    true
}

/// Replace a text shape's text. False if it no longer exists.
pub fn set_text(shapes: &MapRef, txn: &mut TransactionMut, id: &str, text: &str) -> bool {
    let Some(Out::YMap(map)) = shapes.get(txn, id) else {
        return false;
    };
    map.insert(txn, "text", Any::from(text));
    true
}

/// Remove a shape. False if it was already gone.
pub fn remove_shape(shapes: &MapRef, txn: &mut TransactionMut, id: &str) -> bool {
    shapes.remove(txn, id).is_some()
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;
    use crate::shared::artifact::{encode, load};
    use yrs::updates::decoder::Decode;
    use yrs::{Transact, Update};

    #[test]
    fn stored_values_no_page_makes_are_tamed_when_read() {
        let doc = Doc::new();
        let map = shapes_ref(&doc);
        {
            let mut txn = doc.transact_mut();
            let odd = Shape {
                color: "url(#x)".into(),
                width: 1e9,
                text: Some("x".repeat(TEXT_MAX + 5)),
                ..rect("odd", 0.0, 0.0, 10.0, 10.0)
            };
            insert_shape(&map, &mut txn, &odd);
            insert_shape(
                &map,
                &mut txn,
                &Shape {
                    width: f64::NAN,
                    ..rect("nan-width", 0.0, 0.0, 1.0, 1.0)
                },
            );
            insert_shape(
                &map,
                &mut txn,
                &Shape {
                    width: 0.0,
                    ..rect("thin", 0.0, 0.0, 1.0, 1.0)
                },
            );
            insert_shape(&map, &mut txn, &rect("far", f64::INFINITY, 0.0, 1.0, 1.0));
            insert_shape(
                &map,
                &mut txn,
                &stroke("bad-point", 0.0, 0.0, &[0.0, f64::NAN]),
            );
        }
        let shapes = shapes_of(&doc);
        let by_id = |id: &str| shapes.iter().find(|s| s.id == id).cloned();

        let odd = by_id("odd").unwrap();
        assert_eq!(odd.color, DEFAULT_COLOR);
        assert_eq!(odd.width, WIDTH_RANGE.1);
        assert_eq!(odd.text.unwrap().chars().count(), TEXT_MAX);
        assert_eq!(by_id("nan-width").unwrap().width, 2.0);
        assert_eq!(by_id("thin").unwrap().width, WIDTH_RANGE.0);
        assert!(
            by_id("far").is_none(),
            "a shape that isn't finite is skipped"
        );
        assert!(by_id("bad-point").is_none());
        // Palette colors are kept.
        assert!(
            COLORS
                .iter()
                .any(|(_, c)| *c == by_id("thin").unwrap().color)
        );
    }

    #[test]
    fn the_limits_cover_every_shape_and_the_whole_drawing() {
        let doc = Doc::new();
        let map = shapes_ref(&doc);
        let within = || shapes_within_limits(&map, &doc.transact());
        let stroke_of = |id: &str, n: usize| stroke(id, 0.0, 0.0, &vec![1.0; n]);

        insert_shape(&map, &mut doc.transact_mut(), &stroke_of("a", POINTS_MAX));
        assert!(within());
        insert_shape(
            &map,
            &mut doc.transact_mut(),
            &stroke_of("a", POINTS_MAX + 2),
        );
        assert!(!within(), "one shape's points");

        // Many shapes, each within its limit, can still be too much together.
        let per_shape = POINTS_MAX;
        let shapes = DRAWING_POINTS_MAX / per_shape;
        {
            let mut txn = doc.transact_mut();
            for i in 0..shapes {
                insert_shape(&map, &mut txn, &stroke_of(&format!("s{i}"), per_shape));
            }
            remove_shape(&map, &mut txn, "a");
        }
        assert!(within(), "exactly at the total");
        insert_shape(&map, &mut doc.transact_mut(), &stroke_of("one-more", 2));
        assert!(!within(), "the whole drawing's points");
    }

    #[test]
    fn shapes_round_trip_through_yrs_in_z_order() {
        let doc = crate::shared::artifact::new_doc();
        let map = shapes_ref(&doc);
        let top = Shape {
            z: 5.0,
            text: Some("Hi".into()),
            kind: ShapeKind::Text,
            ..stroke("b", 1.0, 2.0, &[])
        };
        let bottom = stroke("a", 10.0, 20.0, &[0.0, 0.0, 3.25, 4.0]);
        {
            let mut txn = doc.transact_mut();
            insert_shape(&map, &mut txn, &top);
            insert_shape(&map, &mut txn, &bottom);
        }
        let back = shapes_of(&load(&encode(&doc)).unwrap());
        assert_eq!(
            back,
            vec![
                Shape {
                    points: vec![0.0, 0.0, 3.3, 4.0],
                    ..bottom
                },
                top
            ]
        );
    }

    #[test]
    fn moving_changes_only_the_origin() {
        let doc = crate::shared::artifact::new_doc();
        let map = shapes_ref(&doc);
        let mut txn = doc.transact_mut();
        insert_shape(
            &map,
            &mut txn,
            &stroke("s", 1.0, 1.0, &[0.0, 0.0, 5.0, 5.0]),
        );
        assert!(move_shape(&map, &mut txn, "s", 10.0, -1.0));
        assert!(!move_shape(&map, &mut txn, "gone", 1.0, 1.0));
        let s = &read_shapes(&map, &txn)[0];
        assert_eq!((s.x, s.y), (11.0, 0.0));
        assert_eq!(s.absolute_points(), [(11.0, 0.0), (16.0, 5.0)]);
        assert!(remove_shape(&map, &mut txn, "s"));
        assert!(!remove_shape(&map, &mut txn, "s"));
    }

    #[test]
    fn concurrent_moves_and_adds_converge() {
        let base = crate::shared::artifact::new_doc();
        let map = shapes_ref(&base);
        insert_shape(
            &map,
            &mut base.transact_mut(),
            &rect("r", 0.0, 0.0, 10.0, 10.0),
        );
        let state = encode(&base);
        let (one, two) = (load(&state).unwrap(), load(&state).unwrap());
        // Root types are fetched before a transaction opens: fetching may need one.
        let (map_one, map_two) = (shapes_ref(&one), shapes_ref(&two));
        {
            let mut txn = one.transact_mut();
            move_shape(&map_one, &mut txn, "r", 5.0, 0.0);
            insert_shape(
                &map_one,
                &mut txn,
                &stroke("from-one", 0.0, 0.0, &[0.0, 0.0]),
            );
        }
        {
            let mut txn = two.transact_mut();
            move_shape(&map_two, &mut txn, "r", 0.0, 7.0);
            insert_shape(
                &map_two,
                &mut txn,
                &stroke("from-two", 0.0, 0.0, &[0.0, 0.0]),
            );
        }
        let (a, b) = (encode(&one), encode(&two));
        one.transact_mut()
            .apply_update(Update::decode_v1(&b).unwrap())
            .unwrap();
        two.transact_mut()
            .apply_update(Update::decode_v1(&a).unwrap())
            .unwrap();
        let (s1, s2) = (shapes_of(&one), shapes_of(&two));
        assert_eq!(s1, s2, "both copies agree");
        assert_eq!(s1.len(), 3, "both new shapes survive");
        let r = s1.iter().find(|s| s.id == "r").unwrap();
        assert!(
            matches!((r.x, r.y), (5.0, 0.0) | (0.0, 7.0)),
            "one move wins whole"
        );
    }

    #[test]
    fn restyling_and_retexting() {
        let doc = crate::shared::artifact::new_doc();
        let map = shapes_ref(&doc);
        let mut txn = doc.transact_mut();
        let t = Shape {
            kind: ShapeKind::Text,
            text: Some("Hi".into()),
            ..stroke("t", 0.0, 0.0, &[])
        };
        insert_shape(&map, &mut txn, &t);
        assert!(restyle_shape(&map, &mut txn, "t", Some("#2f9e44"), None));
        assert!(set_text(&map, &mut txn, "t", "Hi\nthere"));
        assert!(!set_text(&map, &mut txn, "gone", "x"));
        let back = &read_shapes(&map, &txn)[0];
        assert_eq!(back.color, "#2f9e44");
        assert_eq!(back.width, 4.0, "the width stays");
        assert_eq!(back.text.as_deref(), Some("Hi\nthere"));
        assert_eq!(back.bounds().height(), 2.0 * back.font_size() * TEXT_LINE);
    }

    #[test]
    fn undo_covers_only_the_members_own_changes() {
        use crate::shared::live::{LOCAL_ORIGIN, REMOTE_ORIGIN};
        use std::collections::HashSet;
        use yrs::Origin;
        use yrs::undo::{Options, UndoManager};

        let doc = crate::shared::artifact::new_doc();
        let map = shapes_ref(&doc);
        let mut undo: UndoManager<()> = UndoManager::with_options(Options {
            tracked_origins: HashSet::from([Origin::from(LOCAL_ORIGIN)]),
            ..Options::default()
        });
        undo.expand_scope(&doc, &map);
        let mine = |change: &dyn Fn(&mut TransactionMut)| {
            change(&mut doc.transact_mut_with(LOCAL_ORIGIN));
        };
        mine(&|t| insert_shape(&map, t, &rect("mine", 0.0, 0.0, 10.0, 10.0)));
        undo.reset();
        // A teammate's shape arrives; then I restyle mine and move it.
        {
            let mut t = doc.transact_mut_with(REMOTE_ORIGIN);
            insert_shape(&map, &mut t, &rect("theirs", 50.0, 0.0, 10.0, 10.0));
        }
        mine(&|t| {
            restyle_shape(&map, t, "mine", Some("#e03131"), Some(8.0));
        });
        undo.reset();
        mine(&|t| {
            move_shape(&map, t, "mine", 5.0, 5.0);
        });
        undo.reset();

        let ids = || -> Vec<String> { shapes_of(&doc).into_iter().map(|s| s.id).collect() };
        let get = |id: &str| shapes_of(&doc).into_iter().find(|s| s.id == id);
        assert!(undo.undo_blocking(), "undo the move");
        assert_eq!(get("mine").map(|s| (s.x, s.y)), Some((0.0, 0.0)));
        assert!(undo.undo_blocking(), "undo the restyle, one step");
        assert_eq!(
            get("mine").map(|s| (s.color, s.width)),
            Some(("#1e1e1e".into(), 4.0))
        );
        assert!(undo.undo_blocking(), "undo adding it");
        assert_eq!(ids(), ["theirs"], "the teammate's shape stays");
        assert!(!undo.undo_blocking(), "nothing of theirs to undo");
        assert!(undo.redo_blocking());
        assert_eq!(ids(), ["mine", "theirs"]);

        // Erasing several shapes at once is one step, and undoing it brings them back.
        undo.reset();
        mine(&|t| {
            remove_shape(&map, t, "mine");
            remove_shape(&map, t, "theirs");
        });
        assert!(ids().is_empty());
        undo.reset();
        assert!(undo.undo_blocking());
        assert_eq!(ids(), ["mine", "theirs"]);
    }
}
