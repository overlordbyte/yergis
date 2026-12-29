//! `YerGIS` veb-interfeysi.

mod admin;
mod api;
mod app;
mod bridge;
mod dialogs;
mod icons;
mod login;
mod map;
mod shell;
mod state;
mod ui;

use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
