//! Qayta ishlatiladigan mayda komponentlar.

use leptos::prelude::*;

#[component]
pub fn TextField(
    label: &'static str,
    value: RwSignal<String>,
    #[prop(default = "text")] kind: &'static str,
    #[prop(default = "")] autocomplete: &'static str,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <input type=kind autocomplete=autocomplete step="any" bind:value=value/>
        </label>
    }
}

#[component]
pub fn CheckField(#[prop(into)] label: String, value: RwSignal<bool>) -> impl IntoView {
    view! {
        <label class="check"><input type="checkbox" bind:checked=value/> <span>{label}</span></label>
    }
}

/// `options` – qiymat va yozuv juftliklari.
#[component]
pub fn SelectField(
    label: &'static str,
    value: RwSignal<String>,
    #[prop(into)] options: Signal<Vec<(String, String)>>,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <select on:change:target=move |event| value.set(event.target().value())>
                {move || {
                    options
                        .get()
                        .into_iter()
                        .map(|(key, text)| {
                            let selected = key == value.get();
                            view! { <option value=key selected=selected>{text}</option> }
                        })
                        .collect_view()
                }}
            </select>
        </label>
    }
}

/// Qaytarib bo'lmaydigan amal: birinchi bosishda tasdiq so'raydi.
#[component]
pub fn ConfirmButton(
    label: &'static str,
    confirm: &'static str,
    on_confirm: impl Fn() + 'static,
) -> impl IntoView {
    let armed = RwSignal::new(false);
    let click = move |_| {
        if armed.get() {
            on_confirm();
        }
        armed.update(|armed| *armed = !*armed);
    };
    view! {
        <button type="button" class="danger" on:click=click on:blur=move |_| armed.set(false)>
            {move || if armed.get() { confirm } else { label }}
        </button>
    }
}

/// Bo'sh matn – `None`.
pub fn parse_id(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// `1234567` → `1 234 567`.
pub fn grouped(number: f64) -> String {
    let digits = format!("{number:.0}");
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            text.push('\u{a0}');
        }
        text.push(digit);
    }
    text
}
