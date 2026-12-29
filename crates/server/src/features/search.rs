//! Joy qidirish: nom bo'yicha topish va berilgan nuqta atrofidagilarni aytish.
//!
//! «Umumiy qidiruv ustuni» tanlangan har bir qatlam qidiriladi: kadastr raqami, ko'cha, manzil va hokazo.

use axum::{
    Json, Router,
    extract::{Query, State, rejection::QueryRejection},
    routing::get,
};
use serde::Deserialize;
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder, Transaction};
use yergis_core::{Field, FieldType, SearchHit};

use super::store::{BoundingBox, Selection};
use crate::{
    auth::Principal,
    error::{Error, Result},
    layers::{
        LayerRecord, VectorSource,
        publish::{DATA_SCHEMA, WGS84},
        record,
    },
    sql::ident,
    state::AppState,
};

const MIN_LENGTH: usize = 2;
/// Boshidan qidirish indeksi ham nomning shuncha belgisini saqlaydi.
const MAX_LENGTH: usize = 200;
/// `pg_trgm` indeksi uch harfli bo'laklardan iborat.
const INDEXED_LENGTH: usize = 3;
/// Tez-tez uchraydigan so'zda faqat shuncha mos qator baholanadi.
const MAX_CANDIDATES: i64 = 5_000;
const MAX_WORDS: usize = 8;
const HITS_PER_LAYER: i64 = 8;
pub const MAX_HITS: usize = 30;
/// Indekssiz katta jadval butun qidiruvni to'xtatib qo'ymasin.
const LAYER_LIMITS: &str = "SELECT set_config('statement_timeout', '2s', true),
    set_config('pg_trgm.word_similarity_threshold', '0.45', true)";
const INDEX_TIME_LIMIT: &str = "SET LOCAL statement_timeout = '10min'";
/// Aniq topilmagan, faqat o'xshash natijaning eng yuqori bahosi.
const FUZZY_WEIGHT: f64 = 0.7;
const DEFAULT_RADIUS: f64 = 200.0;
const MAX_RADIUS: f64 = 5_000.0;
const DEGREE_METERS: f64 = 111_320.0;

/// Raqam, matn, nuqta, qamrov va baho.
type HitRow = (i64, String, f64, f64, f64, f64, f64, f64, f64);

pub fn routes() -> Router<AppState> {
    Router::new().route("/search", get(search)).route("/reverse", get(reverse))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> Result<Json<Vec<SearchHit>>> {
    let Query(SearchQuery { q }) = query?;
    Ok(Json(find(&state.pool, &principal, &q, MAX_HITS).await?))
}

#[derive(Deserialize)]
struct ReverseQuery {
    lon: f64,
    lat: f64,
    radius: Option<f64>,
}

async fn reverse(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<ReverseQuery>, QueryRejection>,
) -> Result<Json<Vec<SearchHit>>> {
    let Query(ReverseQuery { lon, lat, radius }) = query?;
    Ok(Json(around(&state.pool, &principal, [lon, lat], radius).await?))
}

/// Eng mos joylar, yaxshisi birinchi. Aniq moslik bo'lmasa, imlosi o'xshashlari qaytadi.
pub async fn find(pool: &PgPool, principal: &Principal, text: &str, limit: usize) -> Result<Vec<SearchHit>> {
    if !(MIN_LENGTH..=MAX_LENGTH).contains(&text.trim().chars().count()) {
        return Ok(Vec::new());
    }
    let folded: String = sqlx::query_scalar("SELECT yergis.fold($1)").bind(text).fetch_one(pool).await?;
    let layers = searchable(pool, principal).await?;
    // Qisqa so'zga indeks yordam bermaydi: u faqat nom boshidan qidiriladi.
    let is_long = folded.split(' ').any(|word| word.chars().count() >= INDEXED_LENGTH);
    let mut hits: Vec<SearchHit> = Vec::new();
    for matching in [Matching::Start, Matching::Words, Matching::Similar] {
        let is_needed = match matching {
            Matching::Start => true,
            Matching::Words => is_long && hits.len() < limit,
            Matching::Similar => is_long && hits.is_empty(),
        };
        if !is_needed {
            continue;
        }
        for (layer, source, field) in &layers {
            let mut query = hit_query();
            matching.push_sql(&mut query, source, field, &folded);
            for hit in run(pool, layer, query).await {
                let is_same =
                    |known: &SearchHit| known.layer_id == hit.layer_id && known.feature_id == hit.feature_id;
                if !hits.iter().any(is_same) {
                    hits.push(hit);
                }
            }
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.text.len().cmp(&b.text.len())));
    hits.truncate(limit);
    Ok(hits)
}

/// Nuqtani o'z ichiga olgan yoki yaqinidagi obyektlar; bahosi – yaqinligi.
pub async fn around(
    pool: &PgPool,
    principal: &Principal,
    [lon, lat]: [f64; 2],
    radius: Option<f64>,
) -> Result<Vec<SearchHit>> {
    if !(lon.abs() <= 180.0 && lat.abs() < 90.0) {
        return Err(Error::bad_request("koordinata noto'g'ri"));
    }
    let radius = radius.unwrap_or(DEFAULT_RADIUS).clamp(1.0, MAX_RADIUS);
    let [dx, dy] = [radius / DEGREE_METERS / lat.to_radians().cos().max(0.01), radius / DEGREE_METERS];
    let bbox = BoundingBox { corners: [lon - dx, lat - dy, lon + dx, lat + dy], srid: WGS84 };
    let selection = Selection { bbox: Some(bbox), ..Selection::default() };
    let mut hits = Vec::new();
    for (layer, source, field) in &searchable(pool, principal).await? {
        let geom = format!("ST_Transform(ST_Force2D({}), {WGS84})", source.geom_sql());
        let column = ident(&field.name);
        let mut query = hit_query();
        query.push("SELECT id, text, geom, 1 - away / ").push_bind(radius).push(" AS score FROM (SELECT ");
        query.push(format!(
            "{id}::bigint AS id, t.{column}::text AS text, {geom} AS geom, ST_Area({geom}) AS area,
             ST_Distance({geom}::geography, ST_SetSRID(ST_MakePoint(",
            id = source.id_sql(),
        ));
        query.push_bind(lon).push(", ").push_bind(lat);
        query.push(format!("), {WGS84})::geography) AS away FROM {} t", source.table_sql()));
        selection.push_where(&mut query, source);
        // Ichma-ich hududlardan kichigi aniqroq: tumandan oldin uchastka.
        query.push(format!(" AND t.{column} IS NOT NULL) n WHERE away <= ")).push_bind(radius);
        query.push(" ORDER BY away, area LIMIT ").push_bind(HITS_PER_LAYER);
        hits.extend(run(pool, layer, query).await);
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| size(a.extent).total_cmp(&size(b.extent))));
    hits.truncate(MAX_HITS);
    Ok(hits)
}

/// Takliflardagi kalit bo'yicha bitta natija.
pub async fn by_id(
    pool: &PgPool,
    principal: &Principal,
    layer_id: i64,
    feature_id: i64,
) -> Result<Vec<SearchHit>> {
    let layers = searchable(pool, principal).await?;
    let Some((layer, source, field)) = layers.iter().find(|(layer, ..)| layer.id == layer_id) else {
        return Ok(Vec::new());
    };
    let mut query = hit_query();
    query.push(candidates(source, field)).push("1::float8 AS score");
    query.push(format!(" FROM {} t WHERE {} = ", source.table_sql(), source.id_sql()));
    query.push_bind(feature_id);
    Ok(run(pool, layer, query).await)
}

fn size([west, south, east, north]: [f64; 4]) -> f64 {
    (east - west) * (north - south)
}

type Searchable = (LayerRecord, VectorSource, Field);

async fn searchable(pool: &PgPool, principal: &Principal) -> Result<Vec<Searchable>> {
    let mut found = Vec::new();
    for layer in record::list(pool, principal).await? {
        let Some(name) = layer.search_field.clone() else { continue };
        let source = layer.source(pool).await?;
        // Sozlamadan keyin jadvaldan ustun olib tashlangan bo'lishi mumkin.
        if let Some(field) = source.field(&name).cloned() {
            found.push((layer, source, field));
        }
    }
    Ok(found)
}

#[derive(Clone, Copy)]
enum Matching {
    /// To'liq nom yoki uning boshi.
    Start,
    /// Hamma so'z istalgan tartibda uchraydi.
    Words,
    /// Imlo xatosi bilan yozilgan.
    Similar,
}

fn folded_sql(field: &Field) -> String {
    format!("yergis.fold({}::text)", ident(&field.name))
}

/// Tartiblangan indeks uchun: uzun matn B-daraxtga sig'maydi, shuning uchun boshi olinadi.
fn start_sql(field: &Field) -> String {
    format!("left({}, {MAX_LENGTH}) COLLATE \"C\"", folded_sql(field))
}

/// Ichki so'rov `id, text, geom, score` ustunlarini berishi kerak; qavsni `run` yopadi.
fn hit_query<'a>() -> QueryBuilder<'a, Postgres> {
    QueryBuilder::new(
        "SELECT id, text, ST_X(p), ST_Y(p), ST_XMin(geom), ST_YMin(geom), ST_XMax(geom), ST_YMax(geom), score
         FROM (SELECT *, ST_PointOnSurface(geom) AS p FROM (",
    )
}

/// `score` dan oldingi ustunlar.
fn candidates(source: &VectorSource, field: &Field) -> String {
    format!(
        "SELECT {}::bigint AS id, t.{}::text AS text, ST_Transform(ST_Force2D({}), {WGS84}) AS geom, ",
        source.id_sql(),
        ident(&field.name),
        source.geom_sql(),
    )
}

impl Matching {
    fn push_sql(
        self,
        query: &mut QueryBuilder<'_, Postgres>,
        source: &VectorSource,
        field: &Field,
        text: &str,
    ) {
        let folded = folded_sql(field);
        let table = source.table_sql();
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        match self {
            Self::Start => {
                let start = start_sql(field);
                query.push(candidates(source, field));
                query.push(format!("CASE WHEN {folded} = ")).push_bind(text.to_owned());
                query.push(format!(
                    " THEN 1 ELSE 0.9 END::float8 AS score FROM {table} t WHERE {start} LIKE "
                ));
                query.push_bind(format!("{escaped}%"));
                query.push(format!(" ORDER BY {start}, 1 LIMIT ")).push_bind(HITS_PER_LAYER);
            }
            Self::Words => {
                query
                    .push("SELECT id, text, geom, score FROM (")
                    .push(candidates(source, field))
                    .push(format!("0.8::float8 AS score, {folded} AS folded"));
                query.push(format!(" FROM {table} t WHERE true"));
                for word in escaped.split(' ').take(MAX_WORDS) {
                    query.push(format!(" AND {folded} LIKE ")).push_bind(format!("%{word}%"));
                }
                push_ranking(query);
            }
            Self::Similar => {
                query
                    .push("SELECT id, text, geom, score FROM (")
                    .push(candidates(source, field))
                    .push("(word_similarity(")
                    .push_bind(text.to_owned());
                query.push(format!(
                    ", {folded}) * {FUZZY_WEIGHT})::float8 AS score, {folded} AS folded FROM {table} t WHERE "
                ));
                query.push_bind(text.to_owned()).push(format!(" <% {folded}"));
                push_ranking(query);
            }
        }
    }
}

/// Nomzodlar soni cheklanadi, eng yaxshilari shularning ichidan olinadi.
fn push_ranking(query: &mut QueryBuilder<'_, Postgres>) {
    query.push(" LIMIT ").push_bind(MAX_CANDIDATES);
    query.push(") c ORDER BY score DESC, length(folded), id LIMIT ").push_bind(HITS_PER_LAYER);
}

/// Bitta qatlam bo'yicha qidiradi. Xato yoki juda sekin qatlam qolganlariga xalaqit bermaydi.
async fn run(pool: &PgPool, layer: &LayerRecord, query: QueryBuilder<'_, Postgres>) -> Vec<SearchHit> {
    match fetch(pool, query).await {
        Ok(rows) => rows
            .into_iter()
            .map(|(feature_id, text, x, y, west, south, east, north, score)| SearchHit {
                layer_id: layer.id,
                layer_title: layer.title.clone(),
                feature_id,
                text,
                location: [x, y],
                extent: [west, south, east, north],
                score,
            })
            .collect(),
        Err(error) => {
            tracing::warn!("«{}» qatlamida qidirib bo'lmadi: {error}", layer.name);
            Vec::new()
        }
    }
}

async fn fetch(pool: &PgPool, mut query: QueryBuilder<'_, Postgres>) -> Result<Vec<HitRow>> {
    let mut transaction: Transaction<'_, Postgres> = pool.begin().await?;
    sqlx::query(LAYER_LIMITS).execute(&mut *transaction).await?;
    query.push(") h WHERE geom IS NOT NULL AND NOT ST_IsEmpty(geom)) r");
    Ok(query.build_query_as().fetch_all(&mut *transaction).await?)
}

/// Yangi qatlamda nomga o'xshash matn ustuni bo'lsa, qidiruvni darhol yoqadi.
pub async fn enable_default(connection: &mut PgConnection, layer_id: i64) -> Result<()> {
    let source = record::load(connection, layer_id).await?.source(&mut *connection).await?;
    let Some(name) = default_field(&source.fields).filter(|_| source.schema == DATA_SCHEMA) else {
        return Ok(());
    };
    rebuild_index(connection, &source, Some(name)).await?;
    sqlx::query("UPDATE yergis.layers SET search_field = $2 WHERE id = $1")
        .bind(layer_id)
        .bind(name)
        .execute(connection)
        .await?;
    Ok(())
}

fn default_field(fields: &[Field]) -> Option<&str> {
    let texts =
        || fields.iter().filter(|field| field.kind == FieldType::Text).map(|field| field.name.as_str());
    ["nom", "name", "title", "manzil", "address", "kadastr", "cad"]
        .into_iter()
        .find_map(|start| texts().find(|name| name.to_lowercase().starts_with(start)))
}

/// Qidiruv ustuni uchun indeks. Faqat `YerGIS` o'zi yaratgan jadvallarda: begona jadvalga tegilmaydi.
pub async fn rebuild_index(
    connection: &mut PgConnection,
    source: &VectorSource,
    field: Option<&str>,
) -> Result<()> {
    if source.schema != DATA_SCHEMA {
        return Ok(());
    }
    sqlx::query(INDEX_TIME_LIMIT).execute(&mut *connection).await?;
    let names = ["qidiruv", "boshi"].map(|suffix| format!("{}_{suffix}", source.table));
    for name in &names {
        sqlx::query(&format!("DROP INDEX IF EXISTS {}.{}", ident(&source.schema), ident(name)))
            .execute(&mut *connection)
            .await?;
    }
    // Sana kabi turlarning matni sessiya sozlamasiga bog'liq, ularni indekslab bo'lmaydi.
    let field = field
        .and_then(|name| source.field(name))
        .filter(|field| matches!(field.kind, FieldType::Text | FieldType::Integer));
    let Some(field) = field else { return Ok(()) };
    let table = source.table_sql();
    let [words, start] = names.map(|name| ident(&name));
    for sql in [
        format!("CREATE INDEX {words} ON {table} USING gin ({} gin_trgm_ops)", folded_sql(field)),
        format!("CREATE INDEX {start} ON {table} (({}))", start_sql(field)),
    ] {
        sqlx::query(&sql).execute(&mut *connection).await?;
    }
    Ok(())
}
