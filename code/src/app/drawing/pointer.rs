//! The board's pointer logic, without the DOM: what a press, a move or a lift does with
//! the current tool, as a state machine. The board turns DOM events into [`Press`]es,
//! gives a snapshot of itself as a [`Board`], and carries out the [`Action`]s it gets back.

use super::tool::Tool;
use crate::shared::drawing::{
    POINTS_MAX, Shape, ShapeKind, View, erased_by, next_z, round, shape_at,
};

// Screen pixels; divided by the zoom to get drawing units.
/// How close a click must be to a shape to select it.
const HIT_TOLERANCE: f64 = 6.0;
/// How far around the pointer the eraser reaches.
const ERASER_RADIUS: f64 = 8.0;
/// Pen points closer than this to the previous one are skipped.
const MIN_STEP: f64 = 2.0;

/// What the pointer is drawing while it is down.
#[derive(Debug, Clone, PartialEq)]
pub enum Draft {
    /// A pen stroke: the id it will have, and its absolute points so far.
    Stroke { id: String, points: Vec<f64> },
    /// A line, arrow, rectangle or ellipse being dragged out, with the id it will have.
    Drag {
        id: String,
        kind: ShapeKind,
        from: (f64, f64),
        to: (f64, f64),
    },
    /// The eraser: where it was last, and what it has touched (removed when it lifts).
    Erase { last: (f64, f64), ids: Vec<String> },
}

/// A shape being moved with the select tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    pub id: String,
    pub from: (f64, f64),
    pub by: (f64, f64),
}

/// One pointer event, in screen pixels from the board's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    pub id: i32,
    pub touch: bool,
    /// 0 is the main button, 1 the middle one.
    pub button: i16,
    pub at: (f64, f64),
}

/// The board as the pointer finds it.
pub struct Board<'a> {
    pub tool: Tool,
    /// The member may draw right now.
    pub editable: bool,
    /// Space is held: dragging pans.
    pub space: bool,
    /// The text box is open.
    pub typing: bool,
    pub view: View,
    pub shapes: &'a [Shape],
    /// The color and width new shapes get.
    pub style: (&'a str, f64),
    /// Makes the id a new shape gets. A shape has it from the first press, so its
    /// hand-drawn wobble (seeded by the id) doesn't change when it is let go.
    pub new_id: fn() -> String,
}

impl Board<'_> {
    fn units(&self, pixels: f64) -> f64 {
        pixels / self.view.scale
    }
}

/// What the board should do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Stop the browser's own handling (scrolling, selecting text).
    PreventDefault,
    /// Keep sending this pointer's events to the board.
    Capture,
    /// Finish the text being typed.
    CommitText,
    /// Open the text box on a text shape (`id`), or for new text at `at`.
    OpenText {
        id: Option<String>,
        at: (f64, f64),
    },
    Select(Option<String>),
    SetView(View),
    /// Add a new shape.
    Add(Shape),
    Remove(Vec<String>),
    Move {
        id: String,
        by: (f64, f64),
    },
}

/// The pointer: what it is drawing, dragging or panning, and the fingers that are down.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pointer {
    pub draft: Option<Draft>,
    pub drag: Option<Drag>,
    /// Panning, from this screen point.
    pub pan: Option<(f64, f64)>,
    touches: Vec<(i32, (f64, f64))>,
    /// Two fingers are panning and pinching; nothing else happens until all are up.
    gesture: bool,
}

/// What a move did.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    pub actions: Vec<Action>,
    /// The shape being drawn or dragged changed, so its layer needs drawing again.
    pub redraw: bool,
}

impl Moved {
    fn nothing() -> Self {
        Moved {
            actions: Vec::new(),
            redraw: false,
        }
    }
}

impl Pointer {
    pub fn down(&mut self, press: Press, board: &Board) -> Vec<Action> {
        use Action::*;
        // A second finger turns whatever the first one started into a pan and pinch.
        if press.touch {
            self.touches.retain(|(other, _)| *other != press.id);
            self.touches.push((press.id, press.at));
            if self.touches.len() >= 2 {
                self.gesture = true;
                self.draft = None;
                self.drag = None;
                self.pan = None;
                return vec![PreventDefault, Capture];
            }
        }
        if self.gesture {
            return Vec::new();
        }
        let panning = press.button == 1 || (press.button == 0 && (board.space || !board.editable));
        if panning {
            self.pan = Some(press.at);
            return vec![PreventDefault, CommitText, Capture];
        }
        if press.button != 0 || !board.editable {
            return Vec::new();
        }
        if board.typing {
            // A click outside the text box finishes it, and does nothing else.
            return vec![CommitText];
        }
        let at = board.view.to_drawing(press.at);
        let mut out = vec![PreventDefault];
        if board.tool != Tool::Select {
            out.push(Select(None));
        }
        match board.tool {
            Tool::Pen => {
                self.draft = Some(Draft::Stroke {
                    id: (board.new_id)(),
                    points: vec![at.0, at.1],
                });
            }
            Tool::Line | Tool::Arrow | Tool::Rectangle | Tool::Ellipse => {
                self.draft = board.tool.dragged_kind().map(|kind| Draft::Drag {
                    id: (board.new_id)(),
                    kind,
                    from: at,
                    to: at,
                });
            }
            Tool::Eraser => {
                let ids = erased_by(board.shapes, at, at, board.units(ERASER_RADIUS));
                self.draft = Some(Draft::Erase { last: at, ids });
            }
            Tool::Text => {
                let tolerance = board.units(HIT_TOLERANCE);
                let id = board
                    .shapes
                    .iter()
                    .rev()
                    .find(|s| s.kind == ShapeKind::Text && s.hits(at.0, at.1, tolerance))
                    .map(|s| s.id.clone());
                out.push(OpenText { id, at });
                return out;
            }
            Tool::Select => {
                let hit = shape_at(board.shapes, at.0, at.1, board.units(HIT_TOLERANCE))
                    .map(|s| s.id.clone());
                // Dragging empty space pans.
                if hit.is_none() {
                    self.pan = Some(press.at);
                }
                self.drag = hit.clone().map(|id| Drag {
                    id,
                    from: at,
                    by: (0.0, 0.0),
                });
                out.push(Select(hit));
            }
        }
        out.push(Capture);
        out
    }

    fn first_two(&self) -> Option<((f64, f64), (f64, f64))> {
        (self.touches.len() >= 2).then(|| (self.touches[0].1, self.touches[1].1))
    }

    pub fn moved(&mut self, press: Press, board: &Board) -> Moved {
        if press.touch {
            let before = self.first_two();
            if let Some(touch) = self
                .touches
                .iter_mut()
                .find(|(other, _)| *other == press.id)
            {
                touch.1 = press.at;
            }
            if self.gesture {
                let Some((a, b)) = before.zip(self.first_two()) else {
                    return Moved::nothing();
                };
                let ratio = if spread(a) > 1.0 {
                    spread(b) / spread(a)
                } else {
                    1.0
                };
                let view = board.view.pinch(midpoint(a), midpoint(b), ratio);
                return Moved {
                    actions: vec![Action::SetView(view)],
                    redraw: false,
                };
            }
        }
        if let Some(last) = self.pan {
            self.pan = Some(press.at);
            let view = board.view.pan((press.at.0 - last.0, press.at.1 - last.1));
            return Moved {
                actions: vec![Action::SetView(view)],
                redraw: false,
            };
        }
        let at = board.view.to_drawing(press.at);
        if let Some(drag) = &mut self.drag {
            drag.by = (at.0 - drag.from.0, at.1 - drag.from.1);
            return Moved {
                actions: Vec::new(),
                redraw: true,
            };
        }
        match &mut self.draft {
            None => return Moved::nothing(),
            Some(Draft::Stroke { points, .. }) => {
                let (lx, ly) = (points[points.len() - 2], points[points.len() - 1]);
                if points.len() < POINTS_MAX
                    && (at.0 - lx).hypot(at.1 - ly) >= board.units(MIN_STEP)
                {
                    points.extend([at.0, at.1]);
                }
            }
            Some(Draft::Drag { to, .. }) => *to = at,
            Some(Draft::Erase { last, ids }) => {
                let touched: Vec<String> =
                    erased_by(board.shapes, *last, at, board.units(ERASER_RADIUS))
                        .into_iter()
                        .filter(|id| !ids.contains(id))
                        .collect();
                *last = at;
                ids.extend(touched);
            }
        }
        Moved {
            actions: Vec::new(),
            redraw: true,
        }
    }

    /// A finger or button went up. A two-finger gesture ends only once every finger is
    /// up. True if the lift only ended a gesture or a pan.
    fn lift(&mut self, press: Press) -> bool {
        if press.touch {
            self.touches.retain(|(other, _)| *other != press.id);
        }
        if self.gesture {
            if self.touches.is_empty() {
                self.gesture = false;
            }
            return true;
        }
        self.pan.take().is_some()
    }

    pub fn up(&mut self, press: Press, board: &Board) -> Vec<Action> {
        if self.lift(press) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(finished) = self.draft.take() {
            let (color, width) = board.style;
            let shape = match finished {
                Draft::Stroke { id, points } => Some(Shape {
                    id,
                    ..stroke_shape(&points, color, width)
                }),
                Draft::Drag { id, kind, from, to } => {
                    Shape::dragged(kind, from, to, (color, width)).map(|s| Shape { id, ..s })
                }
                Draft::Erase { ids, .. } => {
                    if !ids.is_empty() {
                        out.push(Action::Remove(ids));
                    }
                    None
                }
            };
            if let Some(shape) = shape {
                out.push(Action::Add(Shape {
                    z: next_z(board.shapes),
                    ..shape
                }));
            }
        }
        if let Some(Drag { id, by, .. }) = self.drag.take()
            && by.0.abs() + by.1.abs() > 0.5
        {
            out.push(Action::Move { id, by });
        }
        out
    }

    /// The browser took the pointer away: drop what it was doing.
    pub fn cancel(&mut self, press: Press) {
        self.lift(press);
        self.draft = None;
        self.drag = None;
    }
}

pub fn midpoint((a, b): ((f64, f64), (f64, f64))) -> (f64, f64) {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

pub fn spread((a, b): ((f64, f64), (f64, f64))) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// A pen stroke from absolute points: the first point becomes the origin.
pub fn stroke_shape(points: &[f64], color: &str, width: f64) -> Shape {
    let (x, y) = (round(points[0]), round(points[1]));
    let relative = points
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|[px, py]| [round(px - x), round(py - y)])
        .collect();
    Shape {
        id: String::new(),
        kind: ShapeKind::Stroke,
        x,
        y,
        points: relative,
        color: color.to_string(),
        width,
        z: 0.0,
        text: None,
    }
}

#[cfg(test)]
mod tests {
    use super::Action::*;
    use super::*;

    const BLACK: &str = "#1e1e1e";

    fn mouse(at: (f64, f64)) -> Press {
        Press {
            id: 1,
            touch: false,
            button: 0,
            at,
        }
    }

    fn finger(id: i32, at: (f64, f64)) -> Press {
        Press {
            id,
            touch: true,
            button: 0,
            at,
        }
    }

    fn board(tool: Tool, shapes: &[Shape]) -> Board<'_> {
        Board {
            tool,
            editable: true,
            space: false,
            typing: false,
            view: View::default(),
            shapes,
            style: (BLACK, 4.0),
            new_id: || "new".into(),
        }
    }

    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64, z: f64) -> Shape {
        Shape {
            id: id.into(),
            kind: ShapeKind::Rectangle,
            x,
            y,
            points: vec![0.0, 0.0, w, h],
            color: BLACK.into(),
            width: 4.0,
            z,
            text: None,
        }
    }

    fn text(id: &str, x: f64, y: f64) -> Shape {
        Shape {
            kind: ShapeKind::Text,
            points: Vec::new(),
            text: Some("Hi".into()),
            ..rect(id, x, y, 0.0, 0.0, 1.0)
        }
    }

    #[test]
    fn the_pen_draws_a_stroke_skipping_tiny_steps() {
        let b = board(Tool::Pen, &[]);
        let mut p = Pointer::default();
        assert_eq!(
            p.down(mouse((10.0, 10.0)), &b),
            [PreventDefault, Select(None), Capture]
        );
        assert!(p.moved(mouse((11.0, 10.0)), &b).redraw);
        p.moved(mouse((20.0, 10.0)), &b);
        p.moved(mouse((20.0, 30.0)), &b);
        assert_eq!(
            p.draft,
            Some(Draft::Stroke {
                id: "new".into(),
                points: vec![10.0, 10.0, 20.0, 10.0, 20.0, 30.0]
            })
        );
        let out = p.up(mouse((20.0, 30.0)), &b);
        let [Add(shape)] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(
            (shape.id.as_str(), shape.kind, shape.x, shape.y),
            ("new", ShapeKind::Stroke, 10.0, 10.0)
        );
        assert_eq!(shape.points, [0.0, 0.0, 10.0, 0.0, 10.0, 20.0]);
        assert_eq!(p, Pointer::default());
    }

    #[test]
    fn a_drag_tool_draws_above_every_shape_and_a_click_draws_nothing() {
        let shapes = [rect("a", 0.0, 0.0, 5.0, 5.0, 7.0)];
        let b = board(Tool::Rectangle, &shapes);
        let mut p = Pointer::default();
        p.down(mouse((100.0, 100.0)), &b);
        p.moved(mouse((150.0, 120.0)), &b);
        let out = p.up(mouse((150.0, 120.0)), &b);
        let [Add(shape)] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(shape.kind, ShapeKind::Rectangle);
        assert_eq!(shape.id, "new", "the id it had while being drawn");
        assert!(shape.z > 7.0);
        p.down(mouse((100.0, 100.0)), &b);
        assert!(
            p.up(mouse((100.0, 100.0)), &b).is_empty(),
            "a click is no drag"
        );
    }

    #[test]
    fn select_moves_a_shape_and_empty_space_pans() {
        let shapes = [rect("a", 0.0, 0.0, 50.0, 50.0, 1.0)];
        let b = board(Tool::Select, &shapes);
        let mut p = Pointer::default();
        assert_eq!(
            p.down(mouse((25.0, 25.0)), &b),
            [PreventDefault, Select(Some("a".into())), Capture]
        );
        assert!(p.moved(mouse((35.0, 20.0)), &b).redraw);
        assert_eq!(
            p.up(mouse((35.0, 20.0)), &b),
            [Move {
                id: "a".into(),
                by: (10.0, -5.0)
            }]
        );
        // Empty space: nothing selected, and dragging pans the view.
        assert_eq!(
            p.down(mouse((200.0, 200.0)), &b),
            [PreventDefault, Select(None), Capture]
        );
        let moved = p.moved(mouse((210.0, 220.0)), &b);
        assert_eq!(moved.actions, [SetView(View::default().pan((10.0, 20.0)))]);
        assert!(!moved.redraw);
        assert!(p.up(mouse((210.0, 220.0)), &b).is_empty());
        assert_eq!(p.pan, None);
    }

    #[test]
    fn the_eraser_removes_what_it_touched_on_lifting() {
        let shapes = [
            rect("a", 0.0, 0.0, 20.0, 20.0, 1.0),
            rect("b", 100.0, 0.0, 20.0, 20.0, 2.0),
        ];
        let b = board(Tool::Eraser, &shapes);
        let mut p = Pointer::default();
        p.down(mouse((0.0, 10.0)), &b);
        p.moved(mouse((50.0, 10.0)), &b);
        p.moved(mouse((101.0, 10.0)), &b);
        assert_eq!(
            p.up(mouse((101.0, 10.0)), &b),
            [Remove(vec!["a".into(), "b".into()])]
        );
        // Over nothing: nothing to remove.
        p.down(mouse((300.0, 300.0)), &b);
        assert!(p.up(mouse((300.0, 300.0)), &b).is_empty());
    }

    #[test]
    fn the_text_tool_opens_text_under_it_or_new_text() {
        let shapes = [text("t", 10.0, 10.0)];
        let b = board(Tool::Text, &shapes);
        let mut p = Pointer::default();
        let out = p.down(mouse((14.0, 18.0)), &b);
        assert_eq!(
            out.last(),
            Some(&OpenText {
                id: Some("t".into()),
                at: (14.0, 18.0)
            })
        );
        let out = p.down(mouse((300.0, 300.0)), &b);
        assert_eq!(
            out.last(),
            Some(&OpenText {
                id: None,
                at: (300.0, 300.0)
            })
        );
        // While typing, a click only finishes the text.
        let typing = Board {
            typing: true,
            ..board(Tool::Pen, &shapes)
        };
        assert_eq!(p.down(mouse((5.0, 5.0)), &typing), [CommitText]);
        assert_eq!(p.draft, None);
    }

    #[test]
    fn space_the_middle_button_and_read_only_boards_pan() {
        let mut p = Pointer::default();
        let pans = [PreventDefault, CommitText, Capture];
        let space = Board {
            space: true,
            ..board(Tool::Pen, &[])
        };
        assert_eq!(p.down(mouse((0.0, 0.0)), &space), pans);
        p.up(mouse((0.0, 0.0)), &space);
        let middle = Press {
            button: 1,
            ..mouse((0.0, 0.0))
        };
        assert_eq!(p.down(middle, &board(Tool::Pen, &[])), pans);
        p.up(middle, &board(Tool::Pen, &[]));
        let read_only = Board {
            editable: false,
            ..board(Tool::Pen, &[])
        };
        assert_eq!(p.down(mouse((0.0, 0.0)), &read_only), pans);
        assert_eq!(p.draft, None);
        // The right button does nothing.
        let mut p = Pointer::default();
        let right = Press {
            button: 2,
            ..mouse((0.0, 0.0))
        };
        assert!(p.down(right, &board(Tool::Pen, &[])).is_empty());
    }

    #[test]
    fn two_fingers_pinch_and_stop_drawing_until_all_lift() {
        let b = board(Tool::Pen, &[]);
        let mut p = Pointer::default();
        p.down(finger(1, (100.0, 100.0)), &b);
        assert!(p.draft.is_some(), "one finger draws");
        assert_eq!(
            p.down(finger(2, (200.0, 100.0)), &b),
            [PreventDefault, Capture]
        );
        assert_eq!(p.draft, None, "a second finger drops the stroke");
        // Fingers twice as far apart, around the same middle: zoom 2x there.
        let moved = p.moved(finger(2, (250.0, 100.0)), &b);
        let moved_too = p.moved(finger(1, (50.0, 100.0)), &b);
        let [SetView(first)] = moved.actions.as_slice() else {
            panic!("{moved:?}")
        };
        let [SetView(second)] = moved_too.actions.as_slice() else {
            panic!("{moved_too:?}")
        };
        let zoom = first.scale * second.scale;
        assert!((zoom - 2.0).abs() < 1e-9, "{zoom}");
        // Lifting one finger ends nothing; the other one doesn't draw.
        assert!(p.up(finger(1, (50.0, 100.0)), &b).is_empty());
        assert!(p.moved(finger(2, (260.0, 100.0)), &b).actions.is_empty());
        assert!(p.up(finger(2, (260.0, 100.0)), &b).is_empty());
        // All up: the next finger draws again.
        p.down(finger(3, (0.0, 0.0)), &b);
        assert!(p.draft.is_some());
    }

    #[test]
    fn cancelling_drops_the_draft() {
        let b = board(Tool::Pen, &[]);
        let mut p = Pointer::default();
        p.down(mouse((0.0, 0.0)), &b);
        p.moved(mouse((10.0, 10.0)), &b);
        p.cancel(mouse((10.0, 10.0)));
        assert_eq!(p, Pointer::default());
        assert!(p.up(mouse((10.0, 10.0)), &b).is_empty());
    }

    #[test]
    fn hovering_redraws_nothing() {
        let b = board(Tool::Pen, &[]);
        let mut p = Pointer::default();
        assert_eq!(p.moved(mouse((5.0, 5.0)), &b), Moved::nothing());
    }

    #[test]
    fn midpoint_and_spread_of_two_fingers() {
        assert_eq!(midpoint(((0.0, 0.0), (10.0, 20.0))), (5.0, 10.0));
        assert_eq!(spread(((0.0, 0.0), (3.0, 4.0))), 5.0);
        assert_eq!(spread(((1.0, 1.0), (1.0, 1.0))), 0.0);
    }

    #[test]
    fn a_stroke_is_stored_relative_to_its_first_point() {
        let s = stroke_shape(&[10.04, 20.06, 15.0, 25.0, 9.0, 20.0], "#e03131", 8.0);
        assert_eq!((s.x, s.y), (10.0, 20.1));
        assert_eq!(s.points, [0.0, 0.0, 5.0, 4.9, -1.0, -0.1]);
        assert_eq!(
            (s.kind, s.color.as_str(), s.width),
            (ShapeKind::Stroke, "#e03131", 8.0)
        );
    }
}
