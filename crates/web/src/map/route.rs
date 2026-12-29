//! Marshrut paneli: xaritada nuqtalar bosiladi, yo'l har o'zgarishda qayta hisoblanadi.

use leptos::prelude::*;
use yergis_core::{GeometryKind, LayerSchema, Route, RouteRequest};

use super::{
    MapState, Tool, describe_measure,
    toolbox::{Description, describe},
};
use crate::{
    api, bridge,
    icons::Icon,
    shell::layout::{Layout, Process},
    state::App,
    ui::{SelectField, parse_id},
};

/// OSM va Geofabrik ma'lumotidagi odatiy ustun nomlari.
const SPEED_FIELDS: [&str; 3] = ["maxspeed", "speed", "tezlik"];
const DIRECTION_FIELDS: [&str; 1] = ["oneway"];

fn describe_time(seconds: f64) -> String {
    let minutes = (seconds / 60.0).ceil().max(1.0);
    let (hours, rest) = ((minutes / 60.0).floor(), minutes % 60.0);
    if hours > 0.0 { format!("{hours:.0} soat {rest:.0} daqiqa") } else { format!("{minutes:.0} daqiqa") }
}

fn summary(meters: f64, seconds: Option<f64>) -> String {
    let length = describe_measure(Some(meters), None);
    seconds.map_or_else(|| length.clone(), |seconds| format!("{length}, {}", describe_time(seconds)))
}

#[component]
pub fn RouteForm() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let layout: Layout = expect_context();
    let layer = RwSignal::new(String::new());
    let speed = RwSignal::new(String::new());
    let direction = RwSignal::new(String::new());
    let fields = RwSignal::new(Vec::<String>::new());
    let route = RwSignal::new(None::<Route>);
    let busy = RwSignal::new(false);

    let lines = Signal::derive(move || {
        let mut options = vec![(String::new(), "Tanlang".to_owned())];
        app.layers.with(|layers| {
            let roads = layers.iter().filter(|layer| layer.geometry == Some(GeometryKind::Line));
            options.extend(roads.map(|layer| (layer.id.to_string(), layer.title.clone())));
        });
        options
    });
    let field_options = move |empty: &'static str| {
        Signal::derive(move || {
            let names = fields.get().into_iter().map(|name| (name.clone(), name));
            std::iter::once((String::new(), empty.to_owned())).chain(names).collect::<Vec<_>>()
        })
    };
    // Daraxtda tanlangan yoki yagona chiziqli qatlam darhol olinadi.
    let active = map.active_layer_untracked().map(|layer| layer.id.to_string()).unwrap_or_default();
    lines.with_untracked(|lines| match lines.as_slice() {
        [_, (only, _)] => layer.set(only.clone()),
        lines if lines.iter().any(|(id, _)| *id == active) => layer.set(active),
        _ => {}
    });
    Effect::new(move || {
        let Some(id) = parse_id(&layer.get()) else { return };
        app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{id}/schema")).await?;
            let names: Vec<String> = schema.fields.into_iter().map(|field| field.name).collect();
            let known = |candidates: &[&str]| {
                names.iter().find(|name| candidates.contains(&name.as_str())).cloned().unwrap_or_default()
            };
            let (guessed_speed, guessed_direction) = (known(&SPEED_FIELDS), known(&DIRECTION_FIELDS));
            fields.set(names);
            speed.set(guessed_speed);
            direction.set(guessed_direction);
            Ok(())
        });
    });

    let request = Memo::new(move |_| {
        let text = |value: RwSignal<String>| Some(value.get()).filter(|text| !text.is_empty());
        let stops = map.stops.get();
        let layer_id = parse_id(&layer.get()).filter(|_| stops.len() > 1)?;
        Some(RouteRequest { layer_id, stops, speed_field: text(speed), direction_field: text(direction) })
    });
    Effect::new(move || {
        let wanted = request.get();
        route.set(None);
        let Some(wanted) = wanted else { return };
        app.run(async move {
            busy.set(true);
            let outcome: api::Result<Route> = api::post("/route", &wanted).await;
            // Javob kelguncha nuqta qo'shilgan yoki panel yopilgan bo'lishi mumkin.
            if request.try_get_untracked().flatten().as_ref() == Some(&wanted) {
                busy.set(false);
                route.set(Some(outcome?));
            }
            Ok(())
        });
    });
    Effect::new(move || {
        route.with(|route| {
            map.stops.with(|stops| bridge::set_route(route.as_ref().map(|route| &route.geometry), stops));
        });
    });
    map.start_tool(Tool::Route);
    on_cleanup(move || {
        if map.tool.get_untracked() == Some(Tool::Route) {
            map.stop_tool();
        }
        map.stops.set(Vec::new());
        bridge::set_route(None, &[]);
    });

    let picking = move || map.tool.get() == Some(Tool::Route);
    let toggle = move |_| if picking() { map.stop_tool() } else { map.start_tool(Tool::Route) };
    let stop = move |(index, [x, y]): (usize, [f64; 2])| {
        let leg = move || {
            let previous = index.checked_sub(1)?;
            route.with(|route| route.as_ref()?.legs.get(previous).map(|leg| summary(leg.meters, leg.seconds)))
        };
        view! {
            <li>
                <b>{index + 1}</b>
                <span>{format!("{y:.5}, {x:.5}")}<small>{leg}</small></span>
                <button type="button" class="icon" aria-label=format!("{}-nuqtani olib tashlash", index + 1)
                    on:click=move |_| map.stops.update(|stops| { stops.remove(index); })>{Icon::Close.view()}</button>
            </li>
        }
    };
    let Description { icon, name, about } = describe(Process::Route);
    view! {
        <div class="process">
            <button type="button" class="back" on:click=move |_| layout.process.set(None)>
                {Icon::Back.view()} "Hamma asboblar"</button>
            <h2>{icon.view()} {name}</h2>
            <p class="note">{about}</p>
            <Show when=move || lines.with(|lines| lines.len() < 2)>
                <p class="error">"Yo'llar qatlami yo'q. Avval «Ma'lumot» tugmasi bilan yo'llar chizilgan fayl yuklang."</p>
            </Show>
            <SelectField label="Yo'llar qatlami" value=layer options=lines/>
            <SelectField label="Tezlik ustuni, km/soat" value=speed options=field_options("Yo'q, eng qisqa yo'l")/>
            <SelectField label="Bir tomonlama harakat ustuni" value=direction options=field_options("Yo'q")/>
            <div class="actions">
                <button type="button" aria-pressed=move || picking().to_string() on:click=toggle>"Nuqta qo'yish"</button>
                <button type="button" disabled=move || map.stops.with(Vec::is_empty)
                    on:click=move |_| map.stops.update(|stops| stops.reverse())>"Teskari"</button>
                <button type="button" disabled=move || map.stops.with(Vec::is_empty)
                    on:click=move |_| map.stops.set(Vec::new())>"Tozalash"</button>
            </div>
            <ol class="stops">{move || map.stops.get().into_iter().enumerate().map(stop).collect_view()}</ol>
            {move || match route.get() {
                Some(route) => Some(view! { <output class="total">{summary(route.meters, route.seconds)}</output> }.into_any()),
                None if map.stops.with(|stops| stops.len() < 2) => Some(view! {
                    <p class="note">"Xaritada kamida ikki joyni bosing."</p>
                }.into_any()),
                None if busy.get() => Some(view! { <p class="note">"Hisoblanmoqda…"</p> }.into_any()),
                None => None,
            }}
        </div>
    }
}
