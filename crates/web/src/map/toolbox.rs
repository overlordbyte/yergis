//! Fazoviy tahlil asboblari. Natija yangi qatlam bo'ladi.

use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{AnalysisRequest, Capability, Layer, Operation};

use super::route::RouteForm;
use crate::{
    api,
    icons::Icon,
    shell::layout::{Layout, Process},
    state::App,
    ui::{SelectField, TextField, parse_id},
};

pub(super) struct Description {
    pub icon: Icon,
    pub name: &'static str,
    pub about: &'static str,
}

const PROCESSES: [Process; 6] = [
    Process::Route,
    Process::Buffer,
    Process::Intersection,
    Process::Dissolve,
    Process::Centroid,
    Process::ConvexHull,
];

pub(super) const fn describe(process: Process) -> Description {
    match process {
        Process::Route => Description {
            icon: Icon::Route,
            name: "Marshrut",
            about: "Yo'llar qatlami bo'yicha eng qisqa yoki eng tez yo'lni topadi.",
        },
        Process::Buffer => Description {
            icon: Icon::Buffer,
            name: "Bufer",
            about: "Har bir obyekt atrofida berilgan masofadagi hududni yaratadi.",
        },
        Process::Intersection => Description {
            icon: Icon::Intersect,
            name: "Kesishma",
            about: "Birinchi qatlam obyektlarining ikkinchi qatlam ichiga tushgan qismini qoldiradi.",
        },
        Process::Dissolve => Description {
            icon: Icon::Dissolve,
            name: "Yaxlitlash",
            about: "Qatlamdagi hamma poligonlarni bitta shaklga birlashtiradi.",
        },
        Process::Centroid => Description {
            icon: Icon::Centroid,
            name: "Markaz nuqtalar",
            about: "Har bir obyekt markaziga nuqta qo'yadi, atributlari saqlanadi.",
        },
        Process::ConvexHull => Description {
            icon: Icon::Hull,
            name: "Qavariq qobiq",
            about: "Qatlamdagi hamma obyektni o'rab turgan eng kichik qavariq shakl.",
        },
    }
}

#[component]
pub fn Toolbox() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let list = move || {
        PROCESSES
            .into_iter()
            // Qolgan asboblar natijasi yangi qatlam, uni yaratish esa alohida huquq.
            .filter(|process| *process == Process::Route || app.can(Capability::ManageLayers))
            .map(|process| {
                let Description { icon, name, about } = describe(process);
                view! {
                    <li><button on:click=move |_| layout.process.set(Some(process))>
                        {icon.view()}<span>{name}<small>{about}</small></span>
                    </button></li>
                }
            })
            .collect_view()
    };
    move || match layout.process.get() {
        Some(Process::Route) => view! { <RouteForm/> }.into_any(),
        Some(process) => view! { <ProcessForm process/> }.into_any(),
        None => view! { <ul class="toolbox">{list()}</ul> }.into_any(),
    }
}

#[component]
fn ProcessForm(process: Process) -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: super::MapState = expect_context();
    let active = map.active_layer_untracked().map(|layer| layer.id.to_string()).unwrap_or_default();
    let layer = RwSignal::new(active);
    let other = RwSignal::new(String::new());
    let meters = RwSignal::new("500".to_owned());
    let title = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let layers = Signal::derive(move || {
        let mut options = vec![(String::new(), "Tanlang".to_owned())];
        app.layers.with(|layers| {
            let vectors = layers.iter().filter(|layer| layer.geometry.is_some());
            options.extend(vectors.map(|layer| (layer.id.to_string(), layer.title.clone())));
        });
        options
    });
    let Description { icon, name, about } = describe(process);

    let request = move || -> api::Result<AnalysisRequest> {
        let operation = match process {
            Process::Buffer => Operation::Buffer {
                meters: meters.get_untracked().parse().map_err(|_| "masofani son bilan kiriting")?,
            },
            Process::Intersection => Operation::Intersection {
                with: parse_id(&other.get_untracked()).ok_or("ikkinchi qatlamni tanlang")?,
            },
            Process::Dissolve => Operation::Dissolve,
            Process::Centroid => Operation::Centroid,
            Process::ConvexHull => Operation::ConvexHull,
            Process::Route => return Err("marshrut alohida hisoblanadi".into()),
        };
        let layer_id = parse_id(&layer.get_untracked()).ok_or("qatlamni tanlang")?;
        let title = Some(title.get_untracked()).filter(|title| !title.trim().is_empty());
        Ok(AnalysisRequest { layer_id, title: title.unwrap_or_else(|| name.to_owned()), operation })
    };
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let request = request()?;
            busy.set(true);
            let outcome: api::Result<Layer> = api::post("/analysis", &request).await;
            busy.set(false);
            let created = outcome?;
            app.notify(&format!("«{}» qatlami tayyor", created.title));
            app.reload_layers().await?;
            map.active.set(Some(created.id));
            Ok(())
        });
    };
    view! {
        <form class="process" on:submit=submit>
            <button type="button" class="back" on:click=move |_| layout.process.set(None)>
                {Icon::Back.view()} "Hamma asboblar"</button>
            <h2>{icon.view()} {name}</h2>
            <p class="note">{about}</p>
            <SelectField label="Kiruvchi qatlam" value=layer options=layers/>
            {(process == Process::Buffer).then(|| view! {
                <TextField label="Masofa, metr" value=meters kind="number"/>
            })}
            {(process == Process::Intersection).then(|| view! {
                <SelectField label="Ustki qatlam" value=other options=layers/>
            })}
            <TextField label="Natija qatlami nomi" value=title/>
            <button type="submit" class="primary" disabled=busy>
                {move || if busy.get() { "Hisoblanmoqda…" } else { "Bajarish" }}
            </button>
        </form>
    }
}
