//! Qatlam ustida o'ng tugma bilan ochiladigan menyu.

use leptos::prelude::*;
use yergis_core::Capability;

use super::layout::{Dialog, Layout, MenuAt};
use crate::{icons::Icon, map::MapState, map::table::EXPORTS, state::App};

#[component]
pub fn LayerMenu() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    let close = move || layout.menu.set(None);
    let item = move |icon: Icon, label: &'static str, run: Box<dyn Fn()>| {
        view! {
            <button role="menuitem" on:click=move |_| {
                run();
                close();
            }>{icon.view()} {label}</button>
        }
    };
    move || {
        let MenuAt { x, y, layer_id: id } = layout.menu.get()?;
        let layer = app.layers.with(|layers| layers.iter().find(|layer| layer.id == id).cloned())?;
        let has_table = layer.geometry.is_some();
        let open_table = move || {
            map.active.set(Some(id));
            map.table_open.set(true);
        };
        // Faqat shu qatlam va uning ota guruhlari ko'rinib qoladi.
        let show_alone = move || {
            let layers = app.layers.get_untracked();
            let mut kept = vec![id];
            while let Some(parent) =
                layers.iter().find(|layer| Some(&layer.id) == kept.last()).and_then(|layer| layer.parent_id)
            {
                kept.push(parent);
            }
            app.hidden.set(layers.iter().map(|layer| layer.id).filter(|id| !kept.contains(id)).collect());
        };
        let exports = has_table.then(|| {
            let links = EXPORTS.map(|(format, label)| {
                view! {
                    <a role="menuitem" href=format!("/api/layers/{id}/export?format={format}") download
                        on:click=move |_| close()>{Icon::Download.view()} {label} " qilib yuklash"</a>
                }
            });
            view! { <hr/> {links} }
        });
        Some(view! {
            <div class="menu-backdrop" on:click=move |_| close() on:contextmenu=move |event| {
                event.prevent_default();
                close();
            }></div>
            <div class="context-menu" role="menu" style=format!("left: min({x}px, calc(100vw - 230px)); top: min({y}px, calc(100vh - 330px))")>
                <strong>{layer.title.clone()}</strong>
                {(!layer.is_group()).then(|| item(Icon::ZoomLayer, "Qatlamga o'tish", Box::new(move || map.zoom_to_layer(id))))}
                {has_table.then(|| item(Icon::Table, "Atributlar jadvali", Box::new(open_table)))}
                {item(Icon::Eye, "Faqat shuni ko'rsatish", Box::new(show_alone))}
                {exports}
                {app.can(Capability::ManageLayers).then(|| view! {
                    <hr/>
                    {item(Icon::Settings, "Xossalar…", Box::new(move || layout.dialog.set(Some(Dialog::Properties(id)))))}
                })}
            </div>
        })
    }
}
