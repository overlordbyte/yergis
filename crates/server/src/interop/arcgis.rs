//! ArcGIS REST `FeatureServer` mosligi: metama'lumot va `query` amali.
//!
//! Har bir `YerGIS` qatlami bitta `0` qatlamli alohida servis bo'lib ko'rinadi.

use axum::{
    Form, Json, Router,
    extract::{Path, State, rejection::FormRejection},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use yergis_core::{Feature, Field, FieldType, GeometryKind};

use crate::{
    auth::Principal,
    error::{Error, Result},
    features::{
        filter::Filter,
        store::{self, BoundingBox, MAX_PAGE, Selection},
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

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/info", get(info).post(info))
        .route("/services", get(services).post(services))
        .route("/services/{name}/FeatureServer", get(service).post(service))
        .route("/services/{name}/FeatureServer/0", get(layer).post(layer))
        .route("/services/{name}/FeatureServer/0/query", get(query).post(query))
}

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
        Json(json!({ "error": { "code": status.as_u16(), "message": message, "details": [] } }))
            .into_response()
    }
}

type EsriResult = Result<Json<Value>, EsriError>;

async fn info() -> Json<Value> {
    Json(
        json!({ "currentVersion": VERSION, "fullVersion": "10.9.1", "authInfo": { "isTokenBasedSecurity": false } }),
    )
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
    let record = record::find_by_name(&state.pool, &principal, &name).await?;
    let source = record.source(&state.pool).await?;
    Ok(Json(json!({
        "currentVersion": VERSION,
        "serviceDescription": record.description,
        "capabilities": "Query",
        "maxRecordCount": PAGE_SIZE,
        "supportedQueryFormats": "JSON, geoJSON",
        "spatialReference": spatial_reference(WGS84),
        "fullExtent": envelope(&state, &source).await?,
        "layers": [{ "id": 0, "name": record.title, "geometryType": geometry_type(source.kind()) }],
        "tables": [],
    })))
}

async fn layer(State(state): State<AppState>, principal: Principal, Path(name): Path<String>) -> EsriResult {
    let record = record::find_by_name(&state.pool, &principal, &name).await?;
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
        "capabilities": "Query",
        "maxRecordCount": PAGE_SIZE,
        "supportedQueryFormats": "JSON, geoJSON",
        "advancedQueryCapabilities": { "supportsPagination": true },
        "drawingInfo": { "renderer": renderer(&record, source.kind()) },
        "hasAttachments": false,
    })))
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
        let page = parse_number(&self.result_record_count)?.unwrap_or(PAGE_SIZE);
        Ok(Selection {
            bbox: parse_geometry(&self.geometry, &self.in_sr)?,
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
    let source = record::find_by_name(&state.pool, &principal, &name).await?.source(&state.pool).await?;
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

/// `3857`, `102100` yoki `{"wkid": 102100}`.
fn parse_srid(text: &str) -> Result<Option<i32>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(text).map_err(|_| Error::bad_request("koordinata tizimi noto'g'ri"))?;
    match value.as_i64().or_else(|| value.get("wkid")?.as_i64()) {
        Some(4326) => Ok(Some(WGS84)),
        Some(3857 | 102_100 | 102_113 | 900_913) => Ok(Some(WEB_MERCATOR)),
        _ => Err(Error::bad_request("faqat 4326 va 3857 koordinata tizimlari qo'llanadi")),
    }
}

/// To'rtburchak: `xmin,ymin,xmax,ymax` yoki JSON envelope.
fn parse_geometry(text: &str, in_sr: &str) -> Result<Option<BoundingBox>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let srid = parse_srid(in_sr)?;
    if !text.starts_with('{') {
        return BoundingBox::parse(text, srid.unwrap_or(WGS84)).map(Some);
    }
    let unsupported = || Error::bad_request("geometry sifatida faqat to'rtburchak (envelope) qo'llanadi");
    let value: Value = serde_json::from_str(text).map_err(|_| unsupported())?;
    let own_srid = match value.get("spatialReference") {
        Some(reference) => parse_srid(&reference.to_string())?,
        None => None,
    };
    let corner = |name: &str| value.get(name).and_then(Value::as_f64).ok_or_else(unsupported);
    let corners = [corner("xmin")?, corner("ymin")?, corner("xmax")?, corner("ymax")?];
    Ok(Some(BoundingBox { corners, srid: own_srid.or(srid).unwrap_or(WGS84) }))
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
    let id = json!({ "name": source.id_column, "alias": source.id_column, "type": "esriFieldTypeOID" });
    let rest = fields.iter().map(|field| {
        let kind = match field.kind {
            // Esri `Integer` 32 bitli; katta sonlar Double'da yo'qolmaydi.
            FieldType::Integer | FieldType::Real => "esriFieldTypeDouble",
            FieldType::Boolean | FieldType::Text | FieldType::Date | FieldType::Other => {
                "esriFieldTypeString"
            }
        };
        json!({ "name": field.name, "alias": field.name, "type": kind })
    });
    std::iter::once(id).chain(rest).collect()
}

fn renderer(record: &LayerRecord, kind: GeometryKind) -> Value {
    let style = &record.style.0;
    let channel = |start: usize| {
        style.color.get(start..start + 2).and_then(|hex| u8::from_str_radix(hex, 16).ok()).unwrap_or(0)
    };
    let color = |alpha: f64| json!([channel(1), channel(3), channel(5), (alpha * 255.0).round()]);
    let outline = json!({ "type": "esriSLS", "style": "esriSLSSolid", "color": color(1.0), "width": 1 });
    let symbol = match kind {
        GeometryKind::Line => {
            json!({ "type": "esriSLS", "style": "esriSLSSolid", "color": color(style.opacity), "width": style.size })
        }
        GeometryKind::Polygon => {
            json!({ "type": "esriSFS", "style": "esriSFSSolid", "color": color(style.opacity), "outline": outline })
        }
        GeometryKind::Point | GeometryKind::Mixed => json!({
            "type": "esriSMS", "style": "esriSMSCircle", "color": color(style.opacity),
            "size": style.size * 2.0, "outline": outline
        }),
    };
    json!({ "type": "simple", "symbol": symbol })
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
    match esri_geometry(&feature.geometry) {
        Some(geometry) => json!({ "attributes": attributes, "geometry": geometry }),
        None => json!({ "attributes": attributes }),
    }
}

fn esri_geometry(geometry: &Value) -> Option<Value> {
    let coordinates = geometry.get("coordinates")?;
    let esri = match geometry.get("type")?.as_str()? {
        "Point" => json!({ "x": coordinates.get(0)?, "y": coordinates.get(1)? }),
        "MultiPoint" => json!({ "points": coordinates }),
        "LineString" => json!({ "paths": [coordinates] }),
        "MultiLineString" => json!({ "paths": coordinates }),
        "Polygon" => json!({ "rings": esri_rings(coordinates)? }),
        "MultiPolygon" => {
            let rings: Option<Vec<Vec<Value>>> = coordinates.as_array()?.iter().map(esri_rings).collect();
            json!({ "rings": rings?.concat() })
        }
        _ => return None,
    };
    Some(esri)
}

/// Esri tashqi halqani soat yo'nalishida, teshiklarni teskari yo'nalishda kutadi.
fn esri_rings(polygon: &Value) -> Option<Vec<Value>> {
    polygon
        .as_array()?
        .iter()
        .enumerate()
        .map(|(index, ring)| {
            let mut points = ring.as_array()?.clone();
            let is_outer = index == 0;
            if is_clockwise(&points)? != is_outer {
                points.reverse();
            }
            Some(Value::Array(points))
        })
        .collect()
}

fn is_clockwise(ring: &[Value]) -> Option<bool> {
    let mut doubled_area = 0.0;
    for pair in ring.windows(2) {
        let (x1, y1) = (pair[0].get(0)?.as_f64()?, pair[0].get(1)?.as_f64()?);
        let (x2, y2) = (pair[1].get(0)?.as_f64()?, pair[1].get(1)?.as_f64()?);
        doubled_area += (x2 - x1) * (y2 + y1);
    }
    Some(doubled_area > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_follow_esri_orientation() {
        let outer = json!([[0, 0], [4, 0], [4, 4], [0, 4], [0, 0]]);
        let hole = json!([[1, 1], [2, 1], [2, 2], [1, 2], [1, 1]]);
        let geometry = json!({ "type": "Polygon", "coordinates": [outer, hole] });
        let rings = esri_geometry(&geometry).map(|value| value["rings"].clone());
        let expected = json!([[[0, 0], [0, 4], [4, 4], [4, 0], [0, 0]], hole]);
        assert_eq!(rings, Some(expected));
    }

    #[test]
    fn envelopes_and_references_are_parsed() {
        let text = r#"{"xmin":1,"ymin":2,"xmax":3,"ymax":4,"spatialReference":{"wkid":102100}}"#;
        let expected = BoundingBox { corners: [1.0, 2.0, 3.0, 4.0], srid: WEB_MERCATOR };
        assert_eq!(parse_geometry(text, "").ok().flatten(), Some(expected));
        assert!(parse_geometry(r#"{"rings":[]}"#, "").is_err());
        assert!(parse_srid("28412").is_err());
    }
}
