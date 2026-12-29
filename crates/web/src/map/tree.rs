use leptos::prelude::*;
use yergis_core::CategoryColor;

use super::{MapState, search::SearchBox};
use crate::state::{App, Node, flatten};

#[component]
pub fn LayerTree() -> impl IntoView {
    let app = App::get();
    let nodes =
        Memo::new(move |_| app.layers.with(|layers| app.hidden.with(|hidden| flatten(layers, hidden))));
    view! {
        <aside class="sidebar">
            <SearchBox/>
            <h2>"Qatlamlar"</h2>
            <ul class="tree">
                {move || nodes.get().into_iter().map(|node| view! { <TreeRow node/> }).collect_view()}
            </ul>
            <Show when=move || app.layers.with(Vec::is_empty)>
                <p class="empty">
                    {move || if app.profile.with(Option::is_some) {
                        "Sizga ochiq qatlam yo'q. Yangisini «Boshqaruv» bo'limida qo'shish mumkin."
                    } else {
                        "Hammaga ochiq qatlam yo'q. Boshqa qatlamlarni ko'rish uchun tizimga kiring."
                    }}
                </p>
            </Show>
        </aside>
    }
}

#[component]
fn TreeRow(node: Node) -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let Node { layer, depth, shown } = node;
    let categories = layer.style.category.clone().filter(|_| shown).map(|category| {
        let row = |entry: CategoryColor| view! {
            <li><i class="swatch" style=format!("background: {}", entry.color)></i>{entry.value}</li>
        };
        view! { <ul class="categories" style=format!("margin-left: {}px", 32 + depth * 18)>{category.colors.into_iter().map(row).collect_view()}</ul> }
    });
    let id = layer.id;
    let is_group = layer.is_group();
    let toggle = move |_| {
        app.hidden.update(|hidden| {
            if !hidden.remove(&id) {
                hidden.insert(id);
            }
        });
    };
    let open_table = move |_| {
        map.active.set(Some(id));
        map.table_open.set(true);
    };
    let indent = format!("padding-left: {}px", 8 + depth * 18);
    let is_active = move || !is_group && map.active.get() == Some(id);
    view! {
        <li class:is-active=is_active class:is-dimmed=!shown style=indent>
            <input type="checkbox" aria-label=format!("{} ko'rinishi", layer.title)
                prop:checked=move || app.hidden.with(|hidden| !hidden.contains(&id)) on:change=toggle/>
            {if is_group {
                view! { <span class="group">{layer.title.clone()}</span> }.into_any()
            } else {
                view! {
                    <i class="swatch" class:is-raster=layer.is_raster style=format!("background: {}", layer.style.color)></i>
                    <button class="name" title=layer.description.clone()
                        on:click=move |_| map.active.set(Some(id))>{layer.title.clone()}</button>
                    <button class="icon" title="Qatlamga o'tish" aria-label="Qatlamga o'tish"
                        on:click=move |_| map.zoom_to_layer(id)>"⌖"</button>
                    {(!layer.is_raster).then(|| view! {
                        <button class="icon" title="Atributlar jadvali" aria-label="Atributlar jadvali"
                            on:click=open_table>"☰"</button>
                    })}
                }.into_any()
            }}
        </li>
        {categories}
    }
}
