use leptos::prelude::*;
use serde_json::{Map, Value};
use yergis_core::{HistoryAction, HistoryEntry};

use super::{MapState, object::display};
use crate::{api, state::App};

/// Tanlangan obyekt tarixi. Ochilgandagina yuklanadi.
#[component]
pub fn FeatureHistory(layer_id: i64, feature_id: i64, current: Map<String, Value>) -> impl IntoView {
    let app = App::get();
    let entries = RwSignal::new(None::<Vec<HistoryEntry>>);
    let load = move |_| {
        if entries.with_untracked(Option::is_none) {
            app.run(async move {
                let path = format!("/layers/{layer_id}/history?feature_id={feature_id}");
                entries.set(Some(api::get(&path).await?));
                Ok(())
            });
        }
    };
    let rows = move || {
        let mut newer = current.clone();
        entries.get().map(|entries| {
            entries
                .into_iter()
                .map(|entry| {
                    // Yozuvda amaldan oldingi holat turadi, farqi esa undan keyingi holat bilan solishtiriladi.
                    let after = std::mem::replace(&mut newer, entry.properties.clone().unwrap_or_default());
                    let changes = if entry.action == HistoryAction::Update {
                        differences(&entry, &after)
                    } else {
                        Vec::new()
                    };
                    view! { <Entry layer_id entry changes/> }
                })
                .collect_view()
        })
    };
    view! {
        <details class="history" on:toggle=load>
            <summary>"O'zgarishlar tarixi"</summary>
            <ol>{rows}</ol>
        </details>
    }
}

/// "ustun: eski → yangi" ko'rinishidagi satrlar.
fn differences(entry: &HistoryEntry, after: &Map<String, Value>) -> Vec<String> {
    let Some(before) = &entry.properties else { return Vec::new() };
    let mut changes: Vec<String> = before
        .iter()
        .filter(|(name, value)| after.get(*name) != Some(value))
        .map(|(name, value)| format!("{name}: {} → {}", display(Some(value)), display(after.get(name))))
        .collect();
    if changes.is_empty() {
        changes.push("shakli o'zgargan".into());
    }
    changes
}

#[component]
fn Entry(layer_id: i64, entry: HistoryEntry, changes: Vec<String>) -> impl IntoView {
    let map: MapState = expect_context();
    let id = entry.id;
    let can_restore = entry.action == HistoryAction::Update;
    view! {
        <li>
            <b>{entry.action.label()}</b>
            <small>{entry.at} " UTC · " {entry.username.unwrap_or_else(|| "noma'lum".into())}</small>
            {changes.into_iter().map(|change| view! { <span>{change}</span> }).collect_view()}
            {can_restore.then(|| view! {
                <button on:click=move |_| map.restore(layer_id, id)>"Shundan oldingi holatga qaytarish"</button>
            })}
        </li>
    }
}

/// Qatlamdan o'chirilgan obyektlar, ularni tiklash mumkin.
#[component]
pub fn DeletedFeatures(layer_id: i64) -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let entries = RwSignal::new(None::<Vec<HistoryEntry>>);
    app.run(async move {
        entries.set(Some(api::get(&format!("/layers/{layer_id}/history")).await?));
        Ok(())
    });
    let row = move |entry: HistoryEntry| {
        let id = entry.id;
        let values: Vec<String> = entry
            .properties
            .iter()
            .flatten()
            .map(|(name, value)| format!("{name}: {}", display(Some(value))))
            .collect();
        view! {
            <tr>
                <td class="number">{entry.feature_id}</td>
                <td class="number">{entry.at}</td>
                <td>{entry.username}</td>
                <td>{values.join(", ")}</td>
                <td><button on:click=move |_| map.restore(layer_id, id)>"Tiklash"</button></td>
            </tr>
        }
    };
    move || {
        entries.get().map(|entries| {
            if entries.is_empty() {
                return view! { <p class="note padded">"Bu qatlamdan hech narsa o'chirilmagan."</p> }
                    .into_any();
            }
            view! {
                <table>
                    <thead><tr>
                        <th>"№"</th><th>"Vaqt (UTC)"</th><th>"Kim"</th><th>"Atributlari"</th><th></th>
                    </tr></thead>
                    <tbody>{entries.into_iter().map(row).collect_view()}</tbody>
                </table>
            }
            .into_any()
        })
    }
}
