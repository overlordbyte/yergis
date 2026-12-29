//! Holat satri: ko'rsatma, o'lchov, koordinata, masshtab va koordinata tizimi.

use leptos::prelude::*;
use yergis_core::{GeometryKind, measure::Measure};

use crate::{
    bridge,
    map::{MapState, Tool, describe_measure},
    state::App,
};

const SCALES: [f64; 11] = [
    500.0,
    1_000.0,
    2_000.0,
    5_000.0,
    10_000.0,
    25_000.0,
    50_000.0,
    100_000.0,
    500_000.0,
    1_000_000.0,
    5_000_000.0,
];
/// 96 dpi ekrandagi bitta piksel, metr.
const PIXEL: f64 = 0.0254 / 96.0;
/// Ekvatorda 0-masshtabdagi pikselning yerdagi o'lchami (512 pikselli tile), metr.
const ZERO_RESOLUTION: f64 = 78_271.516_964;

fn scale_at([_, latitude, zoom]: [f64; 3]) -> f64 {
    ZERO_RESOLUTION * latitude.to_radians().cos() / zoom.exp2() / PIXEL
}

/// `1234567` → `1 234 567`.
fn grouped(number: f64) -> String {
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

const fn hint(tool: Option<Tool>) -> &'static str {
    match tool {
        None => "Tayyor",
        Some(Tool::Draw(GeometryKind::Point | GeometryKind::Mixed)) => "Xaritada joyni bosing",
        Some(Tool::Draw(GeometryKind::Line) | Tool::Measure(GeometryKind::Line)) => {
            "Nuqtalarni bosing, oxirgi nuqtani yana bosib tugating"
        }
        Some(Tool::Draw(GeometryKind::Polygon) | Tool::Measure(_)) => {
            "Burchaklarni bosing, birinchi nuqtani bosib yoping"
        }
        Some(Tool::Split) => "Obyektni kesib o'tadigan chiziq chizing, oxirgi nuqtani yana bosib tugating",
        Some(Tool::Merge) => "Qo'shiladigan obyektni bosing",
        Some(Tool::Route) => "Marshrut nuqtalarini tartib bilan bosing",
    }
}

#[component]
pub fn StatusBar() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let measured = move || {
        map.measure.get().map(|Measure { length, area }| {
            format!("≈ {}", describe_measure(Some(length), (area > 0.0).then_some(area)))
        })
    };
    let cursor = move || map.cursor.get().map(|[x, y]| format!("{y:.6}, {x:.6}"));
    let scale = move || map.view.get().map(scale_at);
    let choose = move |text: String| {
        if let (Ok(wanted), Some(current)) = (text.parse::<f64>(), scale()) {
            bridge::zoom_by((current / wanted).log2());
        }
    };
    view! {
        <footer class="status">
            <span class="hint" class:is-active=move || map.tool.get().is_some()>{move || hint(map.tool.get())}</span>
            <Show when=move || map.tool.get().is_some()>
                <button on:click=move |_| map.stop_tool()>"Bekor qilish (Esc)"</button>
            </Show>
            {move || measured().map(|text| view! { <output class="measure">{text}</output> })}
            <span class="spacer"></span>
            <output class="coordinates" title="Kenglik, uzunlik (WGS 84)">{cursor}</output>
            <label class="scale">"Masshtab"
                <select on:change:target=move |event| {
                    choose(event.target().value());
                    // Ro'yxat doim haqiqiy masshtabni ko'rsatadi, tanlangan namunani emas.
                    event.target().set_value("");
                }>
                    <option value="" selected=true>{move || scale().map(|scale| format!("1:{}", grouped(scale)))}</option>
                    {SCALES.map(|scale| view! { <option value=scale.to_string()>{format!("1:{}", grouped(scale))}</option> })}
                </select>
            </label>
            <span title="Xarita proyeksiyasi">"EPSG:3857"</span>
            <span class="version">{move || app.version.get()}</span>
        </footer>
    }
}
