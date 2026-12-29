//! ArcGIS REST `FeatureServer` mosligi: metama'lumot, `query` va tahrirlash.
//!
//! Har bir `YerGIS` qatlami bitta `0` qatlamli alohida servis bo'lib ko'rinadi.

mod edit;
mod geocode;
mod geometry;
mod query;
mod token;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Map, Value, json};
use yergis_core::{Feature, Field, FieldType, GeometryKind, LayerStyle};

use self::geometry::to_esri;
use super::base_url;
use crate::{
    auth::{Principal, policy::Access},
    error::{Error, Result},
    features::store,
    layers::{
        LayerRecord, VectorSource,
        publish::{WEB_MERCATOR, WGS84},
        record,
    },
    state::AppState,
};

const VERSION: f64 = 10.91;
/// Esri 3857 ni shu raqam bilan ataydi.
const ESRI_WEB_MERCATOR: i32 = 102_100;
const PAGE_SIZE: i64 = 2_000;
/// Bazada chegara yo'q, Esri mijozlari esa son kutadi.
const MAX_TEXT_LENGTH: u32 = 65_535;
const TOKEN_REQUIRED: u16 = 499;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/info", get(info).post(info))
        .route("/services", get(services).post(services))
        .route("/services/{name}/FeatureServer", get(service).post(service))
        .route("/services/{name}/FeatureServer/0", get(layer).post(layer))
        .route("/services/{name}/FeatureServer/0/query", get(query::run).post(query::run))
        .merge(edit::routes())
        .merge(geocode::routes())
        .fallback(async || EsriError(Error::NotFound))
}

pub use token::{routes as token_routes, unwrap_token};

/// ArcGIS mijozlari xatoni 200 javob ichidagi `error` obyektidan o'qiydi.
struct EsriError(Error);

impl<E: Into<Error>> From<E> for EsriError {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for EsriError {
    fn into_response(self) -> Response {
        let (status, message) = self.0.status_and_message();
        // 499 kelganda ArcGIS login oynasini ochadi, 401 ni esa oddiy xato deb biladi.
        let code = if matches!(self.0, Error::Unauthorized) { TOKEN_REQUIRED } else { status.as_u16() };
        Json(json!({ "error": { "code": code, "message": message, "details": [] } })).into_response()
    }
}

type EsriResult = Result<Json<Value>, EsriError>;

async fn info(headers: HeaderMap) -> Json<Value> {
    Json(json!({
        "currentVersion": VERSION,
        "fullVersion": "10.9.1",
        "authInfo": {
            "isTokenBasedSecurity": true,
            "tokenServicesUrl": format!("{}/arcgis/tokens/generateToken", base_url(&headers)),
        },
    }))
}

/// Mehmonga "topilmadi" o'rniga login so'raladi: aks holda ArcGIS yopiq qatlam uchun kirishni taklif qilmaydi.
/// Javob qatlam bor-yo'qligiga bog'liq emas, demak u haqida ma'lumot ham bermaydi.
async fn find_service(state: &AppState, principal: &Principal, name: &str) -> Result<LayerRecord> {
    match record::find_by_name(&state.pool, principal, name).await {
        Err(Error::NotFound) if principal.user().is_none() => Err(Error::Unauthorized),
        found => found,
    }
}

async fn services(State(state): State<AppState>, principal: Principal) -> EsriResult {
    let mut services: Vec<Value> = record::list(&state.pool, &principal)
        .await?
        .into_iter()
        .filter(LayerRecord::is_vector)
        .map(|record| json!({ "name": record.name, "type": "FeatureServer" }))
        .collect();
    services.push(json!({ "name": geocode::NAME, "type": "GeocodeServer" }));
    Ok(Json(json!({ "currentVersion": VERSION, "folders": [], "services": services })))
}

async fn service(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
) -> EsriResult {
    let record = find_service(&state, &principal, &name).await?;
    let source = record.source(&state.pool).await?;
    Ok(Json(json!({
        "currentVersion": VERSION,
        "serviceDescription": record.description,
        "capabilities": capabilities(&record, &principal),
        "allowGeometryUpdates": true,
        "units": "esriDecimalDegrees",
        "maxRecordCount": PAGE_SIZE,
        "supportedQueryFormats": "JSON, geoJSON",
        "spatialReference": spatial_reference(WGS84),
        "fullExtent": envelope(&state, &source).await?,
        "layers": [{ "id": 0, "name": record.title, "geometryType": geometry_type(source.kind()) }],
        "tables": [],
    })))
}

async fn layer(State(state): State<AppState>, principal: Principal, Path(name): Path<String>) -> EsriResult {
    let record = find_service(&state, &principal, &name).await?;
    let source = record.source(&state.pool).await?;
    Ok(Json(json!({
        "currentVersion": VERSION,
        "id": 0,
        "name": record.title,
        "type": "Feature Layer",
        "description": record.description,
        "geometryType": geometry_type(source.kind()),
        "objectIdField": source.id_column,
        "displayField": source.fields.first().map_or(&source.id_column, |field| &field.name),
        "fields": esri_fields(&source, &source.fields),
        "extent": envelope(&state, &source).await?,
        "capabilities": capabilities(&record, &principal),
        "allowGeometryUpdates": true,
        "hasZ": false,
        "hasM": false,
        "globalIdField": "",
        "typeIdField": "",
        "types": [],
        "templates": [template(&record, &source)],
        "supportsRollbackOnFailureParameter": true,
        "supportsApplyEditsWithGlobalIds": false,
        "supportsStatistics": true,
        "supportsAdvancedQueries": true,
        "maxRecordCount": PAGE_SIZE,
        "supportedQueryFormats": "JSON, geoJSON",
        "advancedQueryCapabilities": {
            "supportsPagination": true,
            "supportsStatistics": true,
            "supportsOrderBy": true,
            "supportsDistinct": true,
            "supportsReturningQueryExtent": true,
        },
        "drawingInfo": { "renderer": renderer(&record, source.kind()) },
        "hasAttachments": false,
    })))
}

fn capabilities(record: &LayerRecord, principal: &Principal) -> &'static str {
    if record.access(principal) == Access::Edit { "Query,Create,Update,Delete,Editing" } else { "Query" }
}

/// ArcGIS Pro yangi obyektni shu andoza asosida yaratadi.
fn template(record: &LayerRecord, source: &VectorSource) -> Value {
    let tool = match source.kind() {
        GeometryKind::Point | GeometryKind::Mixed => "esriFeatureEditToolPoint",
        GeometryKind::Line => "esriFeatureEditToolLine",
        GeometryKind::Polygon => "esriFeatureEditToolPolygon",
    };
    let attributes: Map<String, Value> =
        source.fields.iter().map(|field| (field.name.clone(), Value::Null)).collect();
    json!({
        "name": record.title,
        "description": "",
        "drawingTool": tool,
        "prototype": { "attributes": attributes },
    })
}

fn spatial_reference(srid: i32) -> Value {
    if srid == WEB_MERCATOR {
        json!({ "wkid": ESRI_WEB_MERCATOR, "latestWkid": WEB_MERCATOR })
    } else {
        json!({ "wkid": srid, "latestWkid": srid })
    }
}

async fn envelope(state: &AppState, source: &VectorSource) -> Result<Value> {
    Ok(esri_envelope(store::extent(&state.pool, source, WGS84).await?, WGS84))
}

fn esri_envelope(extent: Option<[f64; 4]>, srid: i32) -> Value {
    extent.map_or(Value::Null, |[xmin, ymin, xmax, ymax]| {
        json!({ "xmin": xmin, "ymin": ymin, "xmax": xmax, "ymax": ymax, "spatialReference": spatial_reference(srid) })
    })
}

fn geometry_type(kind: GeometryKind) -> Value {
    match kind {
        GeometryKind::Point => "esriGeometryPoint".into(),
        GeometryKind::Line => "esriGeometryPolyline".into(),
        GeometryKind::Polygon => "esriGeometryPolygon".into(),
        GeometryKind::Mixed => Value::Null,
    }
}

fn esri_fields(source: &VectorSource, fields: &[Field]) -> Vec<Value> {
    let id = id_field(source);
    std::iter::once(id).chain(fields.iter().map(esri_field)).collect()
}

fn id_field(source: &VectorSource) -> Value {
    json!({ "name": source.id_column, "alias": source.id_column, "type": "esriFieldTypeOID",
        "editable": false, "nullable": false })
}

fn esri_field(field: &Field) -> Value {
    let kind = match field.kind {
        // Esri `Integer` 32 bitli; katta sonlar Double'da yo'qolmaydi.
        FieldType::Integer | FieldType::Real => "esriFieldTypeDouble",
        FieldType::Boolean | FieldType::Text | FieldType::Date | FieldType::Other => "esriFieldTypeString",
    };
    let mut description = json!({
        "name": field.name, "alias": field.name, "type": kind, "nullable": true,
        // Massiv yoki JSON matn bo'lib ko'rinadi, uni qaytarib yozish ma'lumotni buzardi.
        "editable": field.kind != FieldType::Other,
    });
    if kind == "esriFieldTypeString" {
        description["length"] = MAX_TEXT_LENGTH.into();
    }
    description
}

fn renderer(record: &LayerRecord, kind: GeometryKind) -> Value {
    let style = &record.style.0;
    let default = symbol(style, &style.color, kind);
    let Some(category) = &style.category else {
        return json!({ "type": "simple", "symbol": default });
    };
    let values: Vec<Value> = category
        .colors
        .iter()
        .map(|entry| {
            json!({ "value": entry.value, "label": entry.value, "symbol": symbol(style, &entry.color, kind) })
        })
        .collect();
    json!({
        "type": "uniqueValue",
        "field1": category.field,
        "defaultSymbol": default,
        "defaultLabel": "Boshqa",
        "uniqueValueInfos": values,
    })
}

fn symbol(style: &LayerStyle, color: &str, kind: GeometryKind) -> Value {
    let channel = |start: usize| {
        color.get(start..start + 2).and_then(|hex| u8::from_str_radix(hex, 16).ok()).unwrap_or(0)
    };
    let rgba = |alpha: f64| json!([channel(1), channel(3), channel(5), (alpha * 255.0).round()]);
    let outline = json!({ "type": "esriSLS", "style": "esriSLSSolid", "color": rgba(1.0), "width": 1 });
    match kind {
        GeometryKind::Line => {
            json!({ "type": "esriSLS", "style": "esriSLSSolid", "color": rgba(style.opacity), "width": style.size })
        }
        GeometryKind::Polygon => {
            json!({ "type": "esriSFS", "style": "esriSFSSolid", "color": rgba(style.opacity), "outline": outline })
        }
        GeometryKind::Point | GeometryKind::Mixed => json!({
            "type": "esriSMS", "style": "esriSMSCircle", "color": rgba(style.opacity),
            "size": style.size * 2.0, "outline": outline
        }),
    }
}

fn esri_feature(feature: Feature) -> Value {
    let attributes = esri_attributes(feature.properties);
    match to_esri(&feature.geometry) {
        Some(geometry) => json!({ "attributes": attributes, "geometry": geometry }),
        None => json!({ "attributes": attributes }),
    }
}

fn esri_attributes(properties: Map<String, Value>) -> Map<String, Value> {
    properties
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                Value::Bool(flag) => flag.to_string().into(),
                Value::Array(_) | Value::Object(_) => value.to_string().into(),
                other => other,
            };
            (name, value)
        })
        .collect()
}
