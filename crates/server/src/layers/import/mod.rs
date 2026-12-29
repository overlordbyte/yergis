//! Fayldan import: `GeoJSON`, Shapefile (zip ichida) va `GeoPackage`.
//!
//! Har bir format `Dataset` ga o'qiladi, bazaga yozish esa hammasi uchun bitta. Natija doim WGS84 da saqlanadi.

mod crs;
mod dbf;
mod geojson;
mod geopackage;
mod shapefile;

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::{PgConnection, types::Json};
use yergis_core::{Field, GeometryKind};

use super::publish::{GEOM_COLUMN, NewTable, create_table};
use crate::{
    error::{Error, Result},
    sql::ident,
};

const BATCH: usize = 5_000;
/// Zip ichidagi fayllar yuklangan hajmdan ko'pi bilan shuncha marta katta bo'lishi mumkin.
const MAX_INFLATION: u64 = 20;

/// Fayldagi bitta qatlam.
pub struct Dataset {
    pub name: String,
    kind: GeometryKind,
    fields: Vec<Field>,
    /// Fayldan aniqlangan koordinata tizimi.
    srid: Option<i32>,
    rows: Vec<Row>,
}

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    geometry: Geometry,
    #[serde(rename = "p")]
    properties: Map<String, Value>,
}

/// Kalitlar `INSERT` so'rovidagi nomlarga mos.
#[derive(Serialize)]
enum Geometry {
    #[serde(rename = "g")]
    GeoJson(Value),
    #[serde(rename = "w")]
    Wkb(String),
    #[serde(rename = "none")]
    Missing,
}

/// Formatni nomidan emas, mazmunidan aniqlaydi. Og'ir ish: `spawn_blocking` ichida chaqiring.
pub fn read(bytes: &[u8]) -> Result<Vec<Dataset>> {
    let datasets = if bytes.starts_with(b"PK\x03\x04") {
        shapefile::read(bytes)?
    } else if bytes.starts_with(b"SQLite format 3\0") {
        geopackage::read(bytes)?
    } else {
        vec![geojson::read(bytes)?]
    };
    if datasets.iter().all(|dataset| dataset.rows.is_empty()) {
        return Err(Error::bad_request("faylda obyekt topilmadi"));
    }
    Ok(datasets)
}

/// `srid` berilsa, fayldagi koordinata tizimi o'rniga ishlatiladi.
pub async fn store(
    connection: &mut PgConnection,
    title: &str,
    dataset: Dataset,
    srid: Option<i32>,
) -> Result<NewTable> {
    let srid = srid.or(dataset.srid).ok_or_else(|| {
        Error::BadRequest(format!(
            "«{}»: koordinata tizimi aniqlanmadi, SRID raqamini kiriting",
            dataset.name
        ))
    })?;
    ensure_known(connection, srid).await?;
    let Dataset { kind, fields, rows, .. } = dataset;
    let table = create_table(connection, title, kind, &fields).await?;

    let names: Vec<String> = fields.iter().map(|field| ident(&field.name)).collect();
    let columns: String = names.iter().map(|name| format!("{name}, ")).collect();
    let values: String = names.iter().map(|name| format!("r.{name}, ")).collect();
    let geometry = format!(
        "ST_Transform(ST_SetSRID(ST_Force2D(ST_CurveToLine(coalesce(
            ST_GeomFromGeoJSON(f -> 'g'), ST_GeomFromWKB(decode(f ->> 'w', 'hex'))))), {srid}), 4326)"
    );
    let geometry = match kind {
        GeometryKind::Line | GeometryKind::Polygon => format!("ST_Multi({geometry})"),
        GeometryKind::Point | GeometryKind::Mixed => geometry,
    };
    let table_sql = table.table_sql();
    let insert = format!(
        "INSERT INTO {table_sql} ({columns}{geom})
         SELECT {values}{geometry}
         FROM jsonb_array_elements($1) f, jsonb_populate_record(NULL::{table_sql}, f -> 'p') r",
        geom = ident(GEOM_COLUMN),
    );
    for batch in rows.chunks(BATCH) {
        sqlx::query(&insert).bind(Json(batch)).execute(&mut *connection).await.map_err(explain)?;
    }
    sqlx::query(&format!("ANALYZE {table_sql}")).execute(connection).await?;
    Ok(table)
}

async fn ensure_known(connection: &mut PgConnection, srid: i32) -> Result<()> {
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM spatial_ref_sys WHERE srid = $1)")
        .bind(srid)
        .fetch_one(connection)
        .await?;
    if known { Ok(()) } else { Err(Error::BadRequest(format!("SRID {srid} bazaga ma'lum emas"))) }
}

/// `PostGIS` geometriya xatolarini umumiy XX000 kodi bilan qaytaradi; bu yerda ular doim fayldan kelib chiqadi.
fn explain(error: sqlx::Error) -> Error {
    match error {
        sqlx::Error::Database(cause) if cause.code().as_deref() == Some("XX000") => {
            Error::BadRequest(format!("geometriya o'qilmadi yoki SRID noto'g'ri: {}", cause.message()))
        }
        other => other.into(),
    }
}

/// `MultiPoint` `POINT` ustuniga sig'maydi, qolgan `Multi*` turlar o'z turida qoladi.
fn storage_kind(type_name: &str) -> GeometryKind {
    if type_name.eq_ignore_ascii_case("MultiPoint") {
        GeometryKind::Mixed
    } else {
        GeometryKind::from_type_name(type_name)
    }
}
