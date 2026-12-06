//! The whiteboard of a Drawing: an SVG of its shapes, edited live through [`Live`].
//! Tools: select (move, delete, recolor, edit text), pen, line, arrow, rectangle, ellipse,
//! text and eraser; about six colors and three widths; undo and redo of the member's own
//! changes. Each member pans and zooms their own view (never shared): wheel, buttons,
//! Fit, Space+drag or middle-drag, and two fingers on touch.

mod controls;
mod pointer;
mod text_box;
mod tool;
mod toolbar;

use std::fmt::Write as _;

use leptos::ev::{KeyboardEvent, PointerEvent, WheelEvent};
use leptos::html::{Div, Textarea};
use leptos::prelude::*;

use self::controls::{HistoryControls, ViewControls, fit_view};
use self::pointer::{Action, Board, Draft, Drag, Pointer, Press, stroke_shape};
use self::text_box::{TextBox, TextEdit};
use self::tool::{Tool, kind_label};
use self::toolbar::DrawingToolbar;
use super::dom;
use super::live::{Live, LiveSignals};
use crate::shared::drawing::{COLORS, Shape, ShapeKind, TEXT_MAX, View, WIDTHS, next_z, round};

#[component]
pub fn DrawingBoard(
    signals: LiveSignals,
    live: StoredValue<Option<Live>, LocalStorage>,
    /// Zoom and center to show the whole drawing once the board is on screen.
    #[prop(optional)]
    fit_on_open: bool,
) -> impl IntoView {
    let shapes = signals.shapes;
    let tool = RwSignal::new(Tool::Pen);
    let color = RwSignal::new(COLORS[0].1.to_string());
    let width = RwSignal::new(WIDTHS[1].0);
    let pointer = RwSignal::new(Pointer::default());
    let selected = RwSignal::new(None::<String>);
    let editing = RwSignal::new(None::<TextEdit>);
    let edit_text = RwSignal::new(String::new());
    let frame = NodeRef::<Div>::new();
    let text_input = NodeRef::<Textarea>::new();
    // This member's own view, and whether Space is held to pan it.
    let view = RwSignal::new(View::default());
    let space = RwSignal::new(false);
    let call = move |f: &dyn Fn(&Live)| live.with_value(|live| live.as_ref().map(f).unwrap_or(()));
    let editable = move || signals.can_edit.get() && signals.ended.get().is_none();
    let selected_shape = move || {
        let id = selected.get()?;
        shapes.with(|list| list.iter().find(|s| s.id == id).cloned())
    };

    // Leaving edit mode (or losing the shape to someone else's delete) drops the selection.
    // Only write when there is something to drop: `set` notifies even when the value is
    // the same, and this effect reads `selected`, so an unconditional write would rerun it
    // forever and freeze the page of a member who can't edit.
    Effect::new(move |_| {
        let gone = selected.with(|id| {
            id.as_ref()
                .is_some_and(|id| shapes.with(|list| !list.iter().any(|s| &s.id == id)))
        });
        let can = editable();
        if (gone || !can) && selected.with(Option::is_some) {
            selected.set(None);
        }
        let (dragging, drawing) = pointer.with_untracked(|p| (p.drag.is_some(), p.draft.is_some()));
        if ((gone || !can) && dragging) || (!can && drawing) {
            pointer.update(|p| {
                p.drag = None;
                if !can {
                    p.draft = None;
                }
            });
        }
        if !can && editing.with_untracked(Option::is_some) {
            editing.set(None);
        }
    });

    // The text box takes the keyboard as soon as it opens.
    Effect::new(move |_| {
        if editing.with(Option::is_some) {
            request_animation_frame(move || {
                if let Some(input) = text_input.get_untracked() {
                    let _ = input.focus();
                    let end = input.value().encode_utf16().count() as u32;
                    let _ = input.set_selection_range(end, end);
                }
            });
        }
    });

    // The arrow keys: select the next (or previous) shape, bottom to top, wrapping round,
    // with the Select tool so it can then be moved, restyled or deleted.
    let select_next = move |step: isize| {
        let next = shapes.with_untracked(|list| {
            let count = list.len() as isize;
            if count == 0 {
                return None;
            }
            let at = selected.with_untracked(|id| {
                id.as_ref()
                    .and_then(|id| list.iter().position(|s| &s.id == id))
            });
            let index = match at {
                Some(at) => (at as isize + step).rem_euclid(count),
                None if step > 0 => 0,
                None => count - 1,
            };
            Some(list[index as usize].id.clone())
        });
        if let Some(id) = next {
            tool.set(Tool::Select);
            selected.set(Some(id));
        }
    };
    // Said by screen readers when the selection changes.
    let announcement = move || {
        let id = selected.get()?;
        shapes.with(|list| {
            let at = list.iter().position(|s| s.id == id)?;
            Some(format!(
                "{} selected, {} of {}",
                kind_label(list[at].kind),
                at + 1,
                list.len()
            ))
        })
    };

    let delete_selected = move || {
        if let Some(id) = selected.get_untracked() {
            call(&|live| live.remove_shapes(std::slice::from_ref(&id)));
            selected.set(None);
        }
    };

    let open_text = move |shape: Option<&Shape>, at: (f64, f64)| {
        selected.set(None);
        match shape {
            Some(s) => {
                edit_text.set(s.text.clone().unwrap_or_default());
                editing.set(Some(TextEdit {
                    id: Some(s.id.clone()),
                    x: s.x,
                    y: s.y,
                    color: s.color.clone(),
                    width: s.width,
                }));
            }
            None => {
                edit_text.set(String::new());
                editing.set(Some(TextEdit {
                    id: None,
                    x: round(at.0),
                    y: round(at.1),
                    color: color.get_untracked(),
                    width: width.get_untracked(),
                }));
            }
        }
    };

    // Close the text box, keeping what was typed. Empty text removes the shape.
    let commit_text = move || {
        let Some(edit) = editing.get_untracked() else {
            return;
        };
        editing.set(None);
        let text: String = edit_text.get_untracked().chars().take(TEXT_MAX).collect();
        let text = text.trim_end().to_string();
        match edit.id {
            None if !text.trim().is_empty() => {
                let shape = Shape {
                    id: dom::unique_id(),
                    kind: ShapeKind::Text,
                    x: edit.x,
                    y: edit.y,
                    points: Vec::new(),
                    color: edit.color,
                    width: edit.width,
                    z: shapes.with_untracked(|list| next_z(list)),
                    text: Some(text),
                };
                call(&|live| live.add_shape(shape.clone()));
            }
            None => {}
            Some(id) if text.trim().is_empty() => {
                call(&|live| live.remove_shapes(std::slice::from_ref(&id)));
            }
            Some(id) => {
                let unchanged = shapes.with_untracked(|list| {
                    list.iter()
                        .any(|s| s.id == id && s.text.as_deref() == Some(text.as_str()))
                });
                if !unchanged {
                    call(&|live| live.set_text(&id, &text));
                }
            }
        }
    };

    let edit_selected_text = move || {
        if let Some(shape) = selected_shape().filter(|s| s.kind == ShapeKind::Text) {
            open_text(Some(&shape), (shape.x, shape.y));
        }
    };

    // The pointer: DOM events go to the pure `Pointer`, with a snapshot of the board, and
    // what it answers is carried out here. Signals are written only after the shapes are
    // let go of, since adding a shape writes them.
    let step = move |f: &mut dyn FnMut(&mut Pointer, &Board) -> Vec<Action>| {
        let style = color.get_untracked();
        shapes.with_untracked(|list| {
            let board = Board {
                tool: tool.get_untracked(),
                editable: signals.editable(),
                space: space.get_untracked(),
                typing: editing.with_untracked(Option::is_some),
                view: view.get_untracked(),
                shapes: list,
                style: (&style, width.get_untracked()),
                new_id: dom::unique_id,
            };
            pointer
                .try_update_untracked(|p| f(p, &board))
                .unwrap_or_default()
        })
    };
    let carry_out = move |actions: Vec<Action>, ev: &PointerEvent| {
        for action in actions {
            match action {
                Action::PreventDefault => ev.prevent_default(),
                Action::Capture => dom::capture(ev),
                Action::CommitText => commit_text(),
                Action::OpenText { id, at } => {
                    let shape = id.and_then(|id| {
                        shapes.with_untracked(|list| list.iter().find(|s| s.id == id).cloned())
                    });
                    open_text(shape.as_ref(), at);
                }
                Action::Select(id) => selected.set(id),
                Action::SetView(v) => view.set(v),
                Action::Add(shape) => call(&|live| live.add_shape(shape.clone())),
                Action::Remove(ids) => call(&|live| live.remove_shapes(&ids)),
                Action::Move { id, by } => call(&|live| live.move_shape(&id, by.0, by.1)),
            }
        }
    };
    let press = move |ev: &PointerEvent| {
        dom::point(&frame, ev).map(|at| Press {
            id: ev.pointer_id(),
            touch: ev.pointer_type() == "touch",
            button: ev.button(),
            at,
        })
    };

    let on_pointer_down = move |ev: PointerEvent| {
        if dom::in_text_box(&ev) {
            return;
        }
        // The board takes the keyboard, as clicking anything focusable would.
        dom::focus_quietly(&frame);
        let Some(press) = press(&ev) else {
            return;
        };
        let actions = step(&mut |p, board| p.down(press, board));
        pointer.notify();
        carry_out(actions, &ev);
    };
    let on_pointer_move = move |ev: PointerEvent| {
        let Some(press) = press(&ev) else {
            return;
        };
        let mut redraw = false;
        let actions = step(&mut |p, board| {
            let moved = p.moved(press, board);
            redraw = moved.redraw;
            moved.actions
        });
        // Only what is being drawn or dragged follows the pointer.
        if redraw {
            pointer.notify();
        }
        carry_out(actions, &ev);
    };
    // The point doesn't matter when the pointer lifts, only which one it is.
    let lifted = move |ev: &PointerEvent| {
        press(ev).unwrap_or(Press {
            id: ev.pointer_id(),
            touch: ev.pointer_type() == "touch",
            button: ev.button(),
            at: (0.0, 0.0),
        })
    };
    let on_pointer_up = move |ev: PointerEvent| {
        let press = lifted(&ev);
        let actions = step(&mut |p, board| p.up(press, board));
        pointer.notify();
        carry_out(actions, &ev);
    };
    let on_pointer_cancel = move |ev: PointerEvent| {
        let press = lifted(&ev);
        pointer.update(|p| p.cancel(press));
    };

    let on_double_click = move |_| {
        if tool.get_untracked() == Tool::Select && signals.editable() {
            edit_selected_text();
        }
    };

    // Keys reach the board while it or its tools have focus. Ctrl+Z / Ctrl+Shift+Z (or
    // Ctrl+Y) undo and redo; on the board itself, the arrow keys step through the shapes,
    // Delete or Backspace removes the selected one, Escape lets go of it, and holding
    // Space turns dragging into panning. Keys typed into a field are left alone.
    let history = move |redo: bool| {
        if pointer.with_untracked(|p| p.draft.is_none() && p.drag.is_none()) {
            call(&|live| live.history(redo));
        }
    };
    let on_keydown = move |ev: KeyboardEvent| {
        if dom::typing_in_a_field(&ev) || !signals.editable() {
            return;
        }
        let on_board = dom::on_class(&ev, "board-frame");
        if ev.key() == " " && on_board {
            ev.prevent_default();
            if !space.get_untracked() {
                space.set(true);
            }
            return;
        }
        if ev.ctrl_key() || ev.meta_key() {
            let redo = match ev.key().to_ascii_lowercase().as_str() {
                "z" => ev.shift_key(),
                "y" => true,
                _ => return,
            };
            ev.prevent_default();
            history(redo);
            return;
        }
        if !on_board {
            return;
        }
        let step = match ev.key().as_str() {
            "ArrowRight" | "ArrowDown" => Some(1),
            "ArrowLeft" | "ArrowUp" => Some(-1),
            _ => None,
        };
        if let Some(step) = step {
            ev.prevent_default();
            select_next(step);
            return;
        }
        if selected.with_untracked(Option::is_none) {
            return;
        }
        match ev.key().as_str() {
            "Delete" | "Backspace" => {
                ev.prevent_default();
                delete_selected();
            }
            "Escape" => selected.set(None),
            _ => {}
        }
    };
    let on_keyup = move |ev: KeyboardEvent| {
        if ev.key() == " " && space.get_untracked() {
            space.set(false);
        }
    };

    // The wheel zooms around the pointer.
    let on_wheel = move |ev: WheelEvent| {
        let Some(at) = dom::point(&frame, &ev) else {
            return;
        };
        ev.prevent_default();
        let lines = match ev.delta_mode() {
            1 => 16.0,
            2 => 400.0,
            _ => 1.0,
        };
        let factor = (-ev.delta_y() * lines * 0.002).exp();
        view.update(|v| *v = v.zoom_to(v.scale * factor, at));
    };

    if fit_on_open {
        // Reads no signals, so it runs once, after the board is in the page.
        Effect::new(move |_| view.set(shapes.with_untracked(|list| fit_view(&frame, list))));
    }

    // Picking a tool finishes any text; any tool but Select lets go of the selection.
    let pick_tool = move |which: Tool| {
        commit_text();
        tool.set(which);
        if which != Tool::Select {
            selected.set(None);
        }
    };
    // Picking a color or width also restyles the selected shape.
    let pick_color = move |value: &'static str| {
        color.set(value.to_string());
        if let Some(id) = selected.get_untracked() {
            call(&|live| live.restyle_shape(&id, Some(value), None));
        }
    };
    let pick_width = move |value: f64| {
        width.set(value);
        if let Some(id) = selected.get_untracked() {
            call(&|live| live.restyle_shape(&id, None, Some(value)));
        }
    };
    // The picker shows the selected shape's style, or else what the next shape gets.
    let shown_color =
        Signal::derive(move || selected_shape().map_or_else(|| color.get(), |s| s.color));
    let shown_width =
        Signal::derive(move || selected_shape().map_or_else(|| width.get(), |s| s.width));
    let hint = Signal::derive(move || {
        if !signals.synced.get() {
            "Loading the latest version…"
        } else if editing.with(Option::is_some) {
            "Type, then press Escape or click outside to finish."
        } else {
            tool.get().hint()
        }
    });

    // Two layers. The scene holds the saved shapes and is rebuilt only when they change,
    // when the eraser marks another shape, or when a drag or a text edit starts or ends:
    // never per pointer move, which would re-serialize every shape (slow near the shape
    // limit). What moves with the pointer, the shape being drawn and the shape being
    // dragged, is in the draft layer above it.
    let erasing = Memo::new(move |_| {
        pointer.with(|p| match &p.draft {
            Some(Draft::Erase { ids, .. }) => ids.clone(),
            _ => Vec::new(),
        })
    });
    // A shape moves to the draft layer only once it has really moved: taking it out of the
    // scene on a press would remove the element under the pointer, and the browser then
    // sends no click or double-click (double-click edits text).
    let moving_id = Memo::new(move |_| {
        pointer.with(|p| {
            p.drag
                .as_ref()
                .filter(|d| d.by != (0.0, 0.0))
                .map(|d| d.id.clone())
        })
    });
    let editing_id = Memo::new(move |_| editing.with(|e| e.as_ref().and_then(|e| e.id.clone())));
    let panning = Memo::new(move |_| pointer.with(|p| p.pan.is_some()));
    let drawing = Memo::new(move |_| pointer.with(|p| p.draft.is_some()));
    // Shapes the eraser has touched are faded; the shape being dragged is left to the
    // draft layer, and text being edited to the text box.
    let scene = move || {
        let (erasing, moving, hidden) = (erasing.read(), moving_id.read(), editing_id.read());
        shapes.with(|list| {
            let mut out = String::new();
            for s in list {
                if hidden.as_ref() == Some(&s.id) || moving.as_ref() == Some(&s.id) {
                    continue;
                }
                if erasing.contains(&s.id) {
                    let _ = write!(out, r#"<g opacity="0.25">{}</g>"#, s.svg());
                } else {
                    out.push_str(&s.svg());
                }
            }
            out
        })
    };
    let draft_svg = move || {
        if let Some(Drag { id, by, .. }) = pointer.with(|p| p.drag.clone())
            && by != (0.0, 0.0)
        {
            let moved = shapes.with(|list| list.iter().find(|s| s.id == id).cloned());
            return moved.map_or_else(String::new, |mut s| {
                s.x += by.0;
                s.y += by.1;
                s.svg()
            });
        }
        let (c, w) = (color.get(), width.get());
        pointer.with(|p| match &p.draft {
            Some(Draft::Stroke { id, points }) => Shape {
                id: id.clone(),
                ..stroke_shape(points, &c, w)
            }
            .svg(),
            Some(Draft::Drag { id, kind, from, to }) => Shape::dragged(*kind, *from, *to, (&c, w))
                .map_or_else(String::new, |s| {
                    Shape {
                        id: id.clone(),
                        ..s
                    }
                    .svg()
                }),
            _ => String::new(),
        })
    };
    let selection_box = move || {
        let mut shape = selected_shape()?;
        if let Some(Drag { id: moving, by, .. }) = pointer.with(|p| p.drag.clone())
            && moving == shape.id
        {
            shape.x += by.0;
            shape.y += by.1;
        }
        let b = shape.bounds().grow(4.0 / view.get_untracked().scale);
        Some(view! {
            <rect
                class="selection-box"
                x=b.min_x
                y=b.min_y
                width=b.width()
                height=b.height()
            ></rect>
        })
    };
    let text_box = move || {
        let edit = editing.get()?;
        Some(view! {
            <TextBox
                edit
                view
                text=edit_text
                input=text_input
                on_commit=commit_text
            />
        })
    };

    view! {
        <div class="drawing" on:keydown=on_keydown on:keyup=on_keyup>
            <Show when=editable>
                <DrawingToolbar
                    tool
                    shown_color
                    shown_width
                    on_tool=Callback::new(pick_tool)
                    on_color=Callback::new(pick_color)
                    on_width=Callback::new(pick_width)
                    text_selected=Signal::derive(move || {
                        selected_shape().is_some_and(|s| s.kind == ShapeKind::Text)
                    })
                    any_selected=Signal::derive(move || selected.with(Option::is_some))
                    on_edit_text=Callback::new(move |()| edit_selected_text())
                    on_delete=Callback::new(move |()| delete_selected())
                    hint
                />
            </Show>
            {move || {
                signals
                    .notice
                    .get()
                    .map(|message| view! { <p class="field-error" role="alert">{message}</p> })
            }}
            <div
                class="board-frame"
                class:draw=move || {
                    editable() && !matches!(tool.get(), Tool::Select | Tool::Text | Tool::Eraser)
                }
                class:select=move || editable() && tool.get() == Tool::Select
                class:text=move || editable() && tool.get() == Tool::Text
                class:erase=move || editable() && tool.get() == Tool::Eraser
                class:pan=move || space.get() || !editable()
                class:panning=move || panning.get()
                tabindex="0"
                role="group"
                aria-label=move || {
                    if editable() {
                        "Drawing board. Arrow keys select shapes, Delete removes the selected one, hold Space to pan."
                    } else {
                        "Drawing"
                    }
                }
                on:blur=move |_| space.set(false)
                node_ref=frame
                on:pointerdown=on_pointer_down
                on:pointermove=on_pointer_move
                on:pointerup=on_pointer_up
                on:pointercancel=on_pointer_cancel
                on:dblclick=on_double_click
                on:wheel=on_wheel
            >
                <svg class="board" xmlns="http://www.w3.org/2000/svg" role="img" aria-label="Drawing">
                    <g transform=move || view.get().transform()>
                        <g inner_html=scene></g>
                        <g inner_html=draft_svg></g>
                        {selection_box}
                    </g>
                </svg>
                {text_box}
                <span class="visually-hidden" role="status">{announcement}</span>
                <Show when=move || {
                    shapes.with(Vec::is_empty) && !drawing.get()
                        && editing.with(Option::is_none)
                }>
                    <p class="board-empty muted">
                        {move || {
                            if editable() { "Nothing here yet. Pick a tool and draw." } else { "This drawing is empty." }
                        }}
                    </p>
                </Show>
                <Show when=editable>
                    <HistoryControls
                        can_undo=signals.can_undo
                        can_redo=signals.can_redo
                        on_history=Callback::new(history)
                    />
                </Show>
                <ViewControls view frame shapes />
            </div>
        </div>
    }
}
