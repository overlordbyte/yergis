use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Yo'llar qatlami bo'yicha marshrut so'rovi.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteRequest {
    pub layer_id: i64,
    /// Uzunlik va kenglik, o'tish tartibida.
    pub stops: Vec<[f64; 2]>,
    /// Tezlik ustuni, km/soat. Berilsa eng tez, aks holda eng qisqa yo'l topiladi.
    #[serde(default)]
    pub speed_field: Option<String>,
    /// Bir tomonlama harakat ustuni: OSM `oneway` yoki Geofabrik belgilari.
    #[serde(default)]
    pub direction_field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    /// `GeoJSON` chiziq.
    pub geometry: Value,
    pub meters: f64,
    /// Faqat tezlik ustuni berilganda.
    pub seconds: Option<f64>,
    pub legs: Vec<RouteLeg>,
}

/// Ikki qo'shni nuqta orasi.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RouteLeg {
    pub meters: f64,
    pub seconds: Option<f64>,
}
