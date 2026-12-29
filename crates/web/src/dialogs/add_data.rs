//! Ma'lumot qo'shish oynasi: fayl, bazadagi jadval, rastr, bo'sh qatlam yoki guruh.

use leptos::{ev::SubmitEvent, prelude::*};
use web_sys::HtmlInputElement;
use yergis_core::{Field, FieldType, GeometryKind, Layer, NewLayer, RasterFile, SpatialTable};

use super::{Window, section};
use crate::{
    api,
    icons::Icon,
    shell::layout::{Layout, Source},
    state::App,
    ui::{SelectField, TextField, parse_id},
};

const SOURCES: [(Source, Icon, &str); 5] = [
    (Source::File, Icon::File, "Fayl"),
    (Source::Table, Icon::Table, "PostGIS jadvali"),
    (Source::Raster, Icon::Raster, "Rastr"),
    (Source::Empty, Icon::Polygon, "Bo'sh qatlam"),
    (Source::Group, Icon::Group, "Guruh"),
];

#[component]
pub fn AddData(source: Source) -> impl IntoView {
    let current = RwSignal::new(source);
    let sections =
        move || SOURCES.map(|(source, icon, label)| section(current, source, icon, label)).collect_view();
    view! {
        <Window title="Ma'lumot qo'shish" sections>
            {move || match current.get() {
                Source::File => view! { <ImportForm/> }.into_any(),
                Source::Table => view! { <TableForm/> }.into_any(),
                Source::Raster => view! { <RasterForm/> }.into_any(),
                Source::Empty => view! { <EmptyForm/> }.into_any(),
                Source::Group => view! { <GroupForm/> }.into_any(),
            }}
        </Window>
    }
}

async fn finish(app: App, layout: Layout, created: Layer) -> api::Result<()> {
    layout.dialog.set(None);
    app.notify(&format!("«{}» qo'shildi", created.title));
    app.reload_layers().await
}

#[component]
fn ParentField(value: RwSignal<String>) -> impl IntoView {
    let app = App::get();
    view! { <SelectField label="Guruh" value options=Signal::derive(move || app.group_options(None))/> }
}

const EXTENSIONS: [&str; 4] = [".geojson", ".json", ".gpkg", ".zip"];

fn title_from(file_name: &str) -> &str {
    EXTENSIONS.iter().find_map(|extension| file_name.strip_suffix(extension)).unwrap_or(file_name)
}

#[component]
fn ImportForm() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let title = RwSignal::new(String::new());
    let parent = RwSignal::new(String::new());
    let srid = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let input = NodeRef::<leptos::html::Input>::new();
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        let file = input.get_untracked().and_then(|input: HtmlInputElement| input.files()?.get(0));
        app.run(async move {
            let file = file.ok_or("faylni tanlang")?;
            let file_name = file.name();
            let title = title.get_untracked();
            let title = if title.trim().is_empty() { title_from(&file_name) } else { title.trim() };
            let mut path = format!("/layers/import?title={}", api::encode(title));
            for (name, value) in [("parent_id", parent.get_untracked()), ("srid", srid.get_untracked())] {
                if !value.trim().is_empty() {
                    path.push_str(&format!("&{name}={}", api::encode(value.trim())));
                }
            }
            busy.set(true);
            let outcome: api::Result<Vec<Layer>> = api::post_file(&path, file).await;
            busy.set(false);
            let created = outcome?;
            match created.as_slice() {
                [layer] => app.notify(&format!("«{}» qo'shildi", layer.title)),
                layers => app.notify(&format!("{} ta qatlam qo'shildi", layers.len())),
            }
            layout.dialog.set(None);
            app.reload_layers().await
        });
    };
    view! {
        <form on:submit=submit>
            <p class="note">
                "GeoJSON, GeoPackage (.gpkg) yoki Shapefile. Shapefile'ning .shp, .dbf va .prj fayllarini bitta zip'ga joylang."
            </p>
            <div class="grid">
                <label class="field"><span>"Fayl"</span>
                    <input type="file" accept=".geojson,.json,.gpkg,.zip" node_ref=input/></label>
                <TextField label="Nomi (bo'sh bo'lsa, fayl nomi)" value=title/>
                <ParentField value=parent/>
                <TextField label="SRID (bo'sh bo'lsa, fayldan olinadi)" value=srid kind="number"/>
            </div>
            <button type="submit" class="primary" disabled=busy>
                {move || if busy.get() { "Yuklanmoqda…" } else { "Import qilish" }}
            </button>
        </form>
    }
}

async fn load_tables(tables: RwSignal<Option<Vec<SpatialTable>>>) -> api::Result<()> {
    tables.set(Some(api::get("/tables").await?));
    Ok(())
}

#[component]
fn TableForm() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let tables = RwSignal::new(None::<Vec<SpatialTable>>);
    let parent = RwSignal::new(String::new());
    app.run(load_tables(tables));
    let publish = move |table: SpatialTable| {
        app.run(async move {
            let input = NewLayer::Table {
                title: table.table.clone(),
                parent_id: parse_id(&parent.get_untracked()),
                schema: table.schema,
                table: table.table,
                geom_column: table.geom_column,
            };
            finish(app, layout, api::post("/layers", &input).await?).await?;
            load_tables(tables).await
        });
    };
    view! {
        <ParentField value=parent/>
        {move || tables.get().map(|tables| if tables.is_empty() {
            view! { <p class="note">"Nashr qilinmagan geometriyali jadval yo'q."</p> }.into_any()
        } else {
            view! {
                <table>
                    <thead><tr><th>"Jadval"</th><th>"Geometriya"</th><th>"SRID"</th><th></th></tr></thead>
                    <tbody>{tables.into_iter().map(|table| {
                        let action = match table.problem.clone() {
                            Some(problem) => view! { <small>{problem}</small> }.into_any(),
                            None => {
                                let table = table.clone();
                                view! { <button on:click=move |_| publish(table.clone())>"Nashr qilish"</button> }.into_any()
                            }
                        };
                        view! {
                            <tr>
                                <td><code>{format!("{}.{}", table.schema, table.table)}</code></td>
                                <td>{table.geometry_type}</td>
                                <td class="number">{table.srid}</td>
                                <td>{action}</td>
                            </tr>
                        }
                    }).collect_view()}</tbody>
                </table>
            }.into_any()
        })}
    }
}

#[component]
fn RasterForm() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let files = RwSignal::new(None::<Vec<RasterFile>>);
    let parent = RwSignal::new(String::new());
    app.run(async move {
        files.set(Some(api::get("/rasters").await?));
        Ok(())
    });
    let publish = move |file: String| {
        app.run(async move {
            let title = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem).to_owned();
            let input = NewLayer::Raster { title, parent_id: parse_id(&parent.get_untracked()), file };
            finish(app, layout, api::post("/layers", &input).await?).await
        });
    };
    let row = move |file: RasterFile| {
        let action = match file.problem {
            Some(problem) => view! { <small>{problem}</small> }.into_any(),
            None => {
                let name = file.name.clone();
                view! { <button on:click=move |_| publish(name.clone())>"Nashr qilish"</button> }.into_any()
            }
        };
        view! { <tr><td><code>{file.name}</code></td><td>{action}</td></tr> }
    };
    view! {
        <p class="note">
            "Sun'iy yo'ldosh surati yoki ortofoto (GeoTIFF). Faylni serverdagi YERGIS_RASTER_DIR papkasiga joylang."
        </p>
        <ParentField value=parent/>
        {move || files.get().map(|files| if files.is_empty() {
            view! { <p class="note">"Papkada TIFF fayl topilmadi."</p> }.into_any()
        } else {
            view! {
                <table>
                    <thead><tr><th>"Fayl"</th><th></th></tr></thead>
                    <tbody>{files.into_iter().map(row).collect_view()}</tbody>
                </table>
            }.into_any()
        })}
    }
}

#[component]
fn GroupForm() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let title = RwSignal::new(String::new());
    let parent = RwSignal::new(String::new());
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let input = NewLayer::Group {
                title: title.get_untracked(),
                parent_id: parse_id(&parent.get_untracked()),
            };
            let created = api::post("/layers", &input).await?;
            title.set(String::new());
            finish(app, layout, created).await
        });
    };
    view! {
        <form on:submit=submit>
            <div class="grid"><TextField label="Nomi" value=title/> <ParentField value=parent/></div>
            <button type="submit" class="primary">"Guruh yaratish"</button>
        </form>
    }
}

/// Formadagi ustun: nomi va turi.
type ColumnInput = (RwSignal<String>, RwSignal<String>);

#[component]
fn EmptyForm() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let title = RwSignal::new(String::new());
    let parent = RwSignal::new(String::new());
    let geometry = RwSignal::new(GeometryKind::Polygon.as_str().to_owned());
    let new_column = || -> ColumnInput {
        (RwSignal::new(String::new()), RwSignal::new(FieldType::Text.as_str().to_owned()))
    };
    let columns = RwSignal::new(vec![new_column()]);
    let geometries: Vec<_> =
        GeometryKind::ALL.iter().map(|kind| (kind.as_str().to_owned(), kind.label().to_owned())).collect();
    let types: Vec<_> = FieldType::ALL
        .iter()
        .filter(|kind| **kind != FieldType::Other)
        .map(|kind| (kind.as_str().to_owned(), kind.label().to_owned()))
        .collect();
    let types = Signal::stored(types);

    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let fields: api::Result<Vec<Field>> = columns
                .get_untracked()
                .iter()
                .filter(|(name, _)| !name.get_untracked().trim().is_empty())
                .map(|(name, kind)| {
                    Ok(Field {
                        name: name.get_untracked().trim().to_owned(),
                        kind: kind.get_untracked().parse()?,
                    })
                })
                .collect();
            let input = NewLayer::Empty {
                title: title.get_untracked(),
                parent_id: parse_id(&parent.get_untracked()),
                geometry: geometry.get_untracked().parse()?,
                fields: fields?,
            };
            let created = api::post("/layers", &input).await?;
            title.set(String::new());
            columns.set(vec![new_column()]);
            finish(app, layout, created).await
        });
    };
    view! {
        <form on:submit=submit>
            <div class="grid">
                <TextField label="Nomi" value=title/>
                <SelectField label="Geometriya" value=geometry options=Signal::stored(geometries)/>
                <ParentField value=parent/>
            </div>
            <fieldset>
                <legend>"Ustunlar"</legend>
                {move || columns.get().into_iter().map(|(name, kind)| view! {
                    <div class="grid">
                        <TextField label="Ustun nomi" value=name/>
                        <SelectField label="Turi" value=kind options=types/>
                    </div>
                }).collect_view()}
                <button type="button" on:click=move |_| columns.update(|columns| columns.push(new_column()))>
                    "Ustun qo'shish"
                </button>
            </fieldset>
            <button type="submit" class="primary">"Qatlam yaratish"</button>
        </form>
    }
}
