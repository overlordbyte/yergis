//! Xarita va uning holati: tanlash, chizish, o'lchash.

mod attachments;
pub mod browser;
pub mod contents;
mod history;
pub mod object;
mod route;
pub mod search;
pub mod table;
pub mod toolbox;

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
    ui::grouped,
};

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
    /// Marshrut nuqtalarini bosish.
    Route,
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
    /// Marshrut nuqtalari: uzunlik va kenglik.
    pub stops: RwSignal<Vec<[f64; 2]>>,
    pub table_open: RwSignal<bool>,
    /// Jadvalda o'chirilgan obyektlar ko'rsatilyaptimi.
    pub deleted_open: RwSignal<bool>,
    /// O'ng tugma bosilgan joy: ekrandagi x, y va uzunlik, kenglik.
    pub menu: RwSignal<Option<[f64; 4]>>,
    pub basemap_shown: RwSignal<bool>,
    pub tilted: RwSignal<bool>,
    /// Kursor ostidagi uzunlik va kenglik.
    pub cursor: RwSignal<Option<[f64; 2]>>,
    /// Xarita markazi va masshtabi.
    pub view: RwSignal<Option<[f64; 3]>>,
}

impl MapState {
    pub fn provide(app: App) -> Self {
        let map = Self {
            app,
            active: RwSignal::new(None),
            selection: RwSignal::new(None),
            tool: RwSignal::new(None),
            measure: RwSignal::new(None),
            stops: RwSignal::new(Vec::new()),
            table_open: RwSignal::new(false),
            deleted_open: RwSignal::new(false),
            menu: RwSignal::new(None),
            basemap_shown: RwSignal::new(true),
            tilted: RwSignal::new(false),
            cursor: RwSignal::new(None),
            view: RwSignal::new(None),
        };
        provide_context(map);
        map
    }

    pub fn active_layer_untracked(self) -> Option<Layer> {
        untrack(|| self.active_layer())
    }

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
            Tool::Route => self.close(),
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
        if self.tool.get_untracked() == Some(Tool::Route) {
            return;
        }
        // Qatlamlar ustma-ust tushsa, panelda tanlangan qatlamning obyekti ustun turadi.
        let active = self.active.get_untracked();
        let hit = hits.iter().find(|(layer_id, _)| Some(*layer_id) == active).or(hits.first());
        match hit {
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
pub fn MapCanvas() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let created = RwSignal::new(false);

    app.run(async move {
        let config: ClientConfig = api::get("/config").await?;
        let on_event = move |event| match event {
            MapEvent::Move(position) => map.cursor.set(Some(position)),
            MapEvent::View(view) => map.view.set(Some(view)),
            MapEvent::Press(point) => {
                if map.tool.get_untracked() == Some(Tool::Route) {
                    map.stops.update(|stops| stops.push(point));
                }
            }
            MapEvent::Menu(place) => map.menu.set(Some(place)),
            MapEvent::Click(hits) => map.on_click(&hits),
            MapEvent::Drawn => map.on_drawn(),
            MapEvent::Change => map.on_change(),
        };
        app.version.set(format!("YerGIS {}", config.version));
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
        let is_shown = map.basemap_shown.get();
        if created.get() {
            bridge::set_basemap(is_shown);
        }
    });
    Effect::new(move || {
        let is_tilted = map.tilted.get();
        if created.get() {
            bridge::set_tilt(is_tilted);
        }
    });
    view! { <div id=CONTAINER class="map"></div> }
}

/// Kichik qiymatlar metrda, kattalari gektar va kilometrda.
///
/// Tuman va undan katta hududda gektar o'qib bo'lmaydigan uzun songa aylanadi, shuning uchun u km² da.
pub fn describe_measure(length: Option<f64>, area: Option<f64>) -> String {
    let length = length.map(|metres| match metres {
        ..1_000.0 => format!("{metres:.2} m"),
        ..100_000.0 => format!("{:.3} km", metres / 1_000.0),
        _ => format!("{} km", grouped(metres / 1_000.0)),
    });
    let area = area.map(|square| match square {
        ..10_000.0 => format!("{square:.2} m²"),
        ..10_000_000.0 => format!("{:.4} ga", square / 10_000.0),
        ..1_000_000_000.0 => format!("{:.2} km²", square / 1_000_000.0),
        _ => format!("{} km²", grouped(square / 1_000_000.0)),
    });
    match (area, length) {
        (Some(area), Some(length)) => format!("{area}, perimetri {length}"),
        (area, length) => area.or(length).unwrap_or_default(),
    }
}
