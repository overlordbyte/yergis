//! `GeocodeServer`: ArcGIS dasturlarida manzil qidirish (Locator).

use axum::{
    Form, Json, Router,
    extract::{State, rejection::FormRejection},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use yergis_core::SearchHit;

use super::{EsriResult, geometry::parse_srid, spatial_reference};
use crate::{
    auth::Principal,
    error::{Error, Result},
    features::search,
    layers::publish::{WEB_MERCATOR, WGS84},
    state::AppState,
};

pub const NAME: &str = "Qidiruv";
const MAX_BATCH: usize = 200;
const EARTH_RADIUS: f64 = 6_378_137.0;

pub fn routes() -> Router<AppState> {
    let path = |operation: &str| format!("/services/{NAME}/GeocodeServer{operation}");
    Router::new()
        .route(&path(""), get(describe).post(describe))
        .route(&path("/findAddressCandidates"), get(candidates).post(candidates))
        .route(&path("/suggest"), get(suggest).post(suggest))
        .route(&path("/reverseGeocode"), get(reverse).post(reverse))
        .route(&path("/geocodeAddresses"), get(batch).post(batch))
}

async fn describe() -> Json<Value> {
    let text = |name: &str| json!({ "name": name, "type": "esriFieldTypeString", "alias": name, "required": false, "length": 500 });
    Json(json!({
        "currentVersion": super::VERSION,
        "serviceDescription": "YerGIS qatlamlari bo'yicha joy qidirish",
        "addressFields": [text("SingleLine")],
        "singleLineAddressField": text("SingleLine"),
        "candidateFields": [
            { "name": "Score", "type": "esriFieldTypeDouble", "alias": "Score", "required": false },
            text("Match_addr"), text("Addr_type"),
        ],
        "spatialReference": spatial_reference(WGS84),
        "locatorProperties": {
            "MaxBatchSize": MAX_BATCH, "SuggestedBatchSize": MAX_BATCH, "isAGSGeocodeService": true,
        },
        "capabilities": "Geocode,ReverseGeocode,Suggest",
    }))
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Parameters {
    #[serde(alias = "SingleLine", alias = "Single Line Input", alias = "Address")]
    single_line: String,
    magic_key: String,
    text: String,
    location: String,
    distance: String,
    addresses: String,
    max_locations: String,
    max_suggestions: String,
    #[serde(rename = "outSR")]
    out_sr: String,
}

type FormResult = Result<Form<Parameters>, FormRejection>;

impl Parameters {
    fn output_srid(&self) -> Result<i32> {
        Ok(parse_srid(&self.out_sr)?.unwrap_or(WGS84))
    }
}

async fn candidates(State(state): State<AppState>, principal: Principal, form: FormResult) -> EsriResult {
    let Form(form) = form?;
    let srid = form.output_srid()?;
    let hits = match parse_key(&form.magic_key) {
        Some((layer_id, feature_id)) => search::by_id(&state.pool, &principal, layer_id, feature_id).await?,
        None => search::find(&state.pool, &principal, &form.single_line, count(&form.max_locations)).await?,
    };
    let candidates: Vec<Value> = hits.iter().map(|hit| candidate(hit, srid)).collect();
    Ok(Json(json!({ "spatialReference": spatial_reference(srid), "candidates": candidates })))
}

async fn suggest(State(state): State<AppState>, principal: Principal, form: FormResult) -> EsriResult {
    let Form(form) = form?;
    let hits = search::find(&state.pool, &principal, &form.text, count(&form.max_suggestions)).await?;
    let suggestions: Vec<Value> = hits
        .iter()
        .map(|hit| {
            json!({
                "text": address(hit),
                "magicKey": format!("{}-{}", hit.layer_id, hit.feature_id),
                "isCollection": false,
            })
        })
        .collect();
    Ok(Json(json!({ "suggestions": suggestions })))
}

async fn reverse(State(state): State<AppState>, principal: Principal, form: FormResult) -> EsriResult {
    let Form(form) = form?;
    let srid = form.output_srid()?;
    let point = parse_point(&form.location)?;
    let hits = search::around(&state.pool, &principal, point, form.distance.trim().parse().ok()).await?;
    let hit = hits
        .first()
        .ok_or_else(|| Error::bad_request("Unable to find address for the specified location."))?;
    Ok(Json(json!({
        "address": { "Match_addr": address(hit), "Addr_type": hit.layer_title, "Address": hit.text },
        "location": location(hit, srid),
    })))
}

#[derive(Deserialize)]
struct Batch {
    records: Vec<Record>,
}

#[derive(Deserialize)]
struct Record {
    attributes: Map<String, Value>,
}

/// Jadvaldagi manzillar ro'yxati; topilmagani ham bahosi 0 bilan qaytadi.
async fn batch(State(state): State<AppState>, principal: Principal, form: FormResult) -> EsriResult {
    let Form(form) = form?;
    let srid = form.output_srid()?;
    let Batch { records } =
        serde_json::from_str(&form.addresses).map_err(|_| Error::bad_request("addresses noto'g'ri"))?;
    if records.len() > MAX_BATCH {
        return Err(
            Error::bad_request(format!("bir so'rovda {MAX_BATCH} tadan ko'p manzil bo'lmasin")).into()
        );
    }
    let mut locations = Vec::with_capacity(records.len());
    for Record { attributes } in records {
        let id = attributes.get("OBJECTID").cloned().unwrap_or(Value::Null);
        let text = attributes.get("SingleLine").and_then(Value::as_str).unwrap_or_default();
        let mut found = search::find(&state.pool, &principal, text, 1).await?;
        let mut entry = match found.pop() {
            Some(hit) => candidate(&hit, srid),
            None => json!({ "address": "", "score": 0, "attributes": { "Score": 0, "Status": "U" } }),
        };
        entry["attributes"]["ResultID"] = id;
        locations.push(entry);
    }
    Ok(Json(json!({ "spatialReference": spatial_reference(srid), "locations": locations })))
}

fn count(text: &str) -> usize {
    text.trim().parse().unwrap_or(10).clamp(1, search::MAX_HITS)
}

fn parse_key(key: &str) -> Option<(i64, i64)> {
    let (layer, feature) = key.trim().split_once('-')?;
    Some((layer.parse().ok()?, feature.parse().ok()?))
}

/// `x,y` yoki Esri JSON nuqta, WGS 84 ga o'girilgan.
fn parse_point(text: &str) -> Result<[f64; 2]> {
    let wrong = || Error::bad_request("location noto'g'ri");
    if let Some((x, y)) = text.split_once(',').filter(|_| !text.trim_start().starts_with('{')) {
        return Ok([x.trim().parse().map_err(|_| wrong())?, y.trim().parse().map_err(|_| wrong())?]);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| wrong())?;
    let number = |name: &str| value.get(name).and_then(Value::as_f64).ok_or_else(wrong);
    let [x, y] = [number("x")?, number("y")?];
    let srid = match value.get("spatialReference") {
        Some(reference) if !reference.is_null() => parse_srid(&reference.to_string())?,
        _ => None,
    };
    Ok(if srid == Some(WEB_MERCATOR) {
        let latitude = 2.0 * (y / EARTH_RADIUS).exp().atan() - std::f64::consts::FRAC_PI_2;
        [(x / EARTH_RADIUS).to_degrees(), latitude.to_degrees()]
    } else {
        [x, y]
    })
}

fn project([x, y]: [f64; 2], srid: i32) -> [f64; 2] {
    if srid != WEB_MERCATOR {
        return [x, y];
    }
    let angle = std::f64::consts::FRAC_PI_4 + y.to_radians() / 2.0;
    [x.to_radians() * EARTH_RADIUS, angle.tan().ln() * EARTH_RADIUS]
}

fn address(hit: &SearchHit) -> String {
    format!("{}, {}", hit.text, hit.layer_title)
}

fn location(hit: &SearchHit, srid: i32) -> Value {
    let [x, y] = project(hit.location, srid);
    json!({ "x": x, "y": y, "spatialReference": spatial_reference(srid) })
}

fn candidate(hit: &SearchHit, srid: i32) -> Value {
    let [west, south, east, north] = hit.extent;
    let ([xmin, ymin], [xmax, ymax]) = (project([west, south], srid), project([east, north], srid));
    let score = (hit.score * 1000.0).round() / 10.0;
    json!({
        "address": address(hit),
        "location": location(hit, srid),
        "score": score,
        "attributes": {
            "Score": score, "Status": "M", "Match_addr": address(hit), "Addr_type": hit.layer_title,
        },
        "extent": { "xmin": xmin, "ymin": ymin, "xmax": xmax, "ymax": ymax },
    })
}
