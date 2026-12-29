//! Qatlamlar paneli: daraxt, ko'rinish belgilari, shartli belgilar va surib tartiblash.

use std::collections::HashSet;

use leptos::{
    ev::{DragEvent, MouseEvent},
    prelude::*,
};
use wasm_bindgen::JsCast;
use yergis_core::{Capability, CategoryColor, GeometryKind, Layer, LayerPosition};

use super::MapState;
use crate::{
    api,
    icons::Icon,
    shell::layout::{Dialog, Layout, MenuAt, Source},
    state::{App, Node, flatten},
};

/// Surilayotgan qatlam nishonga nisbatan qayerga tushadi.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Before,
    Inside,
    After,
}

#[derive(Clone, Copy)]
struct Dragging {
    layer: RwSignal<Option<i64>>,
    target: RwSignal<Option<(i64, Place)>>,
}

#[component]
pub fn Contents() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    let collapsed = RwSignal::new(HashSet::<i64>::new());
    provide_context(Dragging { layer: RwSignal::new(None), target: RwSignal::new(None) });
    let nodes = Memo::new(move |_| {
        let nodes = app.layers.with(|layers| app.hidden.with(|hidden| flatten(layers, hidden)));
        // Yig'ilgan guruh ichidagilar ro'yxatga chiqmaydi, xaritada esa qoladi.
        let mut hidden_below = None::<usize>;
        nodes
            .into_iter()
            .filter(|node| {
                if hidden_below.is_some_and(|depth| node.depth > depth) {
                    return false;
                }
                let is_closed =
                    node.layer.is_group() && collapsed.with(|closed| closed.contains(&node.layer.id));
                hidden_below = is_closed.then_some(node.depth);
                true
            })
            .collect::<Vec<_>>()
    });
    let show_all = move |_| app.hidden.set(HashSet::new());
    let hide_all = move |_| {
        app.hidden.set(app.layers.with_untracked(|layers| layers.iter().map(|layer| layer.id).collect()));
    };
    view! {
        <div class="panel-tools" role="toolbar" aria-label="Qatlam amallari">
            <Show when=move || app.can(Capability::ManageLayers)>
                <button class="icon" title="Ma'lumot qo'shish" aria-label="Ma'lumot qo'shish"
                    on:click=move |_| layout.dialog.set(Some(Dialog::AddData(Source::File)))>{Icon::Add.view()}</button>
                <button class="icon" title="Guruh qo'shish" aria-label="Guruh qo'shish"
                    on:click=move |_| layout.dialog.set(Some(Dialog::AddData(Source::Group)))>{Icon::Group.view()}</button>
                <button class="icon" title="Xossalar" aria-label="Xossalar" disabled=move || map.active.get().is_none()
                    on:click=move |_| layout.dialog.set(map.active.get_untracked().map(Dialog::Properties))>
                    {Icon::Settings.view()}</button>
            </Show>
            <span class="spacer"></span>
            <button on:click=show_all>"Hammasi"</button>
            <button on:click=hide_all>"Hech biri"</button>
        </div>
        <ul class="tree" role="tree">
            {move || nodes.get().into_iter().map(|node| view! { <Row node collapsed/> }).collect_view()}
            <li class="basemap-row">
                <input type="checkbox" id="basemap" bind:checked=map.basemap_shown/>
                {Icon::Globe.view()} <label class="name" for="basemap">"Asos xarita"</label>
            </li>
        </ul>
        <Show when=move || app.layers.with(Vec::is_empty)>
            <p class="empty">
                {move || if app.can(Capability::ManageLayers) {
                    "Hali qatlam yo'q. Yuqoridagi + tugmasi bilan fayl, jadval yoki rastr qo'shing."
                } else if app.profile.with(Option::is_some) {
                    "Sizga ochiq qatlam yo'q. Administratordan ruxsat so'rang."
                } else {
                    "Hammaga ochiq qatlam yo'q. Boshqa qatlamlarni ko'rish uchun tizimga kiring."
                }}
            </p>
        </Show>
    }
}

/// Qatlam turiga mos belgi, o'z rangida.
fn symbol(layer: &Layer) -> impl IntoView + use<> {
    let shape = match layer.geometry {
        Some(GeometryKind::Point) => "symbol is-point",
        Some(GeometryKind::Line) => "symbol is-line",
        Some(GeometryKind::Polygon | GeometryKind::Mixed) => "symbol",
        None => "symbol is-raster",
    };
    view! { <i class=shape style=format!("--color: {}", layer.style.color)></i> }
}

#[component]
fn Row(node: Node, collapsed: RwSignal<HashSet<i64>>) -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    let dragging: Dragging = expect_context();
    let Node { layer, depth, shown } = node;
    let id = layer.id;
    let is_group = layer.is_group();
    let is_closed = move || collapsed.with(|closed| closed.contains(&id));
    let toggle = |set: RwSignal<HashSet<i64>>, id: i64| {
        set.update(|set| {
            if !set.remove(&id) {
                set.insert(id);
            }
        });
    };
    let open_menu = move |event: MouseEvent| {
        event.prevent_default();
        map.active.set(Some(id));
        layout.menu.set(Some(MenuAt { x: event.client_x(), y: event.client_y(), layer_id: id }));
    };
    let open_properties = move |_| {
        if app.can(Capability::ManageLayers) {
            layout.dialog.set(Some(Dialog::Properties(id)));
        }
    };

    let place = move |event: &DragEvent| {
        let element = event.current_target()?.dyn_into::<web_sys::Element>().ok()?;
        let bounds = element.get_bounding_client_rect();
        let share = (f64::from(event.client_y()) - bounds.top()) / bounds.height();
        Some(match share {
            share if is_group && (0.25..0.75).contains(&share) => Place::Inside,
            share if share < 0.5 => Place::Before,
            _ => Place::After,
        })
    };
    let drag_over = move |event: DragEvent| {
        if dragging.layer.get_untracked().is_some_and(|dragged| dragged != id) {
            event.prevent_default();
            dragging.target.set(place(&event).map(|place| (id, place)));
        }
    };
    let drop = move |event: DragEvent| {
        event.prevent_default();
        let (dragged, place) = (dragging.layer.get_untracked(), place(&event));
        dragging.layer.set(None);
        dragging.target.set(None);
        if let (Some(dragged), Some(place)) = (dragged, place) {
            let positions = app.layers.with_untracked(|layers| reorder(layers, dragged, id, place));
            app.run(async move {
                api::put_unit("/layers/order", &positions).await?;
                app.reload_layers().await
            });
        }
    };
    let is_target = move |place: Place| dragging.target.get() == Some((id, place));

    let categories = layer.style.category.clone().filter(|_| shown).map(|category| {
        let row = |entry: CategoryColor| {
            view! {
                <li><i class="symbol" style=format!("--color: {}", entry.color)></i>{entry.value}</li>
            }
        };
        view! {
            <ul class="categories" style=format!("margin-left: {}px", 44 + depth * 16)>
                {category.colors.into_iter().map(row).collect_view()}
            </ul>
        }
    });
    let marker = if is_group {
        view! {
            <button class="twist" aria-label="Guruhni yig'ish yoki ochish" aria-expanded=move || (!is_closed()).to_string()
                on:click=move |_| toggle(collapsed, id)></button>
        }
        .into_any()
    } else {
        view! { <span class="twist-space"></span> }.into_any()
    };
    view! {
        <li role="treeitem" class:is-active=move || map.active.get() == Some(id) class:is-dimmed=!shown
            class:drop-before=move || is_target(Place::Before) class:drop-inside=move || is_target(Place::Inside)
            class:drop-after=move || is_target(Place::After)
            style=format!("padding-left: {}px", 4 + depth * 16)
            draggable=move || app.can(Capability::ManageLayers).to_string()
            on:dragstart=move |_| dragging.layer.set(Some(id)) on:dragend=move |_| dragging.target.set(None)
            on:dragover=drag_over on:drop=drop on:contextmenu=open_menu>
            {marker}
            <input type="checkbox" aria-label=format!("{} ko'rinishi", layer.title)
                prop:checked=move || app.hidden.with(|hidden| !hidden.contains(&id))
                on:change=move |_| toggle(app.hidden, id)/>
            {if is_group { Icon::Folder.view().into_any() } else { symbol(&layer).into_any() }}
            <button class="name" title=layer.description.clone() on:click=move |_| map.active.set(Some(id))
                on:dblclick=open_properties>{layer.title.clone()}</button>
            <button class="icon more" aria-label=format!("{} menyusi", layer.title) on:click=open_menu>
                {Icon::More.view()}</button>
        </li>
        {categories}
    }
}

/// Surilgandan keyin yangi ota guruhdagi hamma qatlamlarning tartibi.
fn reorder(layers: &[Layer], dragged: i64, target: i64, place: Place) -> Vec<LayerPosition> {
    let parent_id = match place {
        Place::Inside => Some(target),
        Place::Before | Place::After => {
            layers.iter().find(|layer| layer.id == target).and_then(|layer| layer.parent_id)
        }
    };
    let mut siblings: Vec<i64> = layers
        .iter()
        .filter(|layer| layer.parent_id == parent_id && layer.id != dragged)
        .map(|layer| layer.id)
        .collect();
    let index = siblings.iter().position(|id| *id == target).map(|index| match place {
        Place::After => index + 1,
        _ => index,
    });
    siblings.insert(index.unwrap_or(0), dragged);
    (1..).zip(siblings).map(|(sort_order, id)| LayerPosition { id, parent_id, sort_order }).collect()
}
