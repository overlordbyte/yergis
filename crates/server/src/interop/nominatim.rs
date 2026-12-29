//! Nominatim ko'rinishidagi geokodlash: QGIS, geopy, Leaflet va boshqa ko'p dasturlar shuni biladi.

use axum::{
    Json, Router,
    extract::{Query, State, rejection::QueryRejection},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use yergis_core::SearchHit;

use crate::{
    auth::Principal,
    error::{Error, Result},
    features::search,
    state::AppState,
};

const DEFAULT_LIMIT: usize = 10;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/search", get(forward))
        .route("/search.php", get(forward))
        .route("/reverse", get(backward))
        .route("/reverse.php", get(backward))
}

#[derive(Deserialize)]
struct Forward {
    q: String,
    limit: Option<usize>,
    format: Option<String>,
}

async fn forward(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<Forward>, QueryRejection>,
) -> Result<Json<Vec<Value>>> {
    let Query(Forward { q, limit, format }) = query?;
    ensure_json(format.as_deref())?;
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, search::MAX_HITS);
    let hits = search::find(&state.pool, &principal, &q, limit).await?;
    Ok(Json(hits.iter().map(place).collect()))
}

#[derive(Deserialize)]
struct Backward {
    lat: f64,
    lon: f64,
    format: Option<String>,
}

async fn backward(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<Backward>, QueryRejection>,
) -> Result<Json<Value>> {
    let Query(Backward { lat, lon, format }) = query?;
    ensure_json(format.as_deref())?;
    let hits = search::around(&state.pool, &principal, [lon, lat], None).await?;
    Ok(Json(hits.first().map_or_else(|| json!({ "error": "Unable to geocode" }), place)))
}

fn ensure_json(format: Option<&str>) -> Result<()> {
    match format {
        None | Some("json" | "jsonv2") => Ok(()),
        Some(_) => Err(Error::bad_request("format faqat json yoki jsonv2")),
    }
}

/// Nominatim koordinatalarni matn qilib beradi.
fn place(hit: &SearchHit) -> Value {
    let [west, south, east, north] = hit.extent.map(|number| number.to_string());
    json!({
        "place_id": format!("{}-{}", hit.layer_id, hit.feature_id),
        "licence": "",
        "lat": hit.location[1].to_string(),
        "lon": hit.location[0].to_string(),
        "name": hit.text,
        "display_name": format!("{}, {}", hit.text, hit.layer_title),
        "category": "yergis",
        "type": hit.layer_title,
        "importance": hit.score,
        "boundingbox": [south, north, west, east],
        "address": { "name": hit.text },
    })
}
