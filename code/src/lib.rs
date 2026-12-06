//! Task Board: a shared task app with passkey sign-in.
//!
//! - `app`: pages and components, compiled for both the server (SSR) and the browser (hydrate).
//! - `shared`: data types used on both sides.
//! - `server`: configuration, database, services and routes; server only.

pub mod app;
pub mod shared;

#[cfg(feature = "ssr")]
pub mod server;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(app::App);
}
