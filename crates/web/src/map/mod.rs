//! Xarita sahifasi: qatlamlar daraxti, chizish, obyekt paneli va atributlar jadvali.

mod editor;
mod history;
mod table;
mod tree;

use leptos::prelude::*;
use serde_json::{Map, Value};
use yergis_core::{ClientConfig, Feature, FeatureInput, GeometryKind, Layer, LayerSchema};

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
}

/// Xarita sahifasining holati va amallari.
#[derive(Clone, Copy)]
pub struct MapState {
    app: App,
    /// Daraxtda tanlangan qatlam: chizish va jadval shu qatlam bilan ishlaydi.
    pub active: RwSignal<Option<i64>>,
    pub selection: RwSignal<Option<Selection>>,
    /// Hozir chizilayotgan shakl turi.
    pub drawing: RwSignal<Option<GeometryKind>>,
    pub table_open: RwSignal<bool>,
}

impl MapState {
    pub fn active_layer(self) -> Option<Layer> {
        let id = self.active.get()?;
        self.app
            .layers
            .with(|layers| layers.iter().find(|layer| layer.id == id && !layer.is_group()).cloned())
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
            bridge::stop_draw();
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
            }));
            Ok(())
        });
    }

    pub fn close(self) {
        bridge::stop_draw();
        bridge::highlight(None);
        self.drawing.set(None);
        self.selection.set(None);
    }

    pub fn draw(self, shape: GeometryKind) {
        self.close();
        self.drawing.set(Some(shape));
        bridge::start_draw(shape);
    }

    /// Shakl chizib bo'lingach, atributlar oynasini ochadi.
    fn finish_drawing(self) {
        self.drawing.set(None);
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
            }));
            Ok(())
        });
    }

    pub fn start_editing(self) {
        self.selection.update(|selection| {
            if let Some(selection) = selection {
                selection.editing = true;
                selection.reshaping = bridge::edit_geometry(&selection.geometry);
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
        drawing: RwSignal::new(None),
        table_open: RwSignal::new(false),
    };
    provide_context(map);
    let cursor = RwSignal::new(None::<[f64; 3]>);
    let created = RwSignal::new(false);

    app.run(async move {
        let config: ClientConfig = api::get("/config").await?;
        let on_event = move |event| match event {
            MapEvent::Move(position) => cursor.set(Some(position)),
            MapEvent::Click(Some((layer_id, feature_id))) => map.select(layer_id, feature_id, false),
            MapEvent::Click(None) => map.close(),
            MapEvent::Drawn => map.finish_drawing(),
        };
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
        </div>
    }
}

#[component]
fn DrawToolbar() -> impl IntoView {
    let map: MapState = expect_context();
    let shapes = move || {
        let layer = map.active_layer().filter(|layer| layer.can_edit)?;
        Some(match layer.geometry? {
            GeometryKind::Mixed => vec![GeometryKind::Point, GeometryKind::Line, GeometryKind::Polygon],
            kind => vec![kind],
        })
    };
    let hint = move || {
        map.drawing.get().map(|shape| match shape {
            GeometryKind::Point | GeometryKind::Mixed => "Xaritada joyni bosing",
            GeometryKind::Line => "Nuqtalarni bosing, oxirgi nuqtani yana bosib tugating",
            GeometryKind::Polygon => "Burchaklarni bosing, birinchi nuqtani bosib yoping",
        })
    };
    view! {
        <div class="toolbar">
            {move || shapes().map(|shapes| shapes.into_iter().map(|shape| view! {
                <button aria-pressed=move || (map.drawing.get() == Some(shape)).to_string()
                    on:click=move |_| map.draw(shape)>{shape.label()} " chizish"</button>
            }).collect_view())}
            <Show when=move || map.drawing.get().is_some()>
                <button on:click=move |_| map.close()>"Bekor qilish"</button>
                <span class="hint">{hint}</span>
            </Show>
        </div>
    }
}
