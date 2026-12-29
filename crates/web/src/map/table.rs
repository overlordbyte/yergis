use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{FeatureCollection, Field, LayerSchema};

use super::{MapState, history::DeletedFeatures, object::display};
use crate::{api, icons::Icon, state::App};

const PAGE_SIZE: usize = 100;
pub const EXPORTS: [(&str, &str); 4] =
    [("xlsx", "Excel"), ("shp", "Shapefile"), ("gpkg", "GeoPackage"), ("geojson", "GeoJSON")];

#[component]
pub fn AttributeTable() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let draft = RwSignal::new(String::new());
    let deleted = map.deleted_open;
    let filter = RwSignal::new(String::new());
    let offset = RwSignal::new(0_usize);
    let data = RwSignal::new(None::<(Vec<Field>, FeatureCollection)>);
    let source = Memo::new(move |_| map.active_layer().map(|layer| (layer.id, layer.version)));
    let layer_id = Memo::new(move |_| source.get().map(|(id, _)| id));

    // Boshqa qatlamga o'tilganda eski filtr unga to'g'ri kelmaydi.
    Effect::new(move || {
        layer_id.track();
        draft.set(String::new());
        filter.set(String::new());
        offset.set(0);
    });
    Effect::new(move || {
        let Some((id, _)) = source.get() else { return };
        let (condition, start) = (filter.get(), offset.get());
        app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{id}/schema")).await?;
            let condition_query = api::encode(&condition);
            let path =
                format!("/layers/{id}/features?limit={PAGE_SIZE}&offset={start}&filter={condition_query}");
            let page = api::get(&path).await?;
            // Javob kelguncha boshqa qatlam yoki filtr tanlangan bo'lishi mumkin.
            let current = layer_id.get_untracked() == Some(id)
                && filter.get_untracked() == condition
                && offset.get_untracked() == start;
            if current {
                data.set(Some((schema.fields, page)));
            }
            Ok(())
        });
    });
    let apply = move |event: SubmitEvent| {
        event.prevent_default();
        offset.set(0);
        filter.set(draft.get_untracked());
    };
    let total = move || {
        data.with(|data| data.as_ref().map_or(0, |(_, page)| usize::try_from(page.matched).unwrap_or(0)))
    };
    let range = move || {
        let total = total();
        let start = offset.get();
        if total == 0 {
            "0 ta obyekt".into()
        } else {
            format!("{}–{} / {total}", start + 1, (start + PAGE_SIZE).min(total))
        }
    };

    // `view!` ichidagi `>=` teg oxiri deb o'qiladi, shuning uchun shartlar tashqarida.
    let is_first = move || offset.get() == 0;
    let is_last = move || offset.get() + PAGE_SIZE >= total();
    // Fayl ekrandagi filtr bilan chiqadi, lekin bitta sahifa emas, hammasi.
    let export_url = move |format: &str| {
        let id = layer_id.get().unwrap_or_default();
        format!("/api/layers/{id}/export?format={format}&filter={}", api::encode(&filter.get()))
    };
    let rows = move || data.get().map(|(fields, page)| view! { <Rows fields page layer_id/> });
    view! {
        <section class="attributes">
            <header>
                <h2>{move || map.active_layer().map(|layer| layer.title)}</h2>
                <form on:submit=apply>
                    <input type="search" bind:value=draft aria-label="Filtr"
                        placeholder="Filtr: aholi > 100000 AND nomi LIKE 'A%'"/>
                    <button type="submit">"Filtrlash"</button>
                </form>
                <span class="range">{range}</span>
                <button disabled=is_first
                    on:click=move |_| offset.update(|offset| *offset = offset.saturating_sub(PAGE_SIZE))>"Oldingi"</button>
                <button disabled=is_last
                    on:click=move |_| offset.update(|offset| *offset += PAGE_SIZE)>"Keyingi"</button>
                <details class="menu">
                    <summary>"Yuklab olish"</summary>
                    <div>{EXPORTS.map(|(format, label)| view! {
                        <a href=move || export_url(format) download>{label}</a>
                    })}</div>
                </details>
                <Show when=move || map.active_layer().is_some_and(|layer| layer.can_edit)>
                    <button aria-pressed=move || deleted.get().to_string()
                        on:click=move |_| deleted.update(|deleted| *deleted = !*deleted)>"O'chirilganlar"</button>
                </Show>
                <button class="icon" aria-label="Jadvalni yopish" on:click=move |_| map.table_open.set(false)>{Icon::Close.view()}</button>
            </header>
            <div class="scroll">
                {move || match layer_id.get().filter(|_| deleted.get()) {
                    Some(layer_id) => view! { <DeletedFeatures layer_id/> }.into_any(),
                    None => rows().into_any(),
                }}
            </div>
        </section>
    }
}

#[component]
fn Rows(fields: Vec<Field>, page: FeatureCollection, layer_id: Memo<Option<i64>>) -> impl IntoView {
    let map: MapState = expect_context();
    let head = fields.iter().map(|field| view! { <th scope="col">{field.name.clone()}</th> }).collect_view();
    let rows = page
        .features
        .into_iter()
        .filter_map(|feature| {
            let id = feature.id?;
            let cells = fields
                .iter()
                .map(|field| {
                    view! { <td class:number=field.kind.is_numeric()>{display(feature.properties.get(&field.name))}</td> }
                })
                .collect_view();
            let open = move |_| {
                if let Some(layer_id) = layer_id.get_untracked() {
                    map.select(layer_id, id, true);
                }
            };
            let is_selected = move || map.selection.with(|selection| selection.as_ref().is_some_and(|s| s.id == Some(id)));
            Some(view! {
                <tr class:is-active=is_selected>
                    <th scope="row"><button title="Xaritada ko'rsatish" on:click=open>{id}</button></th>
                    {cells}
                </tr>
            })
        })
        .collect_view();
    view! { <table><thead><tr><th scope="col">"№"</th>{head}</tr></thead><tbody>{rows}</tbody></table> }
}
