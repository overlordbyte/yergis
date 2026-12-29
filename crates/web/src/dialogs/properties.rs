//! Qatlam xossalari oynasi.

use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{
    Capability, CategoryColor, CategoryStyle, Grant, Layer, LayerSchema, LayerSettings, LayerStyle,
    Visibility,
};

use super::{Window, section};
use crate::{
    api,
    icons::Icon,
    shell::layout::Layout,
    state::App,
    ui::{CheckField, ConfirmButton, SelectField, TextField, parse_id},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Info,
    General,
    Symbology,
    Labels,
    Access,
}

#[component]
pub fn Properties(id: i64, section: Section) -> impl IntoView {
    let app = App::get();
    let layer =
        Memo::new(move |_| app.layers.with(|layers| layers.iter().find(|layer| layer.id == id).cloned()));
    // Faqat bir marta olinadi: "Qo'llash" dan keyin ro'yxat yangilansa ham ochiq bo'lim yopilib qolmaydi.
    layer.get_untracked().map(|layer| view! { <SettingsForm layer section/> })
}

/// Qatlam haqida o'zgarmaydigan ma'lumot va tashqi dasturlar uchun manzillar.
#[component]
fn Information(layer: Layer, schema: RwSignal<Option<LayerSchema>>) -> impl IntoView {
    let origin = window().location().origin().unwrap_or_default();
    let name = layer.name.clone();
    let kind = match layer.geometry {
        Some(geometry) => geometry.label(),
        None if layer.is_raster => "Rastr",
        None => "Guruh",
    };
    let services = (!layer.is_group()).then(|| {
        let mut rows = vec![("WMS", format!("{origin}/wms"))];
        if layer.geometry.is_some() {
            rows.push(("WFS", format!("{origin}/wfs")));
            rows.push(("ArcGIS", format!("{origin}/arcgis/rest/services/{name}/FeatureServer")));
            rows.push(("OGC API", format!("{origin}/ogc")));
        }
        rows.push(("Tile", format!("{origin}/tiles/{name}/{{z}}/{{x}}/{{y}}")));
        let rows =
            rows.into_iter().map(|(label, url)| view! { <dt>{label}</dt> <dd><code>{url}</code></dd> });
        view! { <h3>"Boshqa dasturlardan ulanish"</h3> <dl>{rows.collect_view()}</dl> }
    });
    let details = move || {
        schema.get().map(|schema| {
            let extent = schema.extent.map(|[west, south, east, north]| {
                format!("{south:.5}, {west:.5} – {north:.5}, {east:.5}")
            });
            let fields = (!schema.fields.is_empty()).then(|| {
                let rows = schema.fields.iter().map(|field| view! {
                    <tr><td>{field.name.clone()}</td><td>{field.kind.label()}</td></tr>
                });
                view! {
                    <h3>"Ustunlar"</h3>
                    <table><thead><tr><th>"Nomi"</th><th>"Turi"</th></tr></thead><tbody>{rows.collect_view()}</tbody></table>
                }
            });
            view! {
                <dl>
                    <dt>"Obyektlar"</dt> <dd>{schema.feature_count}</dd>
                    <dt>"Qamrovi"</dt> <dd>{extent.unwrap_or_else(|| "bo'sh".into())}</dd>
                </dl>
                {fields}
            }
        })
    };
    view! {
        <dl>
            <dt>"Turi"</dt> <dd>{kind}</dd>
            <dt>"Xizmat nomi"</dt> <dd><code>{layer.name}</code></dd>
            <dt>"Manba"</dt> <dd><code>{layer.table.unwrap_or_else(|| "—".into())}</code></dd>
        </dl>
        {details}
        {services}
    }
}

/// Rol bo'yicha ruxsat: `none`, `view` yoki `edit`.
type GrantChoice = (i64, RwSignal<String>);

#[component]
fn SettingsForm(layer: Layer, #[prop(name = "section")] initial: Section) -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let current = RwSignal::new(initial);
    let schema = RwSignal::new(None::<LayerSchema>);
    let id = layer.id;
    let is_group = layer.is_group();
    let is_vector = layer.geometry.is_some();
    let title = RwSignal::new(layer.title.clone());
    let description = RwSignal::new(layer.description.clone());
    let parent = RwSignal::new(layer.parent_id.map(|id| id.to_string()).unwrap_or_default());
    let sort_order = layer.sort_order;
    let visibility = RwSignal::new(layer.visibility.as_str().to_owned());
    let editable = RwSignal::new(layer.editable);
    let color = RwSignal::new(layer.style.color.clone());
    let opacity = RwSignal::new(layer.style.opacity.to_string());
    let size = RwSignal::new(layer.style.size.to_string());
    let min_zoom = RwSignal::new(layer.min_zoom.to_string());
    let max_zoom = RwSignal::new(layer.max_zoom.to_string());
    let label_field = RwSignal::new(layer.style.label_field.clone().unwrap_or_default());
    let height_field = RwSignal::new(layer.style.height_field.clone().unwrap_or_default());
    let search_field = RwSignal::new(layer.search_field.clone().unwrap_or_default());
    let category = RwSignal::new(layer.style.category.clone());
    let grants = RwSignal::new(Vec::<GrantChoice>::new());

    if !is_group {
        app.run(async move {
            schema.set(Some(api::get(&format!("/layers/{id}/schema")).await?));
            Ok(())
        });
    }
    app.run(async move {
        let saved: Vec<Grant> = api::get(&format!("/layers/{id}/grants")).await?;
        // Qatlam boshqaruvchilari hammasini ko'radi, ularga ruxsat berish shart emas.
        let limited = app
            .roles
            .get_untracked()
            .into_iter()
            .filter(|role| !role.capabilities.contains(&Capability::ManageLayers));
        let choices = limited.map(|role| {
            let choice = match saved.iter().find(|grant| grant.role_id == role.id) {
                None => "none",
                Some(grant) if grant.can_edit => "edit",
                Some(_) => "view",
            };
            (role.id, RwSignal::new(choice.to_owned()))
        });
        grants.set(choices.collect());
        Ok(())
    });

    let optional = |value: RwSignal<String>| Some(value.get_untracked()).filter(|text| !text.is_empty());
    let field_options = move |numeric: bool| {
        Signal::derive(move || {
            let mut options = vec![(String::new(), "Yo'q".to_owned())];
            schema.with(|schema| {
                let fields = schema.iter().flat_map(|schema| &schema.fields);
                let suitable = fields.filter(|field| !numeric || field.kind.is_numeric());
                options.extend(suitable.map(|field| (field.name.clone(), field.name.clone())));
            });
            options
        })
    };
    let read = move || -> api::Result<LayerSettings> {
        let number = |value: RwSignal<String>, name: &str| {
            value.get_untracked().trim().parse::<f64>().map_err(|_| format!("{name}: son kiriting"))
        };
        Ok(LayerSettings {
            title: title.get_untracked(),
            description: description.get_untracked(),
            parent_id: parse_id(&parent.get_untracked()),
            sort_order,
            visibility: visibility.get_untracked().parse()?,
            editable: editable.get_untracked(),
            style: LayerStyle {
                color: color.get_untracked(),
                opacity: number(opacity, "Shaffoflik")?,
                size: number(size, "O'lcham")?,
                label_field: optional(label_field),
                height_field: optional(height_field),
                category: category.get_untracked(),
            },
            search_field: optional(search_field),
            min_zoom: number(min_zoom, "Eng kichik masshtab")? as i32,
            max_zoom: number(max_zoom, "Eng katta masshtab")? as i32,
        })
    };
    let save = move |close: bool| {
        app.run(async move {
            let settings = read()?;
            let chosen: Vec<Grant> = grants
                .get_untracked()
                .iter()
                .filter_map(|(role_id, choice)| match choice.get_untracked().as_str() {
                    "view" => Some(Grant { role_id: *role_id, can_edit: false }),
                    "edit" => Some(Grant { role_id: *role_id, can_edit: true }),
                    _ => None,
                })
                .collect();
            // Avval ruxsatlar: qatlam ko'rinishi o'zgarganda ular tayyor bo'lsin.
            if !is_group {
                api::put_unit(&format!("/layers/{id}/grants"), &chosen).await?;
            }
            api::patch::<Layer>(&format!("/layers/{id}"), &settings).await?;
            app.notify("Sozlamalar saqlandi");
            if close {
                layout.dialog.set(None);
            }
            app.reload_layers().await
        });
    };
    let unpublish = move || {
        app.run(async move {
            api::delete(&format!("/layers/{id}")).await?;
            app.notify("Qatlam nashrdan olindi, jadvali bazada qoldi");
            layout.dialog.set(None);
            app.reload_layers().await
        });
    };
    let visibility_options: Vec<_> =
        Visibility::ALL.iter().map(|item| (item.as_str().to_owned(), item.label().to_owned())).collect();
    let grant_rows = move || {
        grants
            .get()
            .into_iter()
            .map(|(role_id, choice)| {
                let name = app.roles.with(|roles| roles.iter().find(|role| role.id == role_id).map(|role| role.name.clone()));
                let options = [("none", "Ko'rmaydi"), ("view", "Ko'radi"), ("edit", "Tahrirlaydi")]
                    .map(|(key, text)| (key.to_owned(), text.to_owned()))
                    .to_vec();
                view! { <div class="named"><span>{name}</span><SelectField label="" value=choice options=Signal::stored(options)/></div> }
            })
            .collect_view()
    };
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        save(true);
    };
    let sections = move || {
        view! {
            {section(current, Section::Info, Icon::Info, "Ma'lumot")}
            {section(current, Section::General, Icon::Layers, "Umumiy")}
            {(!is_group).then(|| section(current, Section::Symbology, Icon::Eye, "Ko'rinish"))}
            {is_vector.then(|| section(current, Section::Labels, Icon::Label, "Yozuv va 3D"))}
            {(!is_group).then(|| section(current, Section::Access, Icon::Lock, "Ruxsatlar"))}
        }
    };
    // Bo'limlar yashiriladi, o'chirilmaydi: almashganda kiritilgan qiymatlar yo'qolmaydi.
    let hidden = move |section: Section| move || current.get() != section;
    view! {
        <Window title=format!("{} – qatlam xossalari", layer.title) sections>
            <form class="properties" on:submit=submit>
                <div class="properties-body">
                    <section hidden=hidden(Section::Info)><Information layer=layer.clone() schema/></section>
                    <section hidden=hidden(Section::General)>
                        <TextField label="Nomi" value=title/>
                        <TextField label="Tavsif" value=description/>
                        <SelectField label="Guruh" value=parent options=Signal::derive(move || app.group_options(Some(id)))/>
                        {is_vector.then(|| view! {
                            <SelectField label="Umumiy qidiruvda ishlatiladigan ustun" value=search_field options=field_options(false)/>
                        })}
                    </section>
                    <section hidden=hidden(Section::Symbology)>
                        <div class="grid">
                            {is_vector.then(|| view! {
                                <TextField label="Rang" value=color kind="color"/>
                                <TextField label="Qalinlik yoki radius, px" value=size kind="number"/>
                            })}
                            <TextField label="Shaffoflik (0–1)" value=opacity kind="number"/>
                            <TextField label="Eng kichik masshtab (0–24)" value=min_zoom kind="number"/>
                            <TextField label="Eng katta masshtab (0–24)" value=max_zoom kind="number"/>
                        </div>
                        {is_vector.then(|| view! {
                            <CategoryEditor layer_id=id category options=field_options(false)/>
                        })}
                    </section>
                    <section hidden=hidden(Section::Labels)>
                        <SelectField label="Xaritadagi yozuv" value=label_field options=field_options(false)/>
                        <SelectField label="3D balandlik, metr" value=height_field options=field_options(true)/>
                        <p class="note">"3D ko'rinishni «Ko'rinish» varag'idagi 3D tugmasi bilan yoqing."</p>
                    </section>
                    <section hidden=hidden(Section::Access)>
                        <SelectField label="Kim ko'radi" value=visibility options=Signal::stored(visibility_options)/>
                        <Show when=move || visibility.get() == Visibility::Restricted.as_str()>
                            <div class="grid">{grant_rows}</div>
                        </Show>
                        {is_vector.then(|| view! {
                            <CheckField label="Tahrirlashga ruxsat (huquqi bor rollar uchun)" value=editable/>
                        })}
                    </section>
                </div>
                <footer>
                    <ConfirmButton label="Nashrdan olish" confirm="Rostdan nashrdan olinsinmi?" on_confirm=unpublish/>
                    <span class="spacer"></span>
                    <button type="submit" class="primary">"OK"</button>
                    <button type="button" on:click=move |_| layout.dialog.set(None)>"Bekor qilish"</button>
                    <button type="button" on:click=move |_| save(false)>"Qo'llash"</button>
                </footer>
            </form>
        </Window>
    }
}

/// Bir-biridan yaxshi ajraladigan ranglar; tugasa, boshidan takrorlanadi.
const PALETTE: [&str; 12] = [
    "#0e7c86", "#e07a2f", "#5b5ea6", "#7fae3c", "#c2412d", "#e9b44c", "#3a86c8", "#a8568f", "#2f8f5b",
    "#8d6e4f", "#d9688a", "#6b7f87",
];

/// Ustun tanlansa, undagi qiymatlarga ranglar o'zi beriladi; keyin har birini almashtirish mumkin.
#[component]
fn CategoryEditor(
    layer_id: i64,
    category: RwSignal<Option<CategoryStyle>>,
    options: Signal<Vec<(String, String)>>,
) -> impl IntoView {
    let app = App::get();
    let field = RwSignal::new(category.with_untracked(|category| {
        category.as_ref().map(|category| category.field.clone()).unwrap_or_default()
    }));
    Effect::new(move |previous: Option<String>| {
        let chosen = field.get();
        if previous.is_some_and(|previous| previous != chosen) {
            category.set(None);
            if !chosen.is_empty() {
                let field = chosen.clone();
                app.run(async move {
                    let path = format!("/layers/{layer_id}/values?field={}", api::encode(&field));
                    let values: Vec<String> = api::get(&path).await?;
                    let colors = values.into_iter().zip(PALETTE.iter().cycle());
                    let colors = colors
                        .map(|(value, color)| CategoryColor { value, color: (*color).to_owned() })
                        .collect();
                    category.set(Some(CategoryStyle { field, colors }));
                    Ok(())
                });
            }
        }
        chosen
    });
    let recolor = move |index: usize, color: String| {
        category.update_untracked(|category| {
            if let Some(entry) = category.as_mut().and_then(|category| category.colors.get_mut(index)) {
                entry.color = color;
            }
        });
    };
    view! {
        <SelectField label="Qiymatiga qarab ranglash" value=field options/>
        <div class="palette">
            {move || category.get().map(|category| {
                category.colors.into_iter().enumerate().map(|(index, entry)| view! {
                    <label>
                        <input type="color" prop:value=entry.color
                            on:input:target=move |event| recolor(index, event.target().value())/>
                        {entry.value}
                    </label>
                }).collect_view()
            })}
        </div>
    }
}
