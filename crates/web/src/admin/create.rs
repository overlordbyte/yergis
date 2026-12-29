//! Yangi qatlam: fayldan, bazadagi jadvaldan, bo'sh jadval, guruh yoki tahlil natijasi.

use leptos::{ev::SubmitEvent, prelude::*};
use web_sys::HtmlInputElement;
use yergis_core::{
    AnalysisRequest, Field, FieldType, GeometryKind, Layer, NewLayer, Operation, RasterFile, SpatialTable,
};

use super::group_options;
use crate::{
    api,
    state::App,
    ui::{SelectField, TextField, parse_id},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Import,
    Table,
    Raster,
    Empty,
    Group,
    Analysis,
}

const METHODS: [(Method, &str); 6] = [
    (Method::Import, "Fayldan"),
    (Method::Table, "Bazadagi jadval"),
    (Method::Raster, "Rastr"),
    (Method::Empty, "Bo'sh qatlam"),
    (Method::Group, "Guruh"),
    (Method::Analysis, "Tahlil"),
];

#[component]
pub fn CreatePanel() -> impl IntoView {
    let method = RwSignal::new(Method::Import);
    let tabs = METHODS.map(|(item, label)| {
        view! {
            <button type="button" aria-pressed=move || (method.get() == item).to_string()
                on:click=move |_| method.set(item)>{label}</button>
        }
    });
    view! {
        <section class="card">
            <h2>"Yangi qatlam qo'shish"</h2>
            <div class="segments">{tabs.into_iter().collect_view()}</div>
            {move || match method.get() {
                Method::Import => view! { <ImportForm/> }.into_any(),
                Method::Table => view! { <TableForm/> }.into_any(),
                Method::Raster => view! { <RasterForm/> }.into_any(),
                Method::Empty => view! { <EmptyForm/> }.into_any(),
                Method::Group => view! { <GroupForm/> }.into_any(),
                Method::Analysis => view! { <AnalysisForm/> }.into_any(),
            }}
        </section>
    }
}

async fn finish(app: App, created: Layer) -> api::Result<()> {
    app.notify(&format!("«{}» qo'shildi", created.title));
    app.reload_layers().await
}

#[component]
fn ParentField(value: RwSignal<String>) -> impl IntoView {
    let app = App::get();
    view! { <SelectField label="Guruh" value options=Signal::derive(move || group_options(app, None))/> }
}

const EXTENSIONS: [&str; 4] = [".geojson", ".json", ".gpkg", ".zip"];

fn title_from(file_name: &str) -> &str {
    EXTENSIONS.iter().find_map(|extension| file_name.strip_suffix(extension)).unwrap_or(file_name)
}

#[component]
fn ImportForm() -> impl IntoView {
    let app = App::get();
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
            finish(app, api::post("/layers", &input).await?).await?;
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
            finish(app, api::post("/layers", &input).await?).await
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
            finish(app, created).await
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
            finish(app, created).await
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

const OPERATIONS: [(&str, &str); 5] = [
    ("buffer", "Bufer (atrofidagi hudud)"),
    ("intersection", "Kesishma (boshqa qatlam bilan)"),
    ("dissolve", "Birlashtirish (hamma poligonlar)"),
    ("centroid", "Markaz nuqtalar"),
    ("convex_hull", "Qavariq qobiq"),
];

#[component]
fn AnalysisForm() -> impl IntoView {
    let app = App::get();
    let title = RwSignal::new(String::new());
    let layer = RwSignal::new(String::new());
    let other = RwSignal::new(String::new());
    let meters = RwSignal::new("500".to_owned());
    let operation = RwSignal::new(OPERATIONS[0].0.to_owned());
    let busy = RwSignal::new(false);
    let layers = Signal::derive(move || {
        let mut options = vec![(String::new(), "Tanlang".to_owned())];
        app.layers.with(|layers| {
            let vectors = layers.iter().filter(|layer| layer.geometry.is_some());
            options.extend(vectors.map(|layer| (layer.id.to_string(), layer.title.clone())));
        });
        options
    });
    let operations: Vec<_> =
        OPERATIONS.iter().map(|(key, text)| ((*key).to_owned(), (*text).to_owned())).collect();

    let request = move || -> api::Result<AnalysisRequest> {
        let operation = match operation.get_untracked().as_str() {
            "buffer" => Operation::Buffer {
                meters: meters.get_untracked().parse().map_err(|_| "masofani son bilan kiriting")?,
            },
            "intersection" => Operation::Intersection {
                with: parse_id(&other.get_untracked()).ok_or("ikkinchi qatlamni tanlang")?,
            },
            "dissolve" => Operation::Dissolve,
            "centroid" => Operation::Centroid,
            _ => Operation::ConvexHull,
        };
        let layer_id = parse_id(&layer.get_untracked()).ok_or("qatlamni tanlang")?;
        Ok(AnalysisRequest { layer_id, title: title.get_untracked(), operation })
    };
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let request = request()?;
            busy.set(true);
            let outcome = api::post("/analysis", &request).await;
            busy.set(false);
            finish(app, outcome?).await
        });
    };
    view! {
        <form on:submit=submit>
            <p class="note">"Natija yangi qatlam bo'ladi, manba o'zgarmaydi."</p>
            <div class="grid">
                <SelectField label="Amal" value=operation options=Signal::stored(operations)/>
                <SelectField label="Qatlam" value=layer options=layers/>
                <Show when=move || operation.get() == "buffer">
                    <TextField label="Masofa, metr" value=meters kind="number"/>
                </Show>
                <Show when=move || operation.get() == "intersection">
                    <SelectField label="Ikkinchi qatlam" value=other options=layers/>
                </Show>
                <TextField label="Natija nomi" value=title/>
            </div>
            <button type="submit" class="primary" disabled=busy>
                {move || if busy.get() { "Hisoblanmoqda…" } else { "Bajarish" }}
            </button>
        </form>
    }
}
