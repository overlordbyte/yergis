//! `static/bridge.js` bilan bog'lanish.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use yergis_core::{Basemap, CategoryStyle, GeometryKind, Layer};

#[wasm_bindgen(raw_module = "./bridge.js")]
extern "C" {
    fn init(container: &str, basemap: &str, emit: &Closure<dyn Fn(String, String)>);
    #[wasm_bindgen(js_name = setLayers)]
    fn set_layers_json(json: &str);
    #[wasm_bindgen(js_name = highlight)]
    fn highlight_json(json: Option<&str>);
    #[wasm_bindgen(js_name = fitBounds)]
    fn fit_bounds_array(bounds: Vec<f64>);
    #[wasm_bindgen(js_name = startDraw)]
    fn start_draw_mode(mode: &str, layer_id: Option<f64>);
    #[wasm_bindgen(js_name = editGeometry)]
    fn edit_geometry_json(json: &str, layer_id: f64, feature_id: Option<f64>) -> bool;
    #[wasm_bindgen(js_name = currentGeometry)]
    fn current_geometry_json() -> Option<String>;
    #[wasm_bindgen(js_name = stopDraw)]
    pub fn stop_draw();
    pub fn resize();
    #[wasm_bindgen(js_name = setTilt)]
    pub fn set_tilt(enabled: bool);
    #[wasm_bindgen(js_name = setBasemap)]
    pub fn set_basemap(shown: bool);
    #[wasm_bindgen(js_name = zoomBy)]
    pub fn zoom_by(steps: f64);
    #[wasm_bindgen(js_name = setRoute)]
    fn set_route_json(line: Option<&str>, stops: &str);
    /// Boshlang'ich ko'rinish.
    pub fn home();
    /// Oldingi (-1) yoki keyingi (1) ko'rinish.
    pub fn travel(step: i32);
    #[wasm_bindgen(js_name = snapshot)]
    async fn snapshot_json() -> JsValue;
}

/// Xaritadan keladigan hodisalar.
pub enum MapEvent {
    /// Kursor ostidagi uzunlik va kenglik.
    Move([f64; 2]),
    /// Markaz (uzunlik, kenglik) va masshtab.
    View([f64; 3]),
    /// Bosilgan joy: uzunlik va kenglik. `Click` dan oldin keladi.
    Press([f64; 2]),
    /// O'ng tugma: ekrandagi x, y va uzunlik, kenglik.
    Menu([f64; 4]),
    /// Bosilgan joydagi obyektlar (qatlam va obyekt raqami), eng tepadagisi birinchi.
    Click(Vec<(i64, i64)>),
    /// Yangi shakl chizib bo'lindi.
    Drawn,
    /// Chizilayotgan shakl o'zgardi.
    Change,
}

impl MapEvent {
    fn parse(kind: &str, payload: &str) -> Option<Self> {
        match kind {
            "move" => serde_json::from_str(payload).ok().map(Self::Move),
            "view" => serde_json::from_str(payload).ok().map(Self::View),
            "press" => serde_json::from_str(payload).ok().map(Self::Press),
            "menu" => serde_json::from_str(payload).ok().map(Self::Menu),
            "click" => serde_json::from_str(payload).ok().map(Self::Click),
            "drawn" => Some(Self::Drawn),
            "change" => Some(Self::Change),
            _ => None,
        }
    }
}

pub fn create_map(container: &str, basemap: Option<&Basemap>, on_event: impl Fn(MapEvent) + 'static) {
    let emit = Closure::new(move |kind: String, payload: String| {
        if let Some(event) = MapEvent::parse(&kind, &payload) {
            on_event(event);
        }
    });
    let basemap = serde_json::to_string(&basemap).unwrap_or_else(|_| "null".into());
    init(container, &basemap, &emit);
    // Xarita sahifa yopilguncha yashaydi, hodisalar ham.
    emit.forget();
}

#[derive(Serialize)]
struct MapLayer<'a> {
    id: i64,
    name: &'a str,
    version: i64,
    /// Shakl turi yoki `raster`.
    geometry: &'static str,
    color: &'a str,
    opacity: f64,
    size: f64,
    min_zoom: i32,
    max_zoom: i32,
    label_field: Option<&'a str>,
    height_field: Option<&'a str>,
    category: Option<&'a CategoryStyle>,
}

/// Ko'rinadigan qatlamlar, yuqoridan pastga.
pub fn set_layers<'a>(layers: impl Iterator<Item = &'a Layer>) {
    let layers: Vec<MapLayer> = layers
        .filter_map(|layer| {
            Some(MapLayer {
                geometry: if layer.is_raster { "raster" } else { layer.geometry?.as_str() },
                id: layer.id,
                name: &layer.name,
                version: layer.version,
                color: &layer.style.color,
                opacity: layer.style.opacity,
                size: layer.style.size,
                min_zoom: layer.min_zoom,
                max_zoom: layer.max_zoom,
                label_field: layer.style.label_field.as_deref(),
                height_field: layer.style.height_field.as_deref(),
                category: layer.style.category.as_ref(),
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

/// Marshrut chizig'i va tartib raqamli nuqtalar; ikkalasi ham bo'lmasa, o'chiriladi.
pub fn set_route(line: Option<&Value>, stops: &[[f64; 2]]) {
    let line = line.map(Value::to_string);
    if let Ok(stops) = serde_json::to_string(stops) {
        set_route_json(line.as_deref(), &stops);
    }
}

pub fn fit_bounds(bounds: [f64; 4]) {
    fit_bounds_array(bounds.to_vec());
}

/// `layer_id` – nuqtalari yopishtiriladigan qatlam.
pub fn start_draw(shape: GeometryKind, layer_id: Option<i64>) {
    let mode = match shape {
        GeometryKind::Point | GeometryKind::Mixed => "point",
        GeometryKind::Line => "linestring",
        GeometryKind::Polygon => "polygon",
    };
    // JavaScript soni 2^53 gacha aniq, raqamlar undan ancha kichik.
    start_draw_mode(mode, layer_id.map(|id| id as f64));
}

/// Shaklni tahrirga ochib bo'lmasa (aralash to'plam), `false`.
pub fn edit_geometry(geometry: &Value, layer_id: i64, feature_id: Option<i64>) -> bool {
    edit_geometry_json(&geometry.to_string(), layer_id as f64, feature_id.map(|id| id as f64))
}

/// Xaritaning hozirgi ko'rinishi.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Snapshot {
    /// `data:` manzilidagi PNG.
    pub image: String,
    /// Rasm kengligi yerda, metr.
    pub width: f64,
    /// Eni bo'yiga nisbatan.
    pub aspect: f64,
}

pub async fn snapshot() -> Option<Snapshot> {
    serde_json::from_str(&snapshot_json().await.as_string()?).ok()
}

pub fn current_geometry() -> Option<Value> {
    serde_json::from_str(&current_geometry_json()?).ok()
}
