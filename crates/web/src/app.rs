use leptos::prelude::*;

use crate::{
    map::MapState,
    shell::{Shell, layout::Layout},
    state,
};

#[component]
pub fn App() -> impl IntoView {
    let app = state::App::provide();
    let layout = Layout::provide();
    let map = MapState::provide(app);
    app.run(app.reload_session());

    // Esc eng ustdagi narsani yopadi: menyu, oyna, so'ng chizish.
    window_event_listener(leptos::ev::keydown, move |event| {
        if event.key() != "Escape" {
            return;
        }
        if map.menu.get_untracked().is_some() {
            map.menu.set(None);
        } else if layout.menu.get_untracked().is_some() {
            layout.menu.set(None);
        } else if app.login_open.get_untracked() {
            app.login_open.set(false);
        } else if layout.dialog.get_untracked().is_some() {
            layout.dialog.set(None);
        } else if map.tool.get_untracked().is_some() {
            map.stop_tool();
        }
    });
    view! { <Shell/> }
}
