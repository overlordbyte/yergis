//! Brauzer: serverdagi ma'lumot manbalari – bazadagi jadvallar va rastr fayllar.

use leptos::prelude::*;
use yergis_core::{Layer, NewLayer, RasterFile, SpatialTable};

use crate::{
    api,
    icons::Icon,
    shell::layout::{Dialog, Layout, Source},
    state::App,
};

#[component]
pub fn Browser() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let tables = RwSignal::new(Vec::<SpatialTable>::new());
    let rasters = RwSignal::new(Vec::<RasterFile>::new());
    let reload = move || {
        app.run(async move {
            tables.set(api::get("/tables").await?);
            rasters.set(api::get("/rasters").await?);
            Ok(())
        });
    };
    // Qatlam qo'shilsa yoki olib tashlansa, bo'sh jadvallar ro'yxati ham o'zgaradi.
    Effect::new(move || {
        app.layers.track();
        reload();
    });
    let publish = move |input: NewLayer| {
        app.run(async move {
            let layer: Layer = api::post("/layers", &input).await?;
            app.notify(&format!("«{}» qo'shildi", layer.title));
            app.reload_layers().await
        });
    };
    let entry = move |icon: Icon, name: String, detail: String, problem: Option<String>, input: NewLayer| {
        let is_blocked = problem.is_some();
        let add = move |_| publish(input.clone());
        view! {
            <li class:is-dimmed=is_blocked title=problem.unwrap_or_default()>
                {icon.view()}<span class="name">{name}<small>{detail}</small></span>
                <button class="icon" aria-label="Xaritaga qo'shish" title="Xaritaga qo'shish" disabled=is_blocked
                    on:click=add>{Icon::Add.view()}</button>
            </li>
        }
    };
    let table_entries = move || {
        let row = |table: SpatialTable| {
            let input = NewLayer::Table {
                title: table.title.clone(),
                parent_id: None,
                schema: table.schema.clone(),
                table: table.table.clone(),
                geom_column: table.geom_column,
            };
            let detail =
                table.problem.clone().unwrap_or_else(|| format!("{}, {}", table.geometry_type, table.srid));
            entry(
                Icon::Table,
                table.title,
                format!("{}.{} – {detail}", table.schema, table.table),
                table.problem,
                input,
            )
        };
        tables.get().into_iter().map(row).collect_view()
    };
    let raster_entries = move || {
        let row = |file: RasterFile| {
            let title = file.name.rsplit_once('.').map_or(file.name.as_str(), |(stem, _)| stem).to_owned();
            let input = NewLayer::Raster { title, parent_id: None, file: file.name.clone() };
            let detail = file.problem.clone().unwrap_or_else(|| "GeoTIFF".into());
            entry(Icon::Raster, file.name, detail, file.problem, input)
        };
        rasters.get().into_iter().map(row).collect_view()
    };
    view! {
        <div class="panel-tools">
            <button on:click=move |_| layout.dialog.set(Some(Dialog::AddData(Source::File)))>
                {Icon::File.view()} "Fayl yuklash"</button>
            <span class="spacer"></span>
            <button on:click=move |_| reload()>"Yangilash"</button>
        </div>
        <div class="browser">
            <details open=true>
                <summary>"PostGIS jadvallari" <small>{move || tables.with(Vec::len)}</small></summary>
                <ul>{table_entries}</ul>
            </details>
            <details open=true>
                <summary>"Rastr fayllar" <small>{move || rasters.with(Vec::len)}</small></summary>
                <ul>{raster_entries}</ul>
            </details>
        </div>
    }
}
