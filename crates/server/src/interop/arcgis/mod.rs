//! ArcGIS REST `FeatureServer` mosligi: metama'lumot, `query` va tahrirlash.
//!
//! Har bir `YerGIS` qatlami bitta `0` qatlamli alohida servis bo'lib ko'rinadi.

mod edit;
mod geometry;
mod token;

use axum::{
    Form, Json, Router,
    extract::{Path, State, rejection::FormRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use yergis_core::{Feature, Field, FieldType, GeometryKind, LayerStyle};

use self::geometry::{Area, parse_area, parse_srid, to_esri};
use super::base_url;
use crate::{
    auth::{Principal, policy::Access},
    error::{Error, Result},
    features::{
        filter::Filter,
        store::{self, MAX_PAGE, Selection},
    },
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
        .route("/services/{name}/FeatureServer/0/query", get(query).post(query))
        .merge(edit::routes())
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
    let services: Vec<Value> = record::list(&state.pool, &principal)
        .await?
        .into_iter()
        .filter(LayerRecord::is_vector)
        .map(|record| json!({ "name": record.name, "type": "FeatureServer" }))
        .collect();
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
        "supportsStatistics": false,
        "supportsAdvancedQueries": false,
        "maxRecordCount": PAGE_SIZE,
        "supportedQueryFormats": "JSON, geoJSON",
        "advancedQueryCapabilities": {
            "supportsPagination": true,
            "supportsStatistics": false,
            "supportsOrderBy": false,
            "supportsDistinct": false,
            "supportsReturningQueryExtent": false,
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

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct QueryParameters {
    f: String,
    #[serde(rename = "where")]
    filter: String,
    object_ids: String,
    geometry: String,
    #[serde(rename = "inSR")]
    in_sr: String,
    #[serde(rename = "outSR")]
    out_sr: String,
    out_fields: String,
    return_geometry: String,
    return_count_only: String,
    return_ids_only: String,
    result_offset: String,
    result_record_count: String,
}

impl Default for QueryParameters {
    fn default() -> Self {
        let empty = String::new;
        Self {
            f: "json".into(),
            filter: empty(),
            object_ids: empty(),
            geometry: empty(),
            in_sr: empty(),
            out_sr: empty(),
            out_fields: empty(),
            return_geometry: "true".into(),
            return_count_only: empty(),
            return_ids_only: empty(),
            result_offset: empty(),
            result_record_count: empty(),
        }
    }
}

impl QueryParameters {
    fn selection(&self, source: &VectorSource) -> Result<Selection> {
        let mut searchable = source.fields.clone();
        searchable.push(Field { name: source.id_column.clone(), kind: FieldType::Integer });
        let filter = self.filter.trim();
        let ids: Option<Vec<i64>> = match self.object_ids.trim() {
            "" => None,
            text => Some(
                text.split(',')
                    .map(|id| id.trim().parse().map_err(|_| Error::bad_request("objectIds noto'g'ri")))
                    .collect::<Result<_>>()?,
            ),
        };
        let (bbox, shape) = match parse_area(&self.geometry, &self.in_sr)? {
            Some(Area::Envelope(bbox)) => (Some(bbox), None),
            Some(Area::Shape(shape)) => (None, Some(shape)),
            None => (None, None),
        };
        let page = parse_number(&self.result_record_count)?.unwrap_or(PAGE_SIZE);
        Ok(Selection {
            bbox,
            shape,
            filter: if filter.is_empty() { None } else { Some(Filter::parse(filter, &searchable)?) },
            ids,
            // Keyingi sahifa bor-yo'qligini bilish uchun bitta ortiq so'raladi.
            limit: page.clamp(1, PAGE_SIZE.min(MAX_PAGE - 1)) + 1,
            offset: parse_number(&self.result_offset)?.unwrap_or(0),
            output_srid: parse_srid(&self.out_sr)?.unwrap_or(WGS84),
        })
    }

    /// Bo'sh `outFields` – faqat identifikator, `*` – hammasi.
    fn fields(&self, source: &VectorSource) -> Vec<Field> {
        let requested: Vec<&str> = self.out_fields.split(',').map(str::trim).collect();
        let all = requested.contains(&"*");
        source
            .fields
            .iter()
            .filter(|field| all || requested.contains(&field.name.as_str()))
            .cloned()
            .collect()
    }
}

async fn query(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    parameters: Result<Form<QueryParameters>, FormRejection>,
) -> EsriResult {
    let Form(parameters) = parameters?;
    let source = find_service(&state, &principal, &name).await?.source(&state.pool).await?;
    let mut selection = parameters.selection(&source)?;
    let geojson = parameters.f.eq_ignore_ascii_case("geojson");
    if geojson {
        selection.output_srid = WGS84;
    }

    if is_true(&parameters.return_count_only) {
        return Ok(Json(json!({ "count": store::count(&state.pool, &source, &selection).await? })));
    }
    if is_true(&parameters.return_ids_only) {
        let ids = store::select_ids(&state.pool, &source, &selection).await?;
        return Ok(Json(json!({ "objectIdFieldName": source.id_column, "objectIds": ids })));
    }

    let mut features = store::select(&state.pool, &source, &selection).await?;
    let page = usize::try_from(selection.limit - 1).unwrap_or(usize::MAX);
    let exceeded = features.len() > page;
    features.truncate(page);
    let fields = parameters.fields(&source);
    let with_geometry = !parameters.return_geometry.eq_ignore_ascii_case("false");
    for feature in &mut features {
        feature.properties.retain(|name, _| fields.iter().any(|field| field.name == *name));
        if let Some(id) = feature.id {
            feature.properties.insert(source.id_column.clone(), id.into());
        }
        if !with_geometry {
            feature.geometry = Value::Null;
        }
    }

    if geojson {
        return Ok(Json(json!({
            "type": "FeatureCollection",
            "features": features,
            "properties": { "exceededTransferLimit": exceeded },
        })));
    }
    let features: Vec<Value> = features.into_iter().map(esri_feature).collect();
    Ok(Json(json!({
        "objectIdFieldName": source.id_column,
        "geometryType": geometry_type(source.kind()),
        "spatialReference": spatial_reference(selection.output_srid),
        "fields": esri_fields(&source, &fields),
        "exceededTransferLimit": exceeded,
        "features": features,
    })))
}

fn is_true(text: &str) -> bool {
    text.eq_ignore_ascii_case("true")
}

fn parse_number(text: &str) -> Result<Option<i64>> {
    match text.trim() {
        "" => Ok(None),
        text => text.parse().map(Some).map_err(|_| Error::bad_request("son kutilgan edi")),
    }
}

fn spatial_reference(srid: i32) -> Value {
    if srid == WEB_MERCATOR {
        json!({ "wkid": ESRI_WEB_MERCATOR, "latestWkid": WEB_MERCATOR })
    } else {
        json!({ "wkid": srid, "latestWkid": srid })
    }
}

async fn envelope(state: &AppState, source: &VectorSource) -> Result<Value> {
    Ok(store::extent(&state.pool, source, WGS84).await?.map_or(Value::Null, |[xmin, ymin, xmax, ymax]| {
        json!({ "xmin": xmin, "ymin": ymin, "xmax": xmax, "ymax": ymax, "spatialReference": spatial_reference(WGS84) })
    }))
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
    let id = json!({ "name": source.id_column, "alias": source.id_column, "type": "esriFieldTypeOID",
        "editable": false, "nullable": false });
    let rest = fields.iter().map(|field| {
        let kind = match field.kind {
            // Esri `Integer` 32 bitli; katta sonlar Double'da yo'qolmaydi.
            FieldType::Integer | FieldType::Real => "esriFieldTypeDouble",
            FieldType::Boolean | FieldType::Text | FieldType::Date | FieldType::Other => {
                "esriFieldTypeString"
            }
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
    });
    std::iter::once(id).chain(rest).collect()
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
    let attributes: Map<String, Value> = feature
        .properties
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                Value::Bool(flag) => flag.to_string().into(),
                Value::Array(_) | Value::Object(_) => value.to_string().into(),
                other => other,
            };
            (name, value)
        })
        .collect();
    match to_esri(&feature.geometry) {
        Some(geometry) => json!({ "attributes": attributes, "geometry": geometry }),
        None => json!({ "attributes": attributes }),
    }
}
