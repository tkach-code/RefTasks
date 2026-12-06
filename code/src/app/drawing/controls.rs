//! The controls floating over the board: undo and redo, and zoom. They are kept out of
//! the board's own pointer handling, so clicking them never draws.

use leptos::ev::{MouseEvent, PointerEvent, WheelEvent};
use leptos::html::Div;
use leptos::prelude::*;

use crate::app::dom;
use crate::app::icons::{Icon, IconName};
use crate::shared::drawing::{Shape, View, scene_bounds};

/// How much one zoom button press zooms.
const ZOOM_STEP: f64 = 1.25;

/// The view that shows every shape on a board of `frame`'s size.
pub fn fit_view(frame: &NodeRef<Div>, shapes: &[Shape]) -> View {
    let size = dom::size(frame).unwrap_or((800.0, 600.0));
    View::fit(scene_bounds(shapes), size)
}

#[component]
pub fn HistoryControls(
    #[prop(into)] can_undo: Signal<bool>,
    #[prop(into)] can_redo: Signal<bool>,
    /// Undo (`false`) or redo (`true`).
    on_history: Callback<bool>,
) -> impl IntoView {
    view! {
        <div
            class="board-controls history-controls"
            role="group"
            aria-label="History"
            on:pointerdown=|ev: PointerEvent| ev.stop_propagation()
            on:dblclick=|ev: MouseEvent| ev.stop_propagation()
            on:wheel=|ev: WheelEvent| ev.stop_propagation()
        >
            <button
                type="button"
                class="icon-button"
                aria-label="Undo"
                data-tip="Undo your last change (Ctrl+Z)"
                disabled=move || !can_undo.get()
                on:click=move |_| on_history.run(false)
            >
                <Icon name=IconName::Undo />
            </button>
            <button
                type="button"
                class="icon-button"
                aria-label="Redo"
                data-tip="Redo (Ctrl+Shift+Z)"
                disabled=move || !can_redo.get()
                on:click=move |_| on_history.run(true)
            >
                <Icon name=IconName::Redo />
            </button>
        </div>
    }
}

/// Zoom out, the zoom level (click for 100%), zoom in, and Fit. The buttons zoom around
/// the middle of the board.
#[component]
pub fn ViewControls(
    view: RwSignal<View>,
    frame: NodeRef<Div>,
    shapes: RwSignal<Vec<Shape>>,
) -> impl IntoView {
    let middle = move || dom::size(&frame).map_or((0.0, 0.0), |(w, h)| (w / 2.0, h / 2.0));
    let zoom_to = move |scale: f64| view.update(|v| *v = v.zoom_to(scale, middle()));
    let fit = move || view.set(shapes.with_untracked(|list| fit_view(&frame, list)));
    view! {
        <div
            class="board-controls view-controls"
            role="group"
            aria-label="Zoom"
            on:pointerdown=|ev: PointerEvent| ev.stop_propagation()
            on:dblclick=|ev: MouseEvent| ev.stop_propagation()
            on:wheel=|ev: WheelEvent| ev.stop_propagation()
        >
            <button
                type="button"
                class="icon-button"
                aria-label="Zoom out"
                data-tip="Zoom out"
                on:click=move |_| zoom_to(view.get_untracked().scale / ZOOM_STEP)
            >
                <Icon name=IconName::ZoomOut />
            </button>
            <button
                type="button"
                class="zoom-readout"
                data-tip="Back to 100%"
                on:click=move |_| zoom_to(1.0)
            >
                {move || format!("{}%", view.get().percent())}
            </button>
            <button
                type="button"
                class="icon-button"
                aria-label="Zoom in"
                data-tip="Zoom in"
                on:click=move |_| zoom_to(view.get_untracked().scale * ZOOM_STEP)
            >
                <Icon name=IconName::ZoomIn />
            </button>
            <button
                type="button"
                class="icon-button"
                aria-label="Fit"
                data-tip="Fit: zoom and center to show the whole drawing"
                on:click=move |_| fit()
            >
                <Icon name=IconName::Fit />
            </button>
        </div>
    }
}
