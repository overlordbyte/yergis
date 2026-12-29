//! Obyektlar ustidagi SQL amallari.

use serde_json::{Map, Value};
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder, types::Json};
use yergis_core::{Feature, FeatureInput, FieldType, LayerSchema};

use super::filter::Filter;
use crate::{
    error::{Error, Result},
    layers::{
        VectorSource,
        publish::{WEB_MERCATOR, WGS84, sql_type},
        record::bump_version,
    },
    sql::ident,
};

/// Identifikator, GeoJSON geometriya va atributlar.
type FeatureRow = (i64, Option<Value>, Json<Map<String, Value>>);

pub const MAX_PAGE: i64 = 5_000;
/// Web Mercator qamraydigan eng katta kenglik.
const MERCATOR_LATITUDE: f64 = 85.051_128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    /// `[min_x, min_y, max_x, max_y]`
    pub corners: [f64; 4],
    pub srid: i32,
}

impl BoundingBox {
    /// `g'arb,janub,sharq,shimol` ko'rinishidagi matn.
    pub fn parse(text: &str, srid: i32) -> Result<Self> {
        let numbers: Option<Vec<f64>> = text
            .split(',')
            .map(|part| part.trim().parse().ok().filter(|number: &f64| number.is_finite()))
            .collect();
        let corners: [f64; 4] = numbers
            .and_then(|numbers| numbers.try_into().ok())
            .ok_or_else(|| Error::bad_request("bbox to'rtta sondan iborat bo'lsin"))?;
        Ok(Self { corners, srid })
    }
}

/// O'z koordinata tizimidagi `GeoJSON` geometriya.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub geojson: Value,
    pub srid: i32,
}

/// Yozish uchun qiymatlar; tahrirda `geometry` bo'lmasa, eskisi saqlanadi.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    pub geometry: Option<Shape>,
    pub properties: Map<String, Value>,
}

impl From<FeatureInput> for Edit {
    fn from(input: FeatureInput) -> Self {
        let geometry = input.geometry.map(|geojson| Shape { geojson, srid: WGS84 });
        Self { geometry, properties: input.properties }
    }
}

/// O'qish shartlari.
#[derive(Debug, Clone)]
pub struct Selection {
    pub bbox: Option<BoundingBox>,
    /// Ixtiyoriy shakl bilan kesishadigan obyektlar.
    pub shape: Option<Shape>,
    pub filter: Option<Filter>,
    pub ids: Option<Vec<i64>>,
    pub limit: i64,
    pub offset: i64,
    pub output_srid: i32,
}

impl Default for Selection {
    fn default() -> Self {
        Self { bbox: None, shape: None, filter: None, ids: None, limit: 100, offset: 0, output_srid: WGS84 }
    }
}

impl Selection {
    fn push_where(&self, query: &mut QueryBuilder<'_, Postgres>, source: &VectorSource) {
        query.push(" WHERE true");
        if let Some(bbox) = self.bbox {
            push_bbox(query, source, bbox);
        }
        if let Some(Shape { geojson, srid }) = &self.shape {
            query.push(format!(
                " AND ST_Intersects(ST_Transform({}, {srid}), ST_SetSRID(ST_GeomFromGeoJSON(",
                source.geom_sql()
            ));
            query.push_bind(geojson.clone()).push(format!("::jsonb), {srid}))"));
        }
        if let Some(ids) = &self.ids {
            query.push(format!(" AND {} = ANY (", source.id_sql())).push_bind(ids.clone()).push(")");
        }
        if let Some(filter) = &self.filter {
            query.push(" AND ");
            filter.push_sql(query);
        }
    }
}

/// 4326 va 3857 o'rtasida to'rtburchak to'rtburchakligicha qoladi, shuning uchun uni o'girib indeksdan
/// foydalansa bo'ladi. Boshqa tizimlarda aksincha, obyektlar o'giriladi: sekinroq, lekin to'g'ri.
fn push_bbox(query: &mut QueryBuilder<'_, Postgres>, source: &VectorSource, bbox: BoundingBox) {
    let BoundingBox { corners: [west, mut south, east, mut north], srid } = bbox;
    let indexed = matches!(source.srid, WGS84 | WEB_MERCATOR) || source.srid == srid;
    if srid == WGS84 && source.srid == WEB_MERCATOR {
        south = south.clamp(-MERCATOR_LATITUDE, MERCATOR_LATITUDE);
        north = north.clamp(-MERCATOR_LATITUDE, MERCATOR_LATITUDE);
    }
    let geom = source.geom_sql();
    query.push(if indexed {
        format!(" AND ST_Intersects({geom}, ST_Transform(ST_MakeEnvelope(")
    } else {
        format!(" AND ST_Intersects(ST_Transform({geom}, {srid}), (ST_MakeEnvelope(")
    });
    for corner in [west, south, east, north] {
        query.push_bind(corner).push(", ");
    }
    query.push_bind(srid).push(if indexed { format!("), {}))", source.srid) } else { ")))".to_owned() });
}

/// `properties` obyektini yasaydigan ifoda.
fn properties_sql(source: &VectorSource) -> String {
    let columns: Vec<String> =
        source.fields.iter().map(|field| format!("t.{}", ident(&field.name))).collect();
    format!("(SELECT to_jsonb(p) FROM (SELECT {}) p)", columns.join(", "))
}

pub async fn select(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<Vec<Feature>> {
    // Aniqlik: metrli tizimlarda ham, gradusda ham santimetrdan kichik.
    let mut query = QueryBuilder::new(format!(
        "SELECT {id}::bigint, ST_AsGeoJSON(ST_Transform({geom}, {srid}), 8, 0)::jsonb, {properties} FROM {table} t",
        id = source.id_sql(),
        geom = source.geom_sql(),
        srid = selection.output_srid,
        properties = properties_sql(source),
        table = source.table_sql(),
    ));
    selection.push_where(&mut query, source);
    query.push(format!(" ORDER BY {} LIMIT ", source.id_sql()));
    query.push_bind(selection.limit.clamp(0, MAX_PAGE)).push(" OFFSET ").push_bind(selection.offset.max(0));

    let rows: Vec<FeatureRow> = query.build_query_as().fetch_all(pool).await?;
    let features = rows
        .into_iter()
        .map(|(id, geometry, properties)| Feature {
            kind: "Feature".into(),
            id: Some(id),
            geometry: geometry.unwrap_or(Value::Null),
            properties: properties.0,
        })
        .collect();
    Ok(features)
}

pub async fn count(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<i64> {
    let mut query = QueryBuilder::new(format!("SELECT count(*) FROM {} t", source.table_sql()));
    selection.push_where(&mut query, source);
    Ok(query.build_query_scalar().fetch_one(pool).await?)
}

pub async fn select_ids(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<Vec<i64>> {
    let mut query =
        QueryBuilder::new(format!("SELECT {}::bigint FROM {} t", source.id_sql(), source.table_sql()));
    selection.push_where(&mut query, source);
    query.push(" ORDER BY 1");
    Ok(query.build_query_scalar().fetch_all(pool).await?)
}

pub async fn find(pool: &PgPool, source: &VectorSource, id: i64) -> Result<Feature> {
    let selection = Selection { ids: Some(vec![id]), limit: 1, ..Selection::default() };
    select(pool, source, &selection).await?.pop().ok_or(Error::NotFound)
}

/// Berilgan SRID'dagi qamrov; bo'sh qatlamda `None`.
pub async fn extent(pool: &PgPool, source: &VectorSource, srid: i32) -> Result<Option<[f64; 4]>> {
    let corners: (Option<f64>, Option<f64>, Option<f64>, Option<f64>) = sqlx::query_as(&format!(
        "SELECT ST_XMin(e), ST_YMin(e), ST_XMax(e), ST_YMax(e)
         FROM (SELECT ST_Transform(ST_SetSRID(ST_Extent({geom})::geometry, {from}), {srid}) AS e FROM {table} t) b",
        geom = source.geom_sql(),
        from = source.srid,
        table = source.table_sql(),
    ))
    .fetch_one(pool)
    .await?;
    Ok(match corners {
        (Some(west), Some(south), Some(east), Some(north)) => Some([west, south, east, north]),
        _ => None,
    })
}

pub async fn describe(pool: &PgPool, source: VectorSource) -> Result<LayerSchema> {
    let feature_count = count(pool, &source, &Selection::default()).await?;
    let extent = extent(pool, &source, WGS84).await?;
    Ok(LayerSchema { fields: source.fields, feature_count, extent })
}

pub async fn insert(connection: &mut PgConnection, source: &VectorSource, input: Edit) -> Result<i64> {
    let Shape { geojson, srid } = input.geometry.ok_or_else(|| Error::bad_request("geometriya kerak"))?;
    validate_geometry(connection, source, &geojson).await?;
    let columns = known_columns(source, &input.properties)?;
    let names: String = columns.iter().map(|name| format!("{name}, ")).collect();
    let values: String = columns.iter().map(|name| format!("r.{name}, ")).collect();
    let table = source.table_sql();
    let id = sqlx::query_scalar(&format!(
        "INSERT INTO {table} ({names}{geom})
         SELECT {values}{geometry} FROM jsonb_populate_record(NULL::{table}, $1) r
         RETURNING {id}::bigint",
        geom = ident(&source.geom_column),
        geometry = geometry_sql(source, "$2", srid),
        id = ident(&source.id_column),
    ))
    .bind(Json(input.properties))
    .bind(geojson)
    .fetch_one(&mut *connection)
    .await?;
    bump_version(connection, source.layer_id).await?;
    Ok(id)
}

/// Faqat yuborilgan xossalarni o'zgartiradi.
pub async fn update(
    connection: &mut PgConnection,
    source: &VectorSource,
    id: i64,
    input: Edit,
) -> Result<()> {
    let mut assignments: Vec<String> =
        known_columns(source, &input.properties)?.iter().map(|name| format!("{name} = r.{name}")).collect();
    if let Some(Shape { geojson, srid }) = &input.geometry {
        validate_geometry(connection, source, geojson).await?;
        assignments.push(format!(
            "{} = {}",
            ident(&source.geom_column),
            geometry_sql(source, "g.geometry", *srid)
        ));
    }
    if assignments.is_empty() {
        return Err(Error::bad_request("o'zgartirish uchun qiymat yo'q"));
    }
    let table = source.table_sql();
    let changed = sqlx::query(&format!(
        "UPDATE {table} t SET {assignments}
         FROM jsonb_populate_record(NULL::{table}, $1) r, (SELECT $2::jsonb AS geometry) g
         WHERE {id} = $3",
        assignments = assignments.join(", "),
        id = source.id_sql(),
    ))
    .bind(Json(input.properties))
    .bind(input.geometry.map(|shape| shape.geojson))
    .bind(id)
    .execute(&mut *connection)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    bump_version(connection, source.layer_id).await
}

pub async fn delete(connection: &mut PgConnection, source: &VectorSource, id: i64) -> Result<()> {
    let deleted =
        sqlx::query(&format!("DELETE FROM {} t WHERE {} = $1", source.table_sql(), source.id_sql()))
            .bind(id)
            .execute(&mut *connection)
            .await?;
    if deleted.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    bump_version(connection, source.layer_id).await
}

fn known_columns(source: &VectorSource, properties: &Map<String, Value>) -> Result<Vec<String>> {
    properties
        .keys()
        .map(|name| match source.field(name) {
            Some(field) => Ok(ident(&field.name)),
            None => Err(Error::BadRequest(format!("`{name}` ustuni yo'q"))),
        })
        .collect()
}

/// `GeoJSON` parametrini qatlam tizimi va turiga o'giradigan ifoda.
fn geometry_sql(source: &VectorSource, input: &str, srid: i32) -> String {
    let geometry =
        format!("ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON({input}::jsonb), {srid}), {})", source.srid);
    if source.geometry_type.to_ascii_uppercase().starts_with("MULTI") {
        format!("ST_Multi({geometry})")
    } else {
        geometry
    }
}

/// O'zini kesib o'tgan poligon kabi buzuq shakllarni bazaga o'tkazmaydi.
async fn validate_geometry(
    connection: &mut PgConnection,
    source: &VectorSource,
    geometry: &Value,
) -> Result<()> {
    let kind = geometry.get("type").and_then(Value::as_str).unwrap_or_default();
    let expected = source.geometry_type.to_ascii_uppercase();
    let given = kind.to_ascii_uppercase();
    if expected != "GEOMETRY" && given != expected && format!("MULTI{given}") != expected {
        return Err(Error::BadRequest(format!("bu qatlam {expected} turini kutadi, kelgani: {kind}")));
    }
    let reason: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN ST_IsEmpty(g) THEN 'bo''sh geometriya'
                     WHEN NOT ST_IsValid(g) THEN ST_IsValidReason(g) END
         FROM (SELECT ST_GeomFromGeoJSON($1::jsonb) AS g) s",
    )
    .bind(geometry)
    .fetch_one(connection)
    .await
    .map_err(|error| match error {
        // PostGIS GeoJSON xatolarini umumiy XX000 kodi bilan qaytaradi.
        sqlx::Error::Database(cause) => Error::BadRequest(format!("GeoJSON noto'g'ri: {}", cause.message())),
        other => other.into(),
    })?;
    match reason {
        Some(reason) => Err(Error::BadRequest(format!("geometriya yaroqsiz: {reason}"))),
        None => Ok(()),
    }
}

/// Qatlam ustunini yangi jadval turiga o'giradigan ifoda (`SELECT` uchun).
pub fn cast_field(alias: &str, name: &str, kind: FieldType) -> String {
    format!("{alias}.{}::{}", ident(name), sql_type(kind))
}
