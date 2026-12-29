//! Chop etish: A4 varaq, sarlavha, shartli belgilar va masshtab. PDF brauzerning o'zida saqlanadi.

use leptos::prelude::*;

use crate::{
    bridge::{self, Snapshot},
    shell::layout::Layout,
    state::{App, flatten},
    ui::TextField,
};

/// Varaqdagi xarita kengligi (`app.css` dagi `.sheet` bilan bir xil), metr.
const PRINTED_WIDTH: f64 = 0.277;
/// Varaqdagi xarita nisbati. Rasm shunga qirqiladi, cho'zilmaydi.
const PRINTED_ASPECT: f64 = 277.0 / 155.0;

#[component]
pub fn PrintDialog() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let title = RwSignal::new("Xarita".to_owned());
    let picture = RwSignal::new(None::<Snapshot>);
    app.run(async move {
        picture.set(bridge::snapshot().await);
        Ok(())
    });
    let legend = move || {
        let nodes = app.layers.with(|layers| app.hidden.with(|hidden| flatten(layers, hidden)));
        nodes
            .into_iter()
            .filter(|node| node.shown && node.layer.geometry.is_some())
            .map(|node| view! { <LegendEntry layer=node.layer/> })
            .collect_view()
    };
    let scale = move || {
        picture.with(|picture| {
            picture.as_ref().map(|picture| {
                // Rasm varaqqa nisbatan kengroq bo'lsa, ikki cheti kesiladi.
                let visible = picture.width * (PRINTED_ASPECT / picture.aspect).min(1.0);
                format!("Masshtab ≈ 1:{:.0}", visible / PRINTED_WIDTH)
            })
        })
    };
    let print = move |_| {
        let _ = window().print();
    };
    view! {
        <div class="overlay print-overlay">
            <div class="print-dialog" role="dialog" aria-label="Chop etish">
                <div class="print-controls">
                    <TextField label="Sarlavha" value=title/>
                    <button class="primary" on:click=print>"Chop etish yoki PDF"</button>
                    <button on:click=move |_| layout.dialog.set(None)>"Yopish"</button>
                </div>
                <article class="sheet">
                    <h1>{title}</h1>
                    {move || picture.get().map(|picture| view! { <img src=picture.image alt="Xarita"/> })}
                    <footer>
                        <ul class="legend">{legend}</ul>
                        <p>{scale}<br/>{app.attribution} " · YerGIS"</p>
                    </footer>
                </article>
            </div>
        </div>
    }
}

/// Qatlam rangi yoki toifalari.
#[component]
fn LegendEntry(layer: yergis_core::Layer) -> impl IntoView {
    let categories = layer.style.category.map(|category| {
        category
            .colors
            .into_iter()
            .map(|entry| {
                view! { <li><i class="swatch" style=format!("background: {}", entry.color)></i>{entry.value}</li> }
            })
            .collect_view()
    });
    match categories {
        Some(categories) => view! { <li><b>{layer.title}</b><ul>{categories}</ul></li> }.into_any(),
        None => view! {
            <li><i class="swatch" style=format!("background: {}", layer.style.color)></i>{layer.title}</li>
        }
        .into_any(),
    }
}
