//! Xarita sahifasi: qatlamlar daraxti, chizish, obyekt paneli va atributlar jadvali.

mod attachments;
mod editor;
mod history;
mod print;
mod search;
mod table;
mod tree;

use leptos::prelude::*;
use serde_json::{Map, Value};
use yergis_core::{
    ClientConfig, Feature, FeatureInput, GeometryKind, Layer, LayerSchema, MergeRequest, SplitRequest,
    measure::{Measure, measure},
};

use crate::{
    api,
    bridge::{self, MapEvent},
    state::{App, flatten},
};
use editor::FeaturePanel;
use table::AttributeTable;
use tree::LayerTree;

const CONTAINER: &str = "map";

/// O'ng paneldagi obyekt.
#[derive(Clone, PartialEq)]
pub struct Selection {
    pub layer: Layer,
    pub schema: Vec<yergis_core::Field>,
    /// `None` – hali saqlanmagan yangi obyekt.
    pub id: Option<i64>,
    pub properties: Map<String, Value>,
    pub geometry: Value,
    pub revision: Option<String>,
    pub editing: bool,
    /// Shakl xaritada tahrirga ochilganmi.
    pub reshaping: bool,
    pub area: Option<f64>,
    pub length: Option<f64>,
}

/// Xaritadagi chizish yoki bosish hozir nima uchun ishlatilmoqda.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Yangi obyekt chizish.
    Draw(GeometryKind),
    /// Faqat o'lchash, saqlanmaydi.
    Measure(GeometryKind),
    /// Tanlangan obyektni kesuvchi chiziq.
    Split,
    /// Tanlangan obyektga qo'shiladigan obyektni bosish.
    Merge,
}

/// Xarita sahifasining holati va amallari.
#[derive(Clone, Copy)]
pub struct MapState {
    app: App,
    /// Daraxtda tanlangan qatlam: chizish va jadval shu qatlam bilan ishlaydi.
    pub active: RwSignal<Option<i64>>,
    pub selection: RwSignal<Option<Selection>>,
    pub tool: RwSignal<Option<Tool>>,
    pub measure: RwSignal<Option<Measure>>,
    pub print_open: RwSignal<bool>,
    pub table_open: RwSignal<bool>,
}

impl MapState {
    pub fn active_layer(self) -> Option<Layer> {
        let id = self.active.get()?;
        self.app
            .layers
            .with(|layers| layers.iter().find(|layer| layer.id == id && layer.geometry.is_some()).cloned())
    }

    fn layer(self, id: i64) -> Option<Layer> {
        self.app.layers.with_untracked(|layers| layers.iter().find(|layer| layer.id == id).cloned())
    }

    pub fn zoom_to_layer(self, id: i64) {
        self.app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{id}/schema")).await?;
            let Some([west, south, east, north]) = schema.extent else {
                return Err("qatlam hali bo'sh".into());
            };
            bridge::fit_bounds([west, south, east, north]);
            Ok(())
        });
    }

    pub fn select(self, layer_id: i64, feature_id: i64, zoom: bool) {
        let Some(layer) = self.layer(layer_id) else { return };
        self.app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{layer_id}/schema")).await?;
            let feature: Feature = api::get(&format!("/layers/{layer_id}/features/{feature_id}")).await?;
            self.stop_tool();
            bridge::highlight(Some(&feature.geometry));
            if let Some(bounds) = bounds(&feature.geometry).filter(|_| zoom) {
                bridge::fit_bounds(bounds);
            }
            self.active.set(Some(layer_id));
            self.selection.set(Some(Selection {
                layer,
                schema: schema.fields,
                id: feature.id,
                properties: feature.properties,
                geometry: feature.geometry,
                revision: feature.revision,
                editing: false,
                reshaping: false,
                area: feature.area,
                length: feature.length,
            }));
            Ok(())
        });
    }

    pub fn close(self) {
        self.stop_tool();
        bridge::highlight(None);
        self.selection.set(None);
    }

    /// Chizishni to'xtatadi, tanlangan obyekt esa qoladi.
    pub fn stop_tool(self) {
        bridge::stop_draw();
        self.tool.set(None);
        self.measure.set(None);
    }

    pub fn start_tool(self, tool: Tool) {
        let layer_id = self.active.get_untracked();
        match tool {
            Tool::Draw(shape) => {
                self.close();
                bridge::start_draw(shape, layer_id);
            }
            Tool::Measure(shape) => {
                self.close();
                bridge::start_draw(shape, None);
            }
            Tool::Split => {
                self.stop_tool();
                bridge::start_draw(GeometryKind::Line, layer_id);
            }
            Tool::Merge => self.stop_tool(),
        }
        self.tool.set(Some(tool));
    }

    /// Shakl chizib bo'lingach, atributlar oynasini ochadi.
    fn finish_drawing(self) {
        self.tool.set(None);
        let Some(layer) = self.active.get_untracked().and_then(|id| self.layer(id)) else { return };
        self.app.run(async move {
            let schema: LayerSchema = api::get(&format!("/layers/{}/schema", layer.id)).await?;
            self.selection.set(Some(Selection {
                layer,
                schema: schema.fields,
                id: None,
                properties: Map::new(),
                geometry: Value::Null,
                revision: None,
                editing: true,
                reshaping: true,
                area: None,
                length: None,
            }));
            Ok(())
        });
    }

    fn on_change(self) {
        let measured = bridge::current_geometry().map(|geometry| measure(&geometry));
        self.measure.set(measured.filter(|measure| measure.length > 0.0));
    }

    fn on_click(self, hits: &[(i64, i64)]) {
        if self.tool.get_untracked() == Some(Tool::Merge) {
            let current =
                self.selection.with_untracked(|selection| selection.as_ref().map(|s| (s.layer.id, s.id)));
            // Boshqa qatlam ustini yopib turgan bo'lsa ham, shu qatlamdagi obyekt olinadi.
            let other = hits.iter().find(|(layer_id, id)| {
                current.is_some_and(|(layer, own)| layer == *layer_id && own != Some(*id))
            });
            if let Some((_, id)) = other {
                self.merge(*id);
            }
            return;
        }
        match hits.first() {
            Some((layer_id, feature_id)) => self.select(*layer_id, *feature_id, false),
            None => self.close(),
        }
    }

    fn on_drawn(self) {
        match self.tool.get_untracked() {
            Some(Tool::Draw(_)) => self.finish_drawing(),
            Some(Tool::Split) => self.split(),
            // O'lchov ekranda qoladi, foydalanuvchi uni surib aniqlashtirishi mumkin.
            _ => {}
        }
    }

    fn split(self) {
        let (Some(Selection { layer, id: Some(id), revision, .. }), Some(line)) =
            (self.selection.get_untracked(), bridge::current_geometry())
        else {
            return;
        };
        self.stop_tool();
        self.app.run(async move {
            let request = SplitRequest { line, revision };
            let path = format!("/layers/{}/features/{id}/split", layer.id);
            let ids: Vec<i64> = api::post(&path, &request).await?;
            self.app.reload_layers().await?;
            self.app.notify(&format!("{} ta obyektga bo'lindi", ids.len()));
            self.select(layer.id, id, false);
            Ok(())
        });
    }

    fn merge(self, other: i64) {
        let Some(Selection { layer, id: Some(id), revision, .. }) = self.selection.get_untracked() else {
            return;
        };
        self.app.run(async move {
            let layer_id = layer.id;
            let request = MergeRequest { with: vec![other], revision };
            let _: Feature = api::post(&format!("/layers/{layer_id}/features/{id}/merge"), &request).await?;
            self.stop_tool();
            self.app.reload_layers().await?;
            self.app.notify("Birlashtirildi");
            self.select(layer_id, id, false);
            Ok(())
        });
    }

    pub fn start_editing(self) {
        self.selection.update(|selection| {
            if let Some(selection) = selection {
                selection.editing = true;
                selection.reshaping =
                    bridge::edit_geometry(&selection.geometry, selection.layer.id, selection.id);
                if selection.reshaping {
                    bridge::highlight(None);
                }
            }
        });
    }

    pub fn save(self, properties: Map<String, Value>) {
        let Some(selection) = self.selection.get_untracked() else { return };
        let geometry = if selection.reshaping { bridge::current_geometry() } else { None };
        self.app.run(async move {
            let layer_id = selection.layer.id;
            let path = format!("/layers/{layer_id}/features");
            let input = FeatureInput { geometry, properties, revision: selection.revision };
            let saved: Feature = match selection.id {
                Some(id) => api::put(&format!("{path}/{id}"), &input).await?,
                None => api::post(&path, &input).await?,
            };
            self.app.reload_layers().await?;
            self.app.notify("Saqlandi");
            if let Some(id) = saved.id {
                self.select(layer_id, id, false);
            }
            Ok(())
        });
    }

    pub fn delete(self) {
        let Some(Selection { layer, id: Some(id), revision, .. }) = self.selection.get_untracked() else {
            return;
        };
        self.app.run(async move {
            let revision = revision.unwrap_or_default();
            api::delete(&format!("/layers/{}/features/{id}?revision={revision}", layer.id)).await?;
            self.close();
            self.app.notify("O'chirildi");
            self.app.reload_layers().await
        });
    }
}

impl MapState {
    /// Tarixdagi holatni tiklab, obyektni xaritada ko'rsatadi.
    pub fn restore(self, layer_id: i64, entry_id: i64) {
        self.app.run(async move {
            let path = format!("/layers/{layer_id}/history/{entry_id}/restore");
            let feature: Feature = api::post(&path, &()).await?;
            self.app.reload_layers().await?;
            self.app.notify("Tiklandi");
            if let Some(id) = feature.id {
                self.select(layer_id, id, true);
            }
            Ok(())
        });
    }
}

/// `GeoJSON` geometriyasining qamrovi.
fn bounds(geometry: &Value) -> Option<[f64; 4]> {
    fn visit(value: &Value, bounds: &mut Option<[f64; 4]>) {
        let Some(items) = value.as_array() else { return };
        if let (Some(x), Some(y)) =
            (items.first().and_then(Value::as_f64), items.get(1).and_then(Value::as_f64))
        {
            let [west, south, east, north] = bounds.unwrap_or([x, y, x, y]);
            *bounds = Some([west.min(x), south.min(y), east.max(x), north.max(y)]);
        } else {
            items.iter().for_each(|item| visit(item, bounds));
        }
    }
    let mut result = None;
    visit(geometry.get("coordinates")?, &mut result);
    result
}

#[component]
pub fn MapPage() -> impl IntoView {
    let app = App::get();
    let map = MapState {
        app,
        active: RwSignal::new(None),
        selection: RwSignal::new(None),
        tool: RwSignal::new(None),
        measure: RwSignal::new(None),
        print_open: RwSignal::new(false),
        table_open: RwSignal::new(false),
    };
    provide_context(map);
    let cursor = RwSignal::new(None::<[f64; 3]>);
    let created = RwSignal::new(false);

    app.run(async move {
        let config: ClientConfig = api::get("/config").await?;
        let on_event = move |event| match event {
            MapEvent::Move(position) => cursor.set(Some(position)),
            MapEvent::Click(hits) => map.on_click(&hits),
            MapEvent::Drawn => map.on_drawn(),
            MapEvent::Change => map.on_change(),
        };
        app.attribution
            .set(config.basemap.as_ref().map(|basemap| basemap.attribution.clone()).unwrap_or_default());
        bridge::create_map(CONTAINER, config.basemap.as_ref(), on_event);
        created.set(true);
        Ok(())
    });
    Effect::new(move || {
        let nodes = app.layers.with(|layers| app.hidden.with(|hidden| flatten(layers, hidden)));
        if created.get() {
            bridge::set_layers(nodes.iter().filter(|node| node.shown).map(|node| &node.layer));
        }
    });
    // Tizimdan chiqilganda ko'rish huquqi yo'qolgan obyekt ekranda qolmasin.
    Effect::new(move || {
        let lost = map.selection.with_untracked(|selection| {
            let id = selection.as_ref().map(|selection| selection.layer.id);
            app.layers.with(|layers| id.is_some_and(|id| !layers.iter().any(|layer| layer.id == id)))
        });
        if lost {
            map.close();
        }
    });
    Effect::new(move || {
        map.table_open.track();
        request_animation_frame(bridge::resize);
    });

    view! {
        <div class="workspace">
            <LayerTree/>
            <section class="stage">
                <div id=CONTAINER class="map"></div>
                <DrawToolbar/>
                <output class="cursor">
                    {move || cursor.get().map(|[x, y, zoom]| format!("{y:.5}, {x:.5}   z{zoom:.1}"))}
                </output>
            </section>
            <FeaturePanel/>
            <Show when=move || map.table_open.get() && map.active_layer().is_some()><AttributeTable/></Show>
            <Show when=move || map.print_open.get()><print::PrintDialog/></Show>
        </div>
    }
}

/// Kichik qiymatlar metrda, kattalari gektar va kilometrda.
pub fn describe_measure(length: Option<f64>, area: Option<f64>) -> String {
    let length = length.map(|metres| {
        if metres < 1_000.0 { format!("{metres:.2} m") } else { format!("{:.3} km", metres / 1_000.0) }
    });
    let area = area.map(|square| {
        if square < 10_000.0 { format!("{square:.2} m²") } else { format!("{:.4} ga", square / 10_000.0) }
    });
    match (area, length) {
        (Some(area), Some(length)) => format!("{area}, perimetri {length}"),
        (area, length) => area.or(length).unwrap_or_default(),
    }
}

#[component]
fn DrawToolbar() -> impl IntoView {
    let map: MapState = expect_context();
    let tilted = RwSignal::new(false);
    let shapes = move || {
        let layer = map.active_layer().filter(|layer| layer.can_edit)?;
        Some(match layer.geometry? {
            GeometryKind::Mixed => vec![GeometryKind::Point, GeometryKind::Line, GeometryKind::Polygon],
            kind => vec![kind],
        })
    };
    let button = move |tool: Tool, label: String| {
        view! {
            <button aria-pressed=move || (map.tool.get() == Some(tool)).to_string()
                on:click=move |_| map.start_tool(tool)>{label}</button>
        }
    };
    let hint = move || {
        let text = match map.tool.get()? {
            Tool::Draw(GeometryKind::Point | GeometryKind::Mixed) => "Xaritada joyni bosing",
            Tool::Draw(GeometryKind::Line) | Tool::Measure(GeometryKind::Line) => {
                "Nuqtalarni bosing, oxirgi nuqtani yana bosib tugating"
            }
            Tool::Draw(GeometryKind::Polygon) | Tool::Measure(_) => {
                "Burchaklarni bosing, birinchi nuqtani bosib yoping"
            }
            Tool::Split => "Obyektni kesib o'tadigan chiziq chizing, oxirgi nuqtani yana bosib tugating",
            Tool::Merge => "Qo'shiladigan obyektni bosing",
        };
        Some(text)
    };
    let measured = move || {
        map.measure.get().map(|Measure { length, area }| {
            // Chiziq ham, poligon ham "yuza" beradi; chiziqniki ma'nosiz.
            let is_area = area > 0.0;
            format!("≈ {}", describe_measure(Some(length), is_area.then_some(area)))
        })
    };
    let toggle_tilt = move |_| {
        tilted.update(|tilted| *tilted = !*tilted);
        bridge::set_tilt(tilted.get_untracked());
    };
    view! {
        <div class="toolbar">
            {move || shapes().map(|shapes| {
                let buttons = shapes.into_iter().map(|shape| button(Tool::Draw(shape), format!("{} chizish", shape.label())));
                buttons.collect_view()
            })}
            {button(Tool::Measure(GeometryKind::Line), "Masofa".into())}
            {button(Tool::Measure(GeometryKind::Polygon), "Maydon".into())}
            <button aria-pressed=move || tilted.get().to_string() on:click=toggle_tilt>"3D"</button>
            <button on:click=move |_| map.print_open.set(true)>"Chop etish"</button>
            {move || measured().map(|text| view! { <output class="hint measure">{text}</output> })}
            {move || hint().map(|text| view! {
                <button on:click=move |_| map.stop_tool()>"Bekor qilish"</button>
                <span class="hint">{text}</span>
            })}
        </div>
    }
}
