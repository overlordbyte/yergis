use leptos::{ev::SubmitEvent, prelude::*};
use std::collections::HashSet;
use yergis_core::{
    Capability, CategoryColor, CategoryStyle, Field, Grant, Layer, LayerSchema, LayerSettings, LayerStyle,
    Visibility,
};

use super::{Roles, create::CreatePanel, group_options};
use crate::{
    api,
    state::{App, flatten},
    ui::{CheckField, ConfirmButton, SelectField, TextField, parse_id},
};

#[component]
pub fn LayersSection() -> impl IntoView {
    let app = App::get();
    let editing = RwSignal::new(None::<i64>);
    let selected = Memo::new(move |_| {
        app.layers.with(|layers| layers.iter().find(|layer| Some(layer.id) == editing.get()).cloned())
    });
    view! {
        <h1>"Qatlamlar"</h1>
        <table>
            <thead><tr><th>"Nomi"</th><th>"Turi"</th><th>"Ko'rinishi"</th><th>"Jadval"</th><th></th></tr></thead>
            <tbody>
                {move || app.layers.with(|layers| flatten(layers, &HashSet::new())).into_iter().map(|node| {
                    let layer = node.layer;
                    let id = layer.id;
                    let kind = match layer.geometry {
                        Some(geometry) => geometry.label(),
                        None if layer.is_raster => "Rastr",
                        None => "Guruh",
                    };
                    let visibility = if layer.is_group() { "—" } else { layer.visibility.label() };
                    view! {
                        <tr class:is-active=move || editing.get() == Some(id)>
                            <td style=format!("padding-left: {}px", 12 + node.depth * 20)>{layer.title}</td>
                            <td>{kind}</td>
                            <td>{visibility}</td>
                            <td><code>{layer.table}</code></td>
                            <td><button on:click=move |_| editing.set(Some(id))>"Sozlash"</button></td>
                        </tr>
                    }
                }).collect_view()}
            </tbody>
        </table>
        {move || match selected.get() {
            Some(layer) => view! { <SettingsForm layer editing/> }.into_any(),
            None => view! { <CreatePanel/> }.into_any(),
        }}
    }
}

/// Rol bo'yicha ruxsat: `none`, `view` yoki `edit`.
type GrantChoice = (i64, RwSignal<String>);

#[component]
fn SettingsForm(layer: Layer, editing: RwSignal<Option<i64>>) -> impl IntoView {
    let app = App::get();
    let roles: Roles = expect_context();
    let id = layer.id;
    let is_group = layer.is_group();
    let is_vector = layer.geometry.is_some();
    let title = RwSignal::new(layer.title.clone());
    let description = RwSignal::new(layer.description.clone());
    let parent = RwSignal::new(layer.parent_id.map(|id| id.to_string()).unwrap_or_default());
    let order = RwSignal::new(layer.sort_order.to_string());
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
    let fields = RwSignal::new(Vec::<Field>::new());
    let grants = RwSignal::new(Vec::<GrantChoice>::new());

    if is_vector {
        app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{id}/schema")).await?;
            fields.set(schema.fields);
            Ok(())
        });
    }
    app.run(async move {
        let saved: Vec<Grant> = api::get(&format!("/layers/{id}/grants")).await?;
        // Qatlam boshqaruvchilari hammasini ko'radi, ularga ruxsat berish shart emas.
        let limited = roles
            .0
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
            fields.with(|fields| {
                let suitable = fields.iter().filter(|field| !numeric || field.kind.is_numeric());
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
            sort_order: number(order, "Tartib raqami")? as i32,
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
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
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
            editing.set(None);
            app.reload_layers().await
        });
    };
    let unpublish = move || {
        app.run(async move {
            api::delete(&format!("/layers/{id}")).await?;
            app.notify("Qatlam nashrdan olindi, jadvali bazada qoldi");
            editing.set(None);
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
                let name = roles.0.with(|roles| roles.iter().find(|role| role.id == role_id).map(|role| role.name.clone()));
                let options = [("none", "Ko'rmaydi"), ("view", "Ko'radi"), ("edit", "Tahrirlaydi")]
                    .map(|(key, text)| (key.to_owned(), text.to_owned()))
                    .to_vec();
                view! { <div class="named"><span>{name}</span><SelectField label="" value=choice options=Signal::stored(options)/></div> }
            })
            .collect_view()
    };
    view! {
        <form class="card" on:submit=submit>
            <h2>{layer.title.clone()} " sozlamalari"</h2>
            <div class="grid">
                <TextField label="Nomi" value=title/>
                <TextField label="Tavsif" value=description/>
                <SelectField label="Guruh" value=parent options=Signal::derive(move || group_options(app, Some(id)))/>
                <TextField label="Tartib raqami" value=order kind="number"/>
            </div>
            {(!is_group).then(|| view! {
                <fieldset>
                    <legend>"Kirish"</legend>
                    <SelectField label="Kim ko'radi" value=visibility options=Signal::stored(visibility_options)/>
                    <Show when=move || visibility.get() == Visibility::Restricted.as_str()>
                        <div class="grid">{grant_rows}</div>
                    </Show>
                    {is_vector.then(|| view! {
                        <CheckField label="Tahrirlashga ruxsat (huquqi bor rollar uchun)" value=editable/>
                    })}
                </fieldset>
                <fieldset>
                    <legend>"Ko'rinish"</legend>
                    <div class="grid">
                        <TextField label="Shaffoflik (0–1)" value=opacity kind="number"/>
                        <TextField label="Eng kichik masshtab" value=min_zoom kind="number"/>
                        <TextField label="Eng katta masshtab" value=max_zoom kind="number"/>
                        {is_vector.then(|| view! {
                            <TextField label="Rang" value=color kind="color"/>
                            <TextField label="Qalinlik yoki radius, px" value=size kind="number"/>
                            <SelectField label="Xaritadagi yozuv" value=label_field options=field_options(false)/>
                            <SelectField label="3D balandlik, metr" value=height_field options=field_options(true)/>
                            <SelectField label="Qidiruv ustuni" value=search_field options=field_options(false)/>
                        })}
                    </div>
                    {is_vector.then(|| view! {
                        <CategoryEditor layer_id=id category options=field_options(false)/>
                    })}
                </fieldset>
            })}
            <div class="actions">
                <button type="submit" class="primary">"Saqlash"</button>
                <button type="button" on:click=move |_| editing.set(None)>"Bekor qilish"</button>
                <ConfirmButton label="Nashrdan olish" confirm="Rostdan nashrdan olinsinmi?" on_confirm=unpublish/>
            </div>
        </form>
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
