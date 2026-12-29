//! Obyektlar ustidagi SQL amallari.

use serde_json::{Map, Value};
use sqlx::{PgPool, Postgres, QueryBuilder, types::Json};
use yergis_core::{Feature, FeatureInput, FieldType, LayerSchema};

use super::{export::Row, filter::Filter};
use crate::{
    error::{Error, Result},
    layers::{
        VectorSource,
        publish::{WEB_MERCATOR, WGS84, sql_type},
    },
    sql::ident,
};

/// Identifikator, geometriya va atributlar.
type WkbRow = (i64, Option<Vec<u8>>, Json<Map<String, Value>>);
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

/// Obyekt berilgan shaklga nisbatan qanday joylashgan bo'lishi kerak.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Relation {
    #[default]
    Intersects,
    /// Obyekt shaklning ichida.
    Inside,
    /// Obyekt shaklni to'liq qoplaydi.
    Covers,
    Touches,
    Crosses,
    Overlaps,
    /// Shaklgacha ko'pi bilan shuncha metr.
    Near(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    /// Mavjudligi tekshirilgan ustun nomi.
    pub column: String,
    pub descending: bool,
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
    pub shape: Option<(Shape, Relation)>,
    pub filter: Option<Filter>,
    pub ids: Option<Vec<i64>>,
    /// Teng qiymatlar doim identifikator bo'yicha tartiblanadi.
    pub order: Vec<Order>,
    pub limit: i64,
    pub offset: i64,
    pub output_srid: i32,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            bbox: None,
            shape: None,
            filter: None,
            ids: None,
            order: Vec::new(),
            limit: 100,
            offset: 0,
            output_srid: WGS84,
        }
    }
}

impl Selection {
    pub fn push_where(&self, query: &mut QueryBuilder<'_, Postgres>, source: &VectorSource) {
        query.push(" WHERE true");
        if let Some(bbox) = self.bbox {
            push_bbox(query, source, bbox);
        }
        if let Some((shape, relation)) = &self.shape {
            push_shape(query, source, shape, *relation);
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

fn push_shape(
    query: &mut QueryBuilder<'_, Postgres>,
    source: &VectorSource,
    Shape { geojson, srid }: &Shape,
    relation: Relation,
) {
    let function = match relation {
        Relation::Intersects => "ST_Intersects",
        Relation::Inside => "ST_CoveredBy",
        Relation::Covers => "ST_Covers",
        Relation::Touches => "ST_Touches",
        Relation::Crosses => "ST_Crosses",
        Relation::Overlaps => "ST_Overlaps",
        Relation::Near(meters) => {
            let geom = source.geom_sql();
            query.push(format!(
                " AND ST_DWithin(ST_Transform({geom}, {WGS84})::geography, ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON("
            ));
            query.push_bind(geojson.clone()).push(format!("::jsonb), {srid}), {WGS84})::geography, "));
            query.push_bind(meters).push(")");
            return;
        }
    };
    query.push(format!(
        " AND {function}(ST_Transform({}, {srid}), ST_SetSRID(ST_GeomFromGeoJSON(",
        source.geom_sql()
    ));
    query.push_bind(geojson.clone()).push(format!("::jsonb), {srid}))"));
}

pub fn push_order(query: &mut QueryBuilder<'_, Postgres>, alias: &str, order: &[Order]) {
    for (index, Order { column, descending }) in order.iter().enumerate() {
        query.push(if index == 0 { " ORDER BY " } else { ", " });
        query.push(format!("{alias}.{}{}", ident(column), if *descending { " DESC NULLS LAST" } else { "" }));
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
pub fn properties_sql(source: &VectorSource) -> String {
    let columns: Vec<String> =
        source.fields.iter().map(|field| format!("t.{}", ident(&field.name))).collect();
    format!("(SELECT to_jsonb(p) FROM (SELECT {}) p)", columns.join(", "))
}

/// Bitta sahifa: `limit` [`MAX_PAGE`] dan oshmaydi.
pub async fn select(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<Vec<Feature>> {
    let selection = Selection { limit: selection.limit.clamp(0, MAX_PAGE), ..selection.clone() };
    select_all(pool, source, &selection).await
}

pub async fn select_all(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<Vec<Feature>> {
    // 9 xona – millimetrdan kichik: web'da yopishtirilgan nuqta qo'shnisi bilan aniq ustma-ust tushadi.
    let mut query = QueryBuilder::new(format!(
        "SELECT {id}::bigint, ST_AsGeoJSON(ST_Transform({geom}, {srid}), 9, 0)::jsonb, {properties} FROM {table} t",
        id = source.id_sql(),
        geom = source.geom_sql(),
        srid = selection.output_srid,
        properties = properties_sql(source),
        table = source.table_sql(),
    ));
    selection.push_where(&mut query, source);
    let mut order = selection.order.clone();
    order.push(Order { column: source.id_column.clone(), descending: false });
    push_order(&mut query, "t", &order);
    query
        .push(" LIMIT ")
        .push_bind(selection.limit.max(0))
        .push(" OFFSET ")
        .push_bind(selection.offset.max(0));

    let rows: Vec<FeatureRow> = query.build_query_as().fetch_all(pool).await?;
    let features = rows
        .into_iter()
        .map(|(id, geometry, properties)| Feature {
            kind: "Feature".into(),
            id: Some(id),
            geometry: geometry.unwrap_or(Value::Null),
            properties: properties.0,
            revision: None,
            area: None,
            length: None,
        })
        .collect();
    Ok(features)
}

/// Eksport uchun: geometriya WGS 84 dagi ikki o'lchamli WKB.
pub async fn select_wkb(pool: &PgPool, source: &VectorSource, selection: &Selection) -> Result<Vec<Row>> {
    let mut query = QueryBuilder::new(format!(
        "SELECT {id}::bigint, ST_AsBinary(ST_Transform(ST_CurveToLine(ST_Force2D({geom})), {WGS84}), 'NDR'), {properties}
         FROM {table} t",
        id = source.id_sql(),
        geom = source.geom_sql(),
        properties = properties_sql(source),
        table = source.table_sql(),
    ));
    selection.push_where(&mut query, source);
    query.push(format!(" ORDER BY {} LIMIT ", source.id_sql())).push_bind(selection.limit);
    let rows: Vec<WkbRow> = query.build_query_as().fetch_all(pool).await?;
    Ok(rows.into_iter().map(|(id, wkb, properties)| Row { id, wkb, properties: properties.0 }).collect())
}

/// Ustundagi eng ko'p uchraydigan qiymatlar, matn ko'rinishida.
pub async fn values(pool: &PgPool, source: &VectorSource, field: &str, limit: i64) -> Result<Vec<String>> {
    let field = source.field(field).ok_or_else(|| Error::BadRequest(format!("`{field}` ustuni yo'q")))?;
    let column = ident(&field.name);
    let sql = format!(
        "SELECT t.{column}::text FROM {} t WHERE t.{column} IS NOT NULL GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT $1",
        source.table_sql()
    );
    Ok(sqlx::query_scalar(&sql).bind(limit).fetch_all(pool).await?)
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
    let mut feature = select(pool, source, &selection).await?.pop().ok_or(Error::NotFound)?;
    let geography = format!("ST_Transform({}, {WGS84})::geography", source.geom_sql());
    let details: Option<(String, Option<f64>, Option<f64>)> = sqlx::query_as(&format!(
        "SELECT md5(t::text), nullif(ST_Area({geography}), 0),
                nullif(greatest(ST_Length({geography}), ST_Perimeter({geography})), 0)
         FROM {} t WHERE {} = $1",
        source.table_sql(),
        source.id_sql()
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    if let Some((revision, area, length)) = details {
        feature.revision = Some(revision);
        feature.area = area;
        feature.length = length;
    }
    Ok(feature)
}

/// Yozuvning mazmunidan hisoblangan belgi: begona jadvallarda versiya ustuni bo'lmaydi.
pub fn revision_sql(source: &VectorSource) -> String {
    format!("SELECT md5(t::text) FROM {} t", source.table_sql())
}

/// Berilgan SRID'dagi qamrov; bo'sh qatlamda `None`.
pub async fn extent(pool: &PgPool, source: &VectorSource, srid: i32) -> Result<Option<[f64; 4]>> {
    selected_extent(pool, source, &Selection { output_srid: srid, ..Selection::default() }).await
}

/// Shartga mos obyektlar qamrovi, `output_srid` da.
pub async fn selected_extent(
    pool: &PgPool,
    source: &VectorSource,
    selection: &Selection,
) -> Result<Option<[f64; 4]>> {
    let mut query = QueryBuilder::new(format!(
        "SELECT ST_XMin(e), ST_YMin(e), ST_XMax(e), ST_YMax(e)
         FROM (SELECT ST_Transform(ST_SetSRID(ST_Extent({geom})::geometry, {from}), {srid}) AS e FROM {table} t",
        geom = source.geom_sql(),
        from = source.srid,
        srid = selection.output_srid,
        table = source.table_sql(),
    ));
    selection.push_where(&mut query, source);
    query.push(") b");
    let corners: (Option<f64>, Option<f64>, Option<f64>, Option<f64>) =
        query.build_query_as().fetch_one(pool).await?;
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

/// Qatlam ustunini yangi jadval turiga o'giradigan ifoda (`SELECT` uchun).
pub fn cast_field(alias: &str, name: &str, kind: FieldType) -> String {
    format!("{alias}.{}::{}", ident(name), sql_type(kind))
}
