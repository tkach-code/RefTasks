//! The box text is typed into on the board.

use leptos::ev::KeyboardEvent;
use leptos::html::Textarea;
use leptos::prelude::*;

use crate::shared::drawing::{Shape, ShapeKind, TEXT_ADVANCE, TEXT_LINE, TEXT_MAX, View};

/// Text being typed: a new text shape, or an existing one (`id`) being edited.
#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub id: Option<String>,
    pub x: f64,
    pub y: f64,
    pub color: String,
    pub width: f64,
}

/// A textarea where the text will be drawn, in the same size and color. Escape or
/// Ctrl+Enter finishes (`on_commit`), as does leaving it; Enter starts a new line.
#[component]
pub fn TextBox(
    edit: TextEdit,
    view: RwSignal<View>,
    text: RwSignal<String>,
    input: NodeRef<Textarea>,
    /// A plain closure, not a `Callback`: the box blurs as it is removed, after a
    /// `Callback` made with it would already be disposed.
    on_commit: impl Fn() + Copy + 'static,
) -> impl IntoView {
    let probe = Shape {
        id: String::new(),
        kind: ShapeKind::Text,
        x: edit.x,
        y: edit.y,
        points: Vec::new(),
        color: edit.color.clone(),
        width: edit.width,
        z: 0.0,
        text: None,
    };
    let style = move || {
        let v = view.get();
        let size = probe.font_size() * v.scale;
        let (left, top) = v.to_screen((edit.x, edit.y));
        let typed = text.get();
        let longest = typed.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
        let lines = typed.split('\n').count().max(1) as f64;
        format!(
            "left: {left}px; top: {}px; font-size: {size}px; color: {}; width: {}px; height: {}px;",
            top + size * 0.24,
            edit.color,
            (longest + 2.0) * size * TEXT_ADVANCE,
            lines * size * TEXT_LINE + 4.0,
        )
    };
    let on_keydown = move |ev: KeyboardEvent| {
        let key = ev.key();
        if key == "Escape" || (key == "Enter" && (ev.ctrl_key() || ev.meta_key())) {
            ev.prevent_default();
            on_commit();
        }
    };
    view! {
        <textarea
            class="board-text"
            node_ref=input
            aria-label="Text"
            maxlength=TEXT_MAX.to_string()
            spellcheck="false"
            // Writing assistants' overlays would cover the board.
            data-gramm="false"
            style=style
            prop:value=text.get_untracked()
            on:input=move |ev| text.set(event_target_value(&ev))
            on:keydown=on_keydown
            on:blur=move |_| on_commit()
        ></textarea>
    }
}
