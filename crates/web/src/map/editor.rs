use leptos::{ev::SubmitEvent, prelude::*};
use serde_json::{Map, Value};
use yergis_core::{Field, FieldType, GeometryKind};

use super::{MapState, Selection, Tool, attachments::Attachments, describe_measure, history::FeatureHistory};
use crate::{
    state::App,
    ui::{ConfirmButton, SelectField, TextField},
};

#[component]
pub fn FeaturePanel() -> impl IntoView {
    let map: MapState = expect_context();
    move || {
        map.selection.get().map(|selection| {
            let title = match selection.id {
                Some(id) => format!("{} · {id}", selection.layer.title),
                None => format!("{} · yangi obyekt", selection.layer.title),
            };
            view! {
                <aside class="panel">
                    <header>
                        <h2>{title}</h2>
                        <button class="icon" aria-label="Yopish" on:click=move |_| map.close()>"✕"</button>
                    </header>
                    {if selection.editing {
                        view! { <EditForm selection/> }.into_any()
                    } else {
                        view! { <Details selection/> }.into_any()
                    }}
                </aside>
            }
        })
    }
}

#[component]
fn Details(selection: Selection) -> impl IntoView {
    let map: MapState = expect_context();
    let rows = selection
        .schema
        .iter()
        .map(|field| {
            let value = display(selection.properties.get(&field.name));
            view! { <dt>{field.name.clone()}</dt> <dd>{value}</dd> }
        })
        .collect_view();
    let measured = describe_measure(selection.length, selection.area);
    let is_point = selection.layer.geometry == Some(GeometryKind::Point);
    let attachments = selection.id.map(|feature_id| {
        view! { <Attachments layer_id=selection.layer.id feature_id can_edit=selection.layer.can_edit/> }
    });
    let history = selection.id.filter(|_| selection.layer.can_edit).map(|feature_id| {
        let (layer_id, current) = (selection.layer.id, selection.properties.clone());
        view! { <FeatureHistory layer_id feature_id current/> }
    });
    view! {
        <dl>{rows}</dl>
        {(!measured.is_empty()).then(|| view! { <p class="note measured">{measured}</p> })}
        <Show when=move || selection.layer.can_edit>
            <div class="actions">
                <button class="primary" on:click=move |_| map.start_editing()>"Tahrirlash"</button>
                <Show when=move || !is_point>
                    <button on:click=move |_| map.start_tool(Tool::Split)>"Bo'lish"</button>
                    <button on:click=move |_| map.start_tool(Tool::Merge)>"Birlashtirish"</button>
                </Show>
                <ConfirmButton label="O'chirish" confirm="Rostdan o'chirilsinmi?" on_confirm=move || map.delete()/>
            </div>
        </Show>
        {attachments}
        {history}
    }
}

#[component]
fn EditForm(selection: Selection) -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let inputs: Vec<(Field, RwSignal<String>)> = selection
        .schema
        .iter()
        // Murakkab turlarni (massiv, vaqt oralig'i) matn sifatida buzib yozmaslik uchun ko'rsatmaymiz.
        .filter(|field| field.kind != FieldType::Other)
        .map(|field| (field.clone(), RwSignal::new(plain(selection.properties.get(&field.name)))))
        .collect();
    let fields = inputs
        .iter()
        .map(|(field, value)| view! { <ValueField field=field.clone() value=*value/> })
        .collect_view();
    let id = selection.id;
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        let properties: Result<Map<String, Value>, String> = inputs
            .iter()
            .map(|(field, text)| Ok((field.name.clone(), parse(field, &text.get_untracked())?)))
            .collect();
        match properties {
            Ok(properties) => map.save(properties),
            Err(error) => app.run(async move { Err(error) }),
        }
    };
    let cancel = move |_| match id {
        Some(id) => map.select(selection.layer.id, id, false),
        None => map.close(),
    };
    view! {
        <form on:submit=submit>
            <p class="note">
                {if selection.reshaping {
                    "Shaklni xaritada nuqtalarini surib o'zgartirish mumkin. Yaqin qo'shni nuqtaga o'zi yopishadi."
                } else {
                    "Bu shaklning faqat atributlari tahrirlanadi."
                }}
            </p>
            {fields}
            <div class="actions">
                <button type="submit" class="primary">"Saqlash"</button>
                <button type="button" on:click=cancel>"Bekor qilish"</button>
            </div>
        </form>
    }
}

#[component]
fn ValueField(field: Field, value: RwSignal<String>) -> impl IntoView {
    // Komponentlar `'static` yozuv kutadi; ustun nomlari esa serverdan keladi.
    let name = field.name.clone();
    match field.kind {
        FieldType::Boolean => {
            let options = [("", "—"), ("true", "Ha"), ("false", "Yo'q")]
                .map(|(key, text)| (key.to_owned(), text.to_owned()))
                .to_vec();
            view! { <div class="named"><span>{name}</span><SelectField label="" value options=Signal::stored(options)/></div> }
                .into_any()
        }
        kind => {
            let input = match kind {
                FieldType::Integer | FieldType::Real => "number",
                FieldType::Date => "date",
                _ => "text",
            };
            view! { <div class="named"><span>{name}</span><TextField label="" value kind=input/></div> }
                .into_any()
        }
    }
}

/// Kiritish maydoni uchun matn.
fn plain(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// O'qish uchun matn.
pub fn display(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "—".into(),
        Some(Value::Bool(flag)) => if *flag { "Ha" } else { "Yo'q" }.into(),
        value => plain(value),
    }
}

/// Bo'sh maydon `null` bo'ladi.
fn parse(field: &Field, text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    let wrong = |expected: &str| format!("«{}» uchun {expected} kiriting", field.name);
    match field.kind {
        FieldType::Integer => text.parse::<i64>().map(Value::from).map_err(|_| wrong("butun son")),
        FieldType::Real => text.parse::<f64>().map(Value::from).map_err(|_| wrong("son")),
        FieldType::Boolean => Ok(Value::Bool(text == "true")),
        FieldType::Text | FieldType::Date | FieldType::Other => Ok(Value::from(text)),
    }
}
