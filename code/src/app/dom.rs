//! Browser-only helpers, in one place. The server renders the same components but never
//! runs their event handlers, so it gets stand-ins that do nothing.

#[cfg(feature = "hydrate")]
mod browser {
    use leptos::ev::{FocusEvent, KeyboardEvent, MouseEvent, PointerEvent};
    use leptos::html::Div;
    use leptos::prelude::*;
    use wasm_bindgen::JsCast;

    /// The pointer's position in `node`, in screen pixels from its top-left corner.
    pub fn point(node: &NodeRef<Div>, ev: &MouseEvent) -> Option<(f64, f64)> {
        let rect = node.get_untracked()?.get_bounding_client_rect();
        Some((
            ev.client_x() as f64 - rect.left(),
            ev.client_y() as f64 - rect.top(),
        ))
    }

    /// `node`'s size in screen pixels.
    pub fn size(node: &NodeRef<Div>) -> Option<(f64, f64)> {
        let rect = node.get_untracked()?.get_bounding_client_rect();
        Some((rect.width(), rect.height()))
    }

    /// `node`'s left edge and width, in screen pixels.
    pub fn left_and_width(node: &NodeRef<Div>) -> Option<(f64, f64)> {
        let rect = node.get_untracked()?.get_bounding_client_rect();
        Some((rect.left(), rect.width()))
    }

    /// Keep sending the pointer's events to the element handling them while the pointer
    /// is down, even once it leaves it.
    pub fn capture(ev: &PointerEvent) {
        if let Some(target) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = target.set_pointer_capture(ev.pointer_id());
        }
    }

    fn target_tag(target: Option<web_sys::EventTarget>) -> Option<String> {
        target
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .map(|e| e.tag_name())
    }

    /// The pointer went down in a text box, which handles it itself.
    pub fn in_text_box(ev: &PointerEvent) -> bool {
        target_tag(ev.target()).is_some_and(|tag| tag == "TEXTAREA")
    }

    /// The key was pressed while typing in a form field.
    pub fn typing_in_a_field(ev: &KeyboardEvent) -> bool {
        target_tag(ev.target())
            .is_some_and(|tag| matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT"))
    }

    /// The key was pressed with an element of class `class` itself focused.
    pub fn on_class(ev: &KeyboardEvent, class: &str) -> bool {
        ev.target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|e| e.class_list().contains(class))
    }

    /// Give `node` the keyboard without scrolling the page to it.
    pub fn focus_quietly(node: &NodeRef<Div>) {
        if let Some(node) = node.get_untracked() {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = node.focus_with_options(&options);
        }
    }

    /// Focus the `index`th child of `parent`.
    pub fn focus_child(parent: &web_sys::HtmlDivElement, index: usize) {
        if let Some(child) = parent
            .children()
            .item(index as u32)
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = child.focus();
        }
    }

    /// An id no other page will make: time plus randomness.
    pub fn unique_id() -> String {
        format!(
            "{:x}-{:08x}",
            js_sys::Date::now() as u64,
            (js_sys::Math::random() * u32::MAX as f64) as u32
        )
    }

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    /// A value this browser keeps between visits.
    pub fn load(key: &str) -> Option<String> {
        storage()?.get_item(key).ok()?
    }

    pub fn save(key: &str, value: &str) {
        if let Some(storage) = storage() {
            let _ = storage.set_item(key, value);
        }
    }

    /// This site's address, such as `http://localhost:3344`.
    pub fn origin() -> String {
        web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default()
    }

    pub fn reload() {
        if let Some(window) = web_sys::window() {
            let _ = window.location().reload();
        }
    }

    /// Put `text` on the clipboard and say so, or say that it failed.
    pub fn copy(text: String, copied: RwSignal<bool>, failed: RwSignal<bool>) {
        copied.set(false);
        failed.set(false);
        // No clipboard outside a secure context (https or localhost).
        let navigator = web_sys::window().map(|w| w.navigator());
        let Some(navigator) = navigator.filter(|n| {
            js_sys::Reflect::get(n, &"clipboard".into()).is_ok_and(|c| !c.is_undefined())
        }) else {
            failed.set(true);
            return;
        };
        let promise = navigator.clipboard().write_text(&text);
        leptos::task::spawn_local(async move {
            match wasm_bindgen_futures::JsFuture::from(promise).await {
                Ok(_) => copied.set(true),
                Err(_) => failed.set(true),
            }
        });
    }

    /// Select a field's whole text when it gets focus, ready to copy by hand.
    pub fn select_all(ev: &FocusEvent) {
        if let Some(input) = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        {
            input.select();
        }
    }
}

#[cfg(not(feature = "hydrate"))]
mod browser {
    use leptos::ev::{FocusEvent, KeyboardEvent, MouseEvent, PointerEvent};
    use leptos::html::Div;
    use leptos::prelude::*;

    pub fn point(_: &NodeRef<Div>, _: &MouseEvent) -> Option<(f64, f64)> {
        None
    }
    pub fn size(_: &NodeRef<Div>) -> Option<(f64, f64)> {
        None
    }
    pub fn left_and_width(_: &NodeRef<Div>) -> Option<(f64, f64)> {
        None
    }
    pub fn capture(_: &PointerEvent) {}
    pub fn in_text_box(_: &PointerEvent) -> bool {
        false
    }
    pub fn typing_in_a_field(_: &KeyboardEvent) -> bool {
        false
    }
    pub fn on_class(_: &KeyboardEvent, _: &str) -> bool {
        false
    }
    pub fn focus_quietly(_: &NodeRef<Div>) {}
    pub fn focus_child(_: &web_sys::HtmlDivElement, _: usize) {}
    pub fn unique_id() -> String {
        String::new()
    }
    pub fn load(_: &str) -> Option<String> {
        None
    }
    pub fn save(_: &str, _: &str) {}
    pub fn origin() -> String {
        String::new()
    }
    pub fn reload() {}
    pub fn copy(_: String, _: RwSignal<bool>, _: RwSignal<bool>) {}
    pub fn select_all(_: &FocusEvent) {}
}

pub use browser::*;
