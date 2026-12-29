//! O'ng tugma menyulari: qatlam ustida va xaritada.

use leptos::prelude::*;
use wasm_bindgen_futures::JsFuture;
use yergis_core::{Capability, SearchHit};

use super::layout::{Dialog, Layout, MenuAt, Process};
use crate::{api, icons::Icon, map::MapState, map::table::EXPORTS, state::App};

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

#[component]
pub fn MapMenu() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    // `None` – hali so'ralmagan.
    let nearby = RwSignal::new(None::<Vec<SearchHit>>);
    Effect::new(move || {
        map.menu.track();
        nearby.set(None);
    });
    let close = move || map.menu.set(None);
    let found = move || {
        let hits = nearby.get()?;
        if hits.is_empty() {
            return Some(view! { <p class="note">"Yaqin atrofda nomli obyekt yo'q."</p> }.into_any());
        }
        let row = |hit: SearchHit| {
            let open = move |_| {
                map.select(hit.layer_id, hit.feature_id, false);
                close();
            };
            view! { <button role="menuitem" on:click=open><span>{hit.text}<small>{hit.layer_title}</small></span></button> }
        };
        Some(hits.into_iter().take(6).map(row).collect_view().into_any())
    };
    move || {
        let [x, y, longitude, latitude] = map.menu.get()?;
        let coordinates = format!("{latitude:.6}, {longitude:.6}");
        let copy = {
            let text = coordinates.clone();
            move |_| {
                let text = text.clone();
                app.run(async move {
                    // Himoyasiz (HTTP) manzilda yoki ruxsat bo'lmasa nusxalab bo'lmaydi, matnni ko'rsatamiz.
                    let is_copied = window().is_secure_context()
                        && JsFuture::from(window().navigator().clipboard().write_text(&text)).await.is_ok();
                    app.notify(if is_copied { "Koordinata nusxalandi" } else { &text });
                    Ok(())
                });
                close();
            }
        };
        let ask = move |_| {
            app.run(async move {
                let path = format!("/reverse?lon={longitude}&lat={latitude}");
                nearby.set(Some(api::get(&path).await?));
                Ok(())
            });
        };
        let add_stop = move |_| {
            if layout.process.get_untracked() != Some(Process::Route) {
                layout.open_process(Some(Process::Route));
            }
            map.stops.update(|stops| stops.push([longitude, latitude]));
            close();
        };
        Some(view! {
            <div class="menu-backdrop" on:click=move |_| close() on:contextmenu=move |event| {
                event.prevent_default();
                close();
            }></div>
            <div class="context-menu" role="menu" style=format!("left: min({x}px, calc(100vw - 230px)); top: min({y}px, calc(100vh - 340px))")>
                <strong>{coordinates}</strong>
                <button role="menuitem" on:click=copy>{Icon::File.view()} "Koordinatani nusxalash"</button>
                <button role="menuitem" on:click=ask>{Icon::Info.view()} "Bu yerda nima bor?"</button>
                <Show when=move || app.profile.with(Option::is_some)>
                    <button role="menuitem" on:click=add_stop>{Icon::Route.view()} "Marshrutga qo'shish"</button>
                </Show>
                {move || nearby.with(Option::is_some).then(|| view! { <hr/> })}
                {found}
            </div>
        })
    }
}
