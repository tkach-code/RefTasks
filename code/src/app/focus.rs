//! Keyboard focus for dialogs, panels and menus: move it in when one opens, keep it
//! inside a modal, and give it back to whatever opened it on close.
//!
//! Only the browser runs any of this (effects and event handlers never run on the
//! server), so there is no server stand-in: the element types exist in both builds.
//! `focus_while_open` returns at once on the server, so it never creates its
//! thread-local store there.

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// What had focus before something opened, to give focus back when it closes.
#[derive(Clone, Copy)]
struct ReturnFocus(StoredValue<Option<HtmlElement>, LocalStorage>);

impl ReturnFocus {
    fn new() -> Self {
        Self(StoredValue::new_local(None))
    }

    /// Note the focused element, unless one is noted already.
    fn remember(self) {
        if self.0.with_value(Option::is_none) {
            self.0.set_value(focused());
        }
    }

    /// Focus the noted element again, once. One no longer in the page is skipped.
    fn restore(self) {
        if let Some(element) = self.0.try_update_value(Option::take).flatten()
            && element.is_connected()
        {
            let _ = element.focus();
        }
    }
}

/// While `open`, focus `target` whenever it appears in the page (for example after the
/// panel's content changes), having first noted what had focus. When `open` turns
/// false, focus goes back there.
pub fn focus_while_open(
    open: impl Into<Signal<bool>>,
    target: impl Fn() -> Option<HtmlElement> + 'static,
) {
    // Effects never run on the server, so there is nothing to do there. Worse, the
    // thread-local store below would panic when a server render is cleaned up on
    // another worker thread ("Dropped SendWrapper<T> variable from a thread
    // different..."), which left every signed-in page loading forever.
    if cfg!(feature = "ssr") {
        return;
    }
    let open = open.into();
    let back = ReturnFocus::new();
    // Tracks the node refs `target` reads: runs again when the element mounts.
    Effect::new(move |_| {
        if let Some(element) = target() {
            back.remember();
            let _ = element.focus();
        }
    });
    Effect::new(move |was_open: Option<bool>| {
        let is_open = open.get();
        if was_open == Some(true) && !is_open {
            back.restore();
        }
        is_open
    });
}

/// In a modal: Tab from the last control goes to the first, Shift+Tab from the first to
/// the last, so focus never leaves for the page behind.
pub fn keep_tab_inside(ev: &KeyboardEvent, first: Option<HtmlElement>, last: Option<HtmlElement>) {
    if ev.key() != "Tab" {
        return;
    }
    let (Some(first), Some(last)) = (first, last) else {
        return;
    };
    let active = focused();
    let (from, to) = if ev.shift_key() {
        (&first, &last)
    } else {
        (&last, &first)
    };
    if active.as_ref() == Some(from) || active.is_none() {
        ev.prevent_default();
        let _ = to.focus();
    }
}

/// In a menu: the arrow keys move between `items`, wrapping round; Home and End go to
/// the first and last. Other keys are left alone.
pub fn move_between(ev: &KeyboardEvent, items: &[Option<HtmlElement>]) {
    let items: Vec<&HtmlElement> = items.iter().flatten().collect();
    if items.is_empty() {
        return;
    }
    let current = focused().and_then(|active| items.iter().position(|item| **item == active));
    let last = items.len() - 1;
    let next = match (ev.key().as_str(), current) {
        ("ArrowDown", Some(i)) => (i + 1) % items.len(),
        ("ArrowUp", Some(i)) => (i + last) % items.len(),
        ("ArrowDown" | "Home", _) => 0,
        ("ArrowUp" | "End", _) => last,
        _ => return,
    };
    ev.prevent_default();
    let _ = items[next].focus();
}

fn focused() -> Option<HtmlElement> {
    web_sys::window()?
        .document()?
        .active_element()?
        .dyn_into::<HtmlElement>()
        .ok()
}
