use leptos::html::Div;
use leptos::prelude::*;

#[component]
pub fn Tooltip() -> impl IntoView {
    let node = NodeRef::<Div>::new();
    #[cfg(feature = "hydrate")]
    Effect::new(move |done: Option<()>| {
        if done.is_none()
            && let Some(tip) = node.get()
        {
            browser::listen(tip);
        }
    });
    view! { <div class="tooltip" role="tooltip" aria-hidden="true" hidden node_ref=node></div> }
}

#[cfg(feature = "hydrate")]
mod browser {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use leptos::ev;
    use leptos::prelude::{TimeoutHandle, set_timeout_with_handle, window, window_event_listener};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    use web_sys::{Element, HtmlDivElement};

    /// How long the pointer rests on a control before its name shows.
    const HOVER_DELAY: Duration = Duration::from_millis(350);
    /// How long a finger presses a control before its name shows.
    const LONG_PRESS: Duration = Duration::from_millis(500);
    /// How long the name stays after the finger lifts.
    const AFTER_TOUCH: Duration = Duration::from_millis(1500);
    /// Space kept between the tooltip and the control, and the window's edges.
    const GAP: f64 = 8.0;

    #[derive(Default)]
    struct State {
        /// The control whose name is showing, or about to.
        target: Option<Element>,
        timer: Option<TimeoutHandle>,
        /// A long press showed the name: the click that follows the finger lifting
        /// must not also press the control.
        swallow_click: Option<Element>,
        /// A finger is down: its long press may open the system menu.
        touching: bool,
    }

    type Shared = Rc<RefCell<State>>;

    fn control_at(target: Option<web_sys::EventTarget>) -> Option<Element> {
        let element = target?.dyn_into::<Element>().ok()?;
        element.closest("[data-tip]").ok().flatten()
    }

    fn cancel_timer(state: &Shared) {
        if let Some(timer) = state.borrow_mut().timer.take() {
            timer.clear();
        }
    }

    fn hide(tip: &HtmlDivElement, state: &Shared) {
        cancel_timer(state);
        state.borrow_mut().target = None;
        tip.set_hidden(true);
    }

    fn show(tip: &HtmlDivElement, control: &Element) {
        let Some(name) = control.get_attribute("data-tip").filter(|n| !n.is_empty()) else {
            return;
        };
        // A control that was removed while the timer ran has nowhere to point to.
        if !control.is_connected() {
            return;
        }
        tip.set_text_content(Some(&name));
        tip.set_hidden(false);
        let window = window();
        let side = window
            .get_computed_style(control)
            .ok()
            .flatten()
            .and_then(|style| style.get_property_value("--tip-side").ok())
            .map(|side| side.trim().to_string())
            .unwrap_or_default();
        let (vw, vh) = (
            window
                .inner_width()
                .ok()
                .and_then(|w| w.as_f64())
                .unwrap_or(0.0),
            window
                .inner_height()
                .ok()
                .and_then(|h| h.as_f64())
                .unwrap_or(0.0),
        );
        let at = control.get_bounding_client_rect();
        let own = tip.get_bounding_client_rect();
        let (w, h) = (own.width(), own.height());
        let centre_x = at.left() + at.width() / 2.0 - w / 2.0;
        let centre_y = at.top() + at.height() / 2.0 - h / 2.0;
        let below = (centre_x, at.bottom() + GAP);
        let above = (centre_x, at.top() - GAP - h);
        let right = (at.right() + GAP, centre_y);
        let left = (at.left() - GAP - w, centre_y);
        let fits = |(x, y): (f64, f64)| x >= 0.0 && y >= 0.0 && x + w <= vw && y + h <= vh;
        let order = match side.as_str() {
            "above" => [above, below, right, left],
            "right" => [right, left, below, above],
            "left" => [left, right, below, above],
            _ => [below, above, right, left],
        };
        let (x, y) = order.into_iter().find(|p| fits(*p)).unwrap_or(order[0]);
        let x = x.clamp(GAP, (vw - w - GAP).max(GAP));
        let y = y.clamp(GAP, (vh - h - GAP).max(GAP));
        let style = tip.style();
        let _ = style.set_property("left", &format!("{x}px"));
        let _ = style.set_property("top", &format!("{y}px"));
    }

    fn show_later(tip: &HtmlDivElement, state: &Shared, control: Element, delay: Duration) {
        cancel_timer(state);
        state.borrow_mut().target = Some(control.clone());
        let (tip, state_in) = (tip.clone(), state.clone());
        let timer = set_timeout_with_handle(
            move || {
                state_in.borrow_mut().timer = None;
                show(&tip, &control);
            },
            delay,
        )
        .ok();
        state.borrow_mut().timer = timer;
    }

    pub fn listen(tip: HtmlDivElement) {
        let state: Shared = Rc::default();

        {
            let (tip, state) = (tip.clone(), state.clone());
            // The handles are dropped on purpose: the tooltip lives as long as the page.
            let _ = window_event_listener(ev::pointerover, move |ev| {
                if ev.pointer_type() == "touch" {
                    return;
                }
                let control = control_at(ev.target());
                if control == state.borrow().target {
                    return;
                }
                hide(&tip, &state);
                if let Some(control) = control {
                    show_later(&tip, &state, control, HOVER_DELAY);
                }
            });
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::pointerout, move |ev| {
                if ev.pointer_type() == "touch" {
                    return;
                }
                let Some(current) = state.borrow().target.clone() else {
                    return;
                };
                let still_inside = ev
                    .related_target()
                    .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                    .is_some_and(|n| current.contains(Some(&n)));
                if !still_inside {
                    hide(&tip, &state);
                }
            });
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::focusin, move |ev| {
                let Some(control) = control_at(ev.target()) else {
                    return;
                };
                if control.matches(":focus-visible").unwrap_or(false) {
                    cancel_timer(&state);
                    state.borrow_mut().target = Some(control.clone());
                    show(&tip, &control);
                }
            });
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::focusout, move |_| hide(&tip, &state));
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::pointerdown, move |ev| {
                hide(&tip, &state);
                state.borrow_mut().touching = ev.pointer_type() == "touch";
                if ev.pointer_type() == "touch"
                    && let Some(control) = control_at(ev.target())
                {
                    show_later(&tip, &state, control, LONG_PRESS);
                }
            });
        }
        let lifted = |tip: HtmlDivElement, state: Shared| {
            move |ev: web_sys::PointerEvent| {
                if ev.pointer_type() != "touch" {
                    return;
                }
                state.borrow_mut().touching = false;
                if tip.hidden() {
                    // A short tap: no name, and the tap presses the control as usual.
                    hide(&tip, &state);
                    return;
                }
                let control = state.borrow().target.clone();
                state.borrow_mut().swallow_click = control;
                let (tip_in, state_in) = (tip.clone(), state.clone());
                cancel_timer(&state);
                let timer =
                    set_timeout_with_handle(move || hide(&tip_in, &state_in), AFTER_TOUCH).ok();
                state.borrow_mut().timer = timer;
            }
        };
        let _ = window_event_listener(ev::pointerup, lifted(tip.clone(), state.clone()));
        let _ = window_event_listener(ev::pointercancel, lifted(tip.clone(), state.clone()));
        {
            // The finger lifting after a long press sends a click; it only showed the
            // name. Caught on the way down, before the control's own handler.
            let state = state.clone();
            let swallow =
                Closure::<dyn Fn(web_sys::MouseEvent)>::new(move |ev: web_sys::MouseEvent| {
                    let Some(control) = state.borrow_mut().swallow_click.take() else {
                        return;
                    };
                    let inside = ev
                        .target()
                        .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                        .is_some_and(|n| control.contains(Some(&n)));
                    if inside {
                        ev.prevent_default();
                        ev.stop_propagation();
                    }
                });
            let _ = window().add_event_listener_with_callback_and_bool(
                "click",
                swallow.as_ref().unchecked_ref(),
                true,
            );
            swallow.forget();
        }
        {
            // A long press would otherwise open the system menu over the name. A mouse's
            // right click keeps its menu (to open a link in a new tab, say).
            let state = state.clone();
            let _ = window_event_listener(ev::contextmenu, move |ev| {
                if state.borrow().touching && control_at(ev.target()).is_some() {
                    ev.prevent_default();
                }
            });
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::keydown, move |ev| {
                if ev.key() == "Escape" {
                    hide(&tip, &state);
                }
            });
        }
        {
            let (tip, state) = (tip.clone(), state.clone());
            let _ = window_event_listener(ev::resize, move |_| hide(&tip, &state));
        }
        // Scrolling anything moves the control away from its name.
        let hide_on_scroll =
            Closure::<dyn Fn(web_sys::Event)>::new(move |_: web_sys::Event| hide(&tip, &state));
        let _ = window().add_event_listener_with_callback_and_bool(
            "scroll",
            hide_on_scroll.as_ref().unchecked_ref(),
            true,
        );
        hide_on_scroll.forget();
    }
}
