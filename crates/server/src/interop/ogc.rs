//! OGC API – Features (QGIS, GDAL va boshqalar).

use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::{HeaderMap, header},
    response::IntoResponse,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use yergis_core::Feature;

use super::base_url;
use crate::{
    auth::Principal,
    error::{Error, Result},
    features::store::{self, BoundingBox, MAX_PAGE, Selection},
    layers::{LayerRecord, publish::WGS84, record},
    state::AppState,
};

const CRS84: &str = "http://www.opengis.net/def/crs/OGC/1.3/CRS84";
const GEOJSON: &str = "application/geo+json";
const OPENAPI: &str = "application/vnd.oai.openapi+json;version=3.0";
const DEFAULT_LIMIT: i64 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(landing))
        .route("/api", get(api))
        .route("/conformance", get(conformance))
        .route("/collections", get(collections))
        .route("/collections/{name}", get(collection))
        .route("/collections/{name}/items", get(items))
        .route("/collections/{name}/items/{id}", get(item))
}

fn link(href: String, rel: &str, mime: &str) -> Value {
    json!({ "href": href, "rel": rel, "type": mime })
}

pub async fn landing(headers: HeaderMap) -> Json<Value> {
    let base = format!("{}/ogc", base_url(&headers));
    Json(json!({
        "title": "YerGIS",
        "description": "PostGIS qatlamlari",
        "links": [
            link(format!("{base}/"), "self", "application/json"),
            link(format!("{base}/api"), "service-desc", OPENAPI),
            link(format!("{base}/conformance"), "conformance", "application/json"),
            link(format!("{base}/collections"), "data", "application/json"),
        ],
    }))
}

/// OpenAPI tavsifi. QGIS usiz ulanmaydi va bir sahifaning eng katta hajmini shundan biladi.
async fn api(headers: HeaderMap) -> impl IntoResponse {
    let query = |name: &str, schema: Value| json!({ "name": name, "in": "query", "required": false, "schema": schema, "style": "form", "explode": false });
    let path =
        |name: &str| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } });
    let get = |id: &str, summary: &str, parameters: Value| {
        json!({ "get": {
            "operationId": id,
            "summary": summary,
            "parameters": parameters,
            "responses": { "200": { "description": "Natija" } },
        }})
    };
    let limit = json!({ "type": "integer", "minimum": 1, "maximum": MAX_PAGE, "default": DEFAULT_LIMIT });
    let bbox = json!({ "type": "array", "minItems": 4, "maxItems": 4, "items": { "type": "number" } });
    let offset = json!({ "type": "integer", "minimum": 0, "default": 0 });
    let body = json!({
        "openapi": "3.0.3",
        "info": { "title": "YerGIS", "version": env!("CARGO_PKG_VERSION") },
        "servers": [{ "url": format!("{}/ogc", base_url(&headers)) }],
        "paths": {
            "/": get("landing", "Xizmat haqida", json!([])),
            "/conformance": get("conformance", "Mos standartlar", json!([])),
            "/collections": get("collections", "Qatlamlar", json!([])),
            "/collections/{collectionId}": get("collection", "Bitta qatlam", json!([path("collectionId")])),
            "/collections/{collectionId}/items": get("items", "Obyektlar", json!([
                path("collectionId"), query("bbox", bbox), query("limit", limit), query("offset", offset),
            ])),
            "/collections/{collectionId}/items/{featureId}":
                get("item", "Bitta obyekt", json!([path("collectionId"), path("featureId")])),
        },
    });
    ([(header::CONTENT_TYPE, OPENAPI)], body.to_string())
}

async fn conformance() -> Json<Value> {
    Json(json!({ "conformsTo": [
        "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core",
        "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson",
        "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/oas30",
    ]}))
}

fn describe(base: &str, record: &LayerRecord, extent: Option<[f64; 4]>) -> Value {
    let url = format!("{base}/ogc/collections/{}", record.name);
    let mut body = json!({
        "id": record.name,
        "title": record.title,
        "description": record.description,
        "itemType": "feature",
        "crs": [CRS84],
        "links": [
            link(url.clone(), "self", "application/json"),
            link(format!("{url}/items"), "items", GEOJSON),
        ],
    });
    if let Some(extent) = extent {
        body["extent"] = json!({ "spatial": { "bbox": [extent], "crs": CRS84 } });
    }
    body
}

/// Qamrov bu yerda berilmaydi: har bir jadvalni to'liq o'qishga to'g'ri kelardi.
async fn collections(
    State(state): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let base = base_url(&headers);
    let mut entries = Vec::new();
    for record in record::list(&state.pool, &principal).await? {
        if record.is_vector() {
            entries.push(describe(&base, &record, None));
        }
    }
    Ok(Json(json!({
        "collections": entries,
        "links": [link(format!("{base}/ogc/collections"), "self", "application/json")],
    })))
}

async fn collection(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let record = record::find_by_name(&state.pool, &principal, &name).await?;
    let source = record.source(&state.pool).await?;
    let extent = store::extent(&state.pool, &source, WGS84).await?;
    Ok(Json(describe(&base_url(&headers), &record, extent)))
}

#[derive(Deserialize)]
struct ItemsQuery {
    bbox: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn items(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    query: Result<Query<ItemsQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Result<impl IntoResponse> {
    let Query(query) = query?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    let offset = query.offset.unwrap_or(0);
    if limit < 1 || offset < 0 {
        return Err(Error::bad_request("limit musbat, offset manfiy bo'lmasin"));
    }
    let limit = limit.min(MAX_PAGE);
    let source = record::find_by_name(&state.pool, &principal, &name).await?.source(&state.pool).await?;
    let selection = Selection {
        bbox: query.bbox.as_deref().map(|text| BoundingBox::parse(text, WGS84)).transpose()?,
        limit,
        offset,
        ..Selection::default()
    };
    let matched = store::count(&state.pool, &source, &selection).await?;
    let features = store::select(&state.pool, &source, &selection).await?;

    let url = format!("{}/ogc/collections/{name}/items", base_url(&headers));
    let bbox = query.bbox.map(|bbox| format!("&bbox={bbox}")).unwrap_or_default();
    let page =
        |offset: i64, rel: &str| link(format!("{url}?limit={limit}&offset={offset}{bbox}"), rel, GEOJSON);
    let mut links = vec![page(offset, "self")];
    if offset + limit < matched {
        links.push(page(offset + limit, "next"));
    }
    let body = json!({
        "type": "FeatureCollection",
        "numberMatched": matched,
        "numberReturned": features.len(),
        "features": features,
        "links": links,
    });
    Ok(([(header::CONTENT_TYPE, GEOJSON)], body.to_string()))
}

async fn item(
    State(state): State<AppState>,
    principal: Principal,
    Path((name, id)): Path<(String, i64)>,
) -> Result<Json<Feature>> {
    let source = record::find_by_name(&state.pool, &principal, &name).await?.source(&state.pool).await?;
    Ok(Json(store::find(&state.pool, &source, id).await?))
}
