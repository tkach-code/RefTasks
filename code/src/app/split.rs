//! The divider between the task list and the open panel on desktop. Members drag it,
//! move it with the arrow keys, or double-click it to reset; this browser remembers it.
//! Phones show one pane at a time and never see it.

use leptos::ev::{KeyboardEvent, MouseEvent, PointerEvent};
use leptos::html::Div;
use leptos::prelude::*;

use super::dom;

/// The list's share of the board's width at first, and after a reset.
pub const DEFAULT_SHARE: f64 = 0.5;
/// The narrowest either side may get, in pixels.
pub const MIN_SIDE: f64 = 280.0;
/// How far one arrow-key press moves the divider, as a share of the width.
const KEY_STEP: f64 = 0.02;
/// Where this browser keeps the share.
const STORAGE_KEY: &str = "task-board.list-share";

/// The list's share, kept so that both sides are at least `MIN_SIDE` wide on a board
/// `width` pixels wide. A board too narrow for both gets an even split.
pub fn clamp_share(share: f64, width: f64) -> f64 {
    if !share.is_finite() || !width.is_finite() || width < 2.0 * MIN_SIDE {
        return DEFAULT_SHARE;
    }
    let min = MIN_SIDE / width;
    share.clamp(min, 1.0 - min)
}

/// A share read back from storage, if it is a sensible number.
pub fn parse_share(stored: &str) -> Option<f64> {
    let share: f64 = stored.trim().parse().ok()?;
    (share.is_finite() && (0.05..=0.95).contains(&share)).then_some(share)
}

/// The divider's state, owned by the board.
#[derive(Clone, Copy)]
pub struct Split {
    /// The list's share of the board's width.
    pub share: RwSignal<f64>,
    /// Whether the divider is being dragged.
    pub dragging: RwSignal<bool>,
}

impl Split {
    /// The share as a CSS custom property for the board's `style`.
    pub fn style(self) -> String {
        format!("--list-share: {:.4}", self.share.get())
    }
}

/// Start at an even split; once in the browser, switch to the share it remembers. The
/// server can't know it, so the first render matches on both sides.
pub fn use_split() -> Split {
    let split = Split {
        share: RwSignal::new(DEFAULT_SHARE),
        dragging: RwSignal::new(false),
    };
    // Reads no signals, so it runs once.
    Effect::new(move |_| {
        if let Some(share) = dom::load(STORAGE_KEY).as_deref().and_then(parse_share) {
            split.share.set(share);
        }
    });
    split
}

#[component]
pub fn Divider(split: Split, board: NodeRef<Div>) -> impl IntoView {
    let Split { share, dragging } = split;
    let width = move || dom::left_and_width(&board).map_or(0.0, |(_, width)| width);
    let save = move || dom::save(STORAGE_KEY, &format!("{:.4}", share.get_untracked()));
    let set = move |value: f64| share.set(clamp_share(value, width()));

    let on_pointer_down = move |ev: PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        ev.prevent_default();
        dom::capture(&ev);
        dragging.set(true);
    };
    let on_pointer_move = move |ev: PointerEvent| {
        if !dragging.get_untracked() {
            return;
        }
        if let Some((left, width)) = dom::left_and_width(&board) {
            share.set(clamp_share((ev.client_x() as f64 - left) / width, width));
        }
    };
    let on_pointer_end = move |_: PointerEvent| {
        if dragging.get_untracked() {
            dragging.set(false);
            save();
        }
    };
    let on_double_click = move |_: MouseEvent| {
        set(DEFAULT_SHARE);
        save();
    };
    let on_key_down = move |ev: KeyboardEvent| {
        let now = share.get_untracked();
        let next = match ev.key().as_str() {
            "ArrowLeft" => now - KEY_STEP,
            "ArrowRight" => now + KEY_STEP,
            "Home" => 0.0,
            "End" => 1.0,
            _ => return,
        };
        ev.prevent_default();
        set(next);
        save();
    };

    view! {
        <div
            class="split-divider"
            class:dragging=move || dragging.get()
            role="separator"
            aria-orientation="vertical"
            aria-label="Resize the task list"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow=move || format!("{:.0}", share.get() * 100.0)
            data-tip="Drag to resize, double-click to reset"
            tabindex="0"
            on:pointerdown=on_pointer_down
            on:pointermove=on_pointer_move
            on:pointerup=on_pointer_end
            on:pointercancel=on_pointer_end
            on:dblclick=on_double_click
            on:keydown=on_key_down
        ></div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_keep_their_minimum_width() {
        assert_eq!(clamp_share(0.5, 1200.0), 0.5);
        assert_eq!(clamp_share(0.3, 1200.0), 0.3);
        // 280 of 1000 pixels is the least either side gets.
        assert_eq!(clamp_share(0.1, 1000.0), 0.28);
        assert_eq!(clamp_share(0.95, 1000.0), 0.72);
        assert_eq!(clamp_share(-3.0, 1000.0), 0.28);
    }

    #[test]
    fn a_board_too_narrow_for_both_sides_splits_evenly() {
        assert_eq!(clamp_share(0.2, 500.0), DEFAULT_SHARE);
        assert_eq!(clamp_share(0.2, 0.0), DEFAULT_SHARE);
        assert_eq!(clamp_share(f64::NAN, 1200.0), DEFAULT_SHARE);
    }

    #[test]
    fn only_sensible_stored_shares_are_used() {
        assert_eq!(parse_share("0.3500"), Some(0.35));
        assert_eq!(parse_share(" 0.7 "), Some(0.7));
        assert_eq!(parse_share("0.99"), None);
        assert_eq!(parse_share("0"), None);
        assert_eq!(parse_share("NaN"), None);
        assert_eq!(parse_share("wide"), None);
        assert_eq!(parse_share(""), None);
    }
}
