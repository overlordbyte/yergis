//! `static/bridge.js` bilan bog'lanish.

use serde::Serialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use yergis_core::{GeometryKind, Layer};

#[wasm_bindgen(raw_module = "./bridge.js")]
extern "C" {
    fn init(
        container: &str,
        basemap: Option<&str>,
        attribution: &str,
        emit: &Closure<dyn Fn(String, String)>,
    );
    #[wasm_bindgen(js_name = setLayers)]
    fn set_layers_json(json: &str);
    #[wasm_bindgen(js_name = highlight)]
    fn highlight_json(json: Option<&str>);
    #[wasm_bindgen(js_name = fitBounds)]
    fn fit_bounds_array(bounds: Vec<f64>);
    #[wasm_bindgen(js_name = startDraw)]
    fn start_draw_mode(mode: &str);
    #[wasm_bindgen(js_name = editGeometry)]
    fn edit_geometry_json(json: &str) -> bool;
    #[wasm_bindgen(js_name = currentGeometry)]
    fn current_geometry_json() -> Option<String>;
    #[wasm_bindgen(js_name = stopDraw)]
    pub fn stop_draw();
    pub fn resize();
}

/// Xaritadan keladigan hodisalar.
pub enum MapEvent {
    /// Kursor ostidagi uzunlik, kenglik va masshtab.
    Move([f64; 3]),
    /// Bosilgan joydagi obyekt: qatlam va obyekt raqami.
    Click(Option<(i64, i64)>),
    /// Yangi shakl chizib bo'lindi.
    Drawn,
}

impl MapEvent {
    fn parse(kind: &str, payload: &str) -> Option<Self> {
        match kind {
            "move" => serde_json::from_str(payload).ok().map(Self::Move),
            "click" => serde_json::from_str(payload).ok().map(Self::Click),
            "drawn" => Some(Self::Drawn),
            _ => None,
        }
    }
}

pub fn create_map(
    container: &str,
    basemap: Option<&str>,
    attribution: &str,
    on_event: impl Fn(MapEvent) + 'static,
) {
    let emit = Closure::new(move |kind: String, payload: String| {
        if let Some(event) = MapEvent::parse(&kind, &payload) {
            on_event(event);
        }
    });
    init(container, basemap, attribution, &emit);
    // Xarita sahifa yopilguncha yashaydi, hodisalar ham.
    emit.forget();
}

#[derive(Serialize)]
struct MapLayer<'a> {
    id: i64,
    name: &'a str,
    version: i64,
    geometry: GeometryKind,
    color: &'a str,
    opacity: f64,
    size: f64,
    min_zoom: i32,
    max_zoom: i32,
}

/// Ko'rinadigan qatlamlar, yuqoridan pastga.
pub fn set_layers<'a>(layers: impl Iterator<Item = &'a Layer>) {
    let layers: Vec<MapLayer> = layers
        .filter_map(|layer| {
            Some(MapLayer {
                geometry: layer.geometry?,
                id: layer.id,
                name: &layer.name,
                version: layer.version,
                color: &layer.style.color,
                opacity: layer.style.opacity,
                size: layer.style.size,
                min_zoom: layer.min_zoom,
                max_zoom: layer.max_zoom,
            })
        })
        .collect();
    if let Ok(json) = serde_json::to_string(&layers) {
        set_layers_json(&json);
    }
}

pub fn highlight(geometry: Option<&Value>) {
    let json = geometry.filter(|geometry| !geometry.is_null()).map(Value::to_string);
    highlight_json(json.as_deref());
}

pub fn fit_bounds(bounds: [f64; 4]) {
    fit_bounds_array(bounds.to_vec());
}

pub fn start_draw(shape: GeometryKind) {
    start_draw_mode(match shape {
        GeometryKind::Point | GeometryKind::Mixed => "point",
        GeometryKind::Line => "linestring",
        GeometryKind::Polygon => "polygon",
    });
}

/// Ko'p qismli yoki teshikli shakllar uchun `false`.
pub fn edit_geometry(geometry: &Value) -> bool {
    edit_geometry_json(&geometry.to_string())
}

pub fn current_geometry() -> Option<Value> {
    serde_json::from_str(&current_geometry_json()?).ok()
}
