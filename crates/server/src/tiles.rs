//! Mapbox Vector Tile: `PostGIS`da yasaladi, xotirada keshlanadi.

use std::{
    f64::consts::PI,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use moka::future::Cache;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tokio::task::spawn_blocking;
use yergis_core::{FieldType, GeometryKind};

use crate::{
    auth::Principal,
    error::{Error, Result},
    extent::{SearchBox, shared_error},
    layers::{LayerRecord, VectorSource, publish::WEB_MERCATOR, record},
    raster,
    sql::ident,
    state::AppState,
};

const MAX_ZOOM: u8 = 24;
const MAX_FEATURES: i64 = 50_000;
const MAX_LABELS: i64 = 5_000;
const EXTENT: i32 = 4096;
const BUFFER: i32 = 128;
/// `BUFFER` ning tile o'lchamiga nisbati.
const MARGIN: f64 = BUFFER as f64 / EXTENT as f64;
const WEB_MERCATOR_HALF: f64 = PI * 6_378_137.0;
const MIME: &str = "application/vnd.mapbox-vector-tile";
const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8];

pub fn routes() -> Router<AppState> {
    Router::new().route("/tiles/{layer}/{z}/{x}/{y}", get(tile)).route("/basemap/{z}/{x}/{y}", get(basemap))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TileId {
    z: u8,
    x: u32,
    y: u32,
}

impl TileId {
    fn parse(z: &str, x: &str, y: &str) -> Option<Self> {
        let y = y.strip_suffix(".pbf").or_else(|| y.strip_suffix(".mvt")).unwrap_or(y);
        let tile = Self { z: z.parse().ok()?, x: x.parse().ok()?, y: y.parse().ok()? };
        let side = 1_u32.checked_shl(u32::from(tile.z))?;
        (tile.z <= MAX_ZOOM && tile.x < side && tile.y < side).then_some(tile)
    }

    /// Web Mercator chegaralari; `margin` – tile o'lchamiga nisbatan zaxira. Dunyo chetidan chiqmaydi.
    fn bounds(self, margin: f64) -> [f64; 4] {
        let size = 2.0 * WEB_MERCATOR_HALF / f64::from(1_u32 << self.z);
        let west = f64::from(self.x).mul_add(size, -WEB_MERCATOR_HALF);
        let north = f64::from(self.y).mul_add(-size, WEB_MERCATOR_HALF);
        let margin = margin * size;
        [west - margin, north - size - margin, west + size + margin, north + margin]
            .map(|edge| edge.clamp(-WEB_MERCATOR_HALF, WEB_MERCATOR_HALF))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    layer_id: i64,
    /// Tahrirdan keyin yangi kalit hosil bo'ladi, eski tile'lar o'z-o'zidan chiqib ketadi.
    version: i64,
    tile: TileId,
}

#[derive(Clone)]
struct CachedTile {
    body: Bytes,
    etag: Arc<str>,
    mime: &'static str,
}

#[derive(Clone)]
pub struct TileCache(Cache<CacheKey, CachedTile>);

impl TileCache {
    pub fn new(megabytes: u64, ttl_seconds: u64) -> Self {
        let ttl = Duration::from_secs(ttl_seconds);
        let tiles = Cache::builder()
            .max_capacity(megabytes * 1024 * 1024)
            // Bo'sh tile ham joy egallaydi: kalit va yozuv uchun taxminan 128 bayt.
            .weigher(|_, tile: &CachedTile| u32::try_from(tile.body.len() + 128).unwrap_or(u32::MAX))
            .time_to_live(ttl)
            .build();
        Self(tiles)
    }

    /// Bir tile'ni bir vaqtda ko'p mijoz so'rasa ham, u bir marta chiziladi.
    async fn get(&self, state: &AppState, layer: &LayerRecord, tile: TileId) -> Result<CachedTile> {
        let key = CacheKey { layer_id: layer.id, version: layer.version, tile };
        self.0
            .try_get_with(key, async {
                state.metrics.tile_renders.fetch_add(1, Relaxed);
                let (body, mime) = match layer.raster() {
                    Some((file, extent)) => render_raster(state, file, extent, tile).await?,
                    None => (render_vector(state, layer, tile).await?, MIME),
                };
                let etag = format!("\"{}\"", hex::encode(&Sha256::digest(&body)[..12]));
                Ok(CachedTile { body: body.into(), etag: etag.into(), mime })
            })
            .await
            .map_err(shared_error)
    }
}

async fn render_vector(state: &AppState, layer: &LayerRecord, tile: TileId) -> Result<Vec<u8>> {
    let pool = &state.pool;
    let source = layer.source(pool).await?;
    let Some(search_box) = state.extents.search_box(pool, layer, &source, tile.bounds(MARGIN)).await? else {
        return Ok(Vec::new());
    };
    let mut body = render(pool, &source, tile, search_box).await?;
    if let Some(field) = label_field(layer, &source) {
        body.extend(render_labels(pool, &source, field, tile, search_box).await?);
    }
    Ok(body)
}

async fn render_raster(
    state: &AppState,
    file: &str,
    extent: [f64; 4],
    tile: TileId,
) -> Result<(Vec<u8>, &'static str)> {
    let viewport = raster::tile_viewport(tile.bounds(0.0));
    let directory = state.config.raster_dir.as_deref();
    let Some(image) = raster::draw(&state.pool, directory, file, extent, viewport).await? else {
        return Ok((Vec::new(), "image/png"));
    };
    let body = spawn_blocking(move || raster::encode(&image))
        .await
        .map_err(|error| Error::Internal(error.to_string()))??;
    let mime = if body.starts_with(JPEG_MAGIC) { "image/jpeg" } else { "image/png" };
    Ok((body, mime))
}

async fn tile(
    State(state): State<AppState>,
    principal: Principal,
    Path((name, z, x, y)): Path<(String, String, String, String)>,
    headers: HeaderMap,
) -> Result<Response> {
    let tile = TileId::parse(&z, &x, &y).ok_or_else(|| Error::bad_request("tile manzili noto'g'ri"))?;
    // Ruxsat har safar tekshiriladi: kesh faqat tile tanasini saqlaydi.
    let layer = record::find_by_name(&state.pool, &principal, &name).await?;
    state.metrics.tile_requests.fetch_add(1, Relaxed);
    let cached = state.tiles.get(&state, &layer, tile).await?;

    let caching = [(header::CACHE_CONTROL, "private, no-cache"), (header::ETAG, cached.etag.as_ref())];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|known| known.as_bytes() == cached.etag.as_bytes()) {
        return Ok((StatusCode::NOT_MODIFIED, caching).into_response());
    }
    if cached.body.is_empty() {
        return Ok((StatusCode::NO_CONTENT, caching).into_response());
    }
    Ok((caching, [(header::CONTENT_TYPE, cached.mime)], cached.body).into_response())
}

const GZIP_MAGIC: &[u8] = &[0x1F, 0x8B];

/// Asos xarita hammaga ochiq: u qatlam ma'lumotini saqlamaydi.
async fn basemap(
    State(state): State<AppState>,
    Path((z, x, y)): Path<(String, String, String)>,
) -> Result<Response> {
    let archive = state.basemap.as_ref().ok_or(Error::NotFound)?;
    let TileId { z, x, y } =
        TileId::parse(&z, &x, &y).ok_or_else(|| Error::bad_request("tile manzili noto'g'ri"))?;
    let caching = [(header::CACHE_CONTROL, "public, max-age=86400")];
    let Some(body) = archive.tile(z, x, y).await? else {
        return Ok((StatusCode::NO_CONTENT, caching).into_response());
    };
    let is_compressed = body.starts_with(GZIP_MAGIC);
    let mut response = (caching, [(header::CONTENT_TYPE, archive.format.mime())], body).into_response();
    if is_compressed {
        response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    Ok(response)
}

async fn render(
    pool: &PgPool,
    source: &VectorSource,
    tile: TileId,
    search_box: SearchBox,
) -> Result<Vec<u8>> {
    let columns: String = source
        .fields
        .iter()
        .map(|field| {
            let name = ident(&field.name);
            let cast = match field.kind {
                FieldType::Integer | FieldType::Boolean => "",
                FieldType::Real => "::float8",
                FieldType::Text | FieldType::Date | FieldType::Other => "::text",
            };
            format!(", t.{name}{cast} AS {name}")
        })
        .collect();
    // Ichki nomlar foydalanuvchi ustunlari bilan to'qnashmasligi uchun `__` bilan boshlanadi.
    let sql = format!(
        "WITH __features AS (
            SELECT ST_AsMVTGeom(ST_Transform(ST_Force2D({geom}), 3857),
                       ST_MakeEnvelope($1, $2, $3, $4, 3857)::box2d, {EXTENT}, {BUFFER}, true) AS __geom,
                   {id}::bigint AS __id{columns}
            FROM {table} t
            WHERE {search}
            LIMIT {MAX_FEATURES})
         SELECT coalesce(ST_AsMVT(__features, $10, {EXTENT}, '__geom', '__id'), '')
         FROM __features WHERE __geom IS NOT NULL",
        geom = source.geom_sql(),
        id = source.id_sql(),
        table = source.table_sql(),
        search = SearchBox::sql(source, 5),
    );
    let mut query = sqlx::query_scalar(&sql);
    for number in tile.bounds(0.0).into_iter().chain(search_box.parameters()) {
        query = query.bind(number);
    }
    Ok(query.bind(&source.layer_name).fetch_one(pool).await?)
}

/// Poligon bir nechta tile'ga bo'linadi va yozuvi har birida takrorlanardi. Shuning uchun yozuv nuqtasi
/// alohida qatlamda, faqat o'zi tushgan tile'da beriladi.
fn label_field<'a>(layer: &LayerRecord, source: &'a VectorSource) -> Option<&'a str> {
    let field = source.field(layer.style.label_field.as_deref()?)?;
    (source.kind() == GeometryKind::Polygon).then_some(field.name.as_str())
}

async fn render_labels(
    pool: &PgPool,
    source: &VectorSource,
    field: &str,
    tile: TileId,
    search_box: SearchBox,
) -> Result<Vec<u8>> {
    let sql = format!(
        "WITH points AS (
            SELECT ST_Transform(ST_PointOnSurface(ST_Force2D({geom})), {WEB_MERCATOR}) AS point, t.{field}::text AS label
            FROM {table} t WHERE {search} AND t.{field} IS NOT NULL LIMIT {MAX_LABELS}),
         labels AS (
            SELECT label, ST_AsMVTGeom(point, ST_MakeEnvelope($1, $2, $3, $4, {WEB_MERCATOR})::box2d, {EXTENT}, 0, true) AS geom
            FROM points
            WHERE ST_X(point) >= $1 AND ST_X(point) < $3 AND ST_Y(point) > $2 AND ST_Y(point) <= $4)
         SELECT coalesce(ST_AsMVT(labels, $10, {EXTENT}, 'geom'), '') FROM labels WHERE geom IS NOT NULL",
        geom = source.geom_sql(),
        field = ident(field),
        table = source.table_sql(),
        search = SearchBox::sql(source, 5),
    );
    let mut query = sqlx::query_scalar(&sql);
    for number in tile.bounds(0.0).into_iter().chain(search_box.parameters()) {
        query = query.bind(number);
    }
    Ok(query.bind(format!("{}__label", source.layer_name)).fetch_one(pool).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_tiles_are_accepted() {
        assert_eq!(TileId::parse("1", "1", "0.pbf"), Some(TileId { z: 1, x: 1, y: 0 }));
        for (z, x, y) in
            [("1", "2", "0"), ("25", "0", "0"), ("40", "0", "0"), ("1", "-1", "0"), ("a", "0", "0")]
        {
            assert_eq!(TileId::parse(z, x, y), None);
        }
    }

    #[test]
    fn bounds_stay_inside_the_world() {
        let world = [-WEB_MERCATOR_HALF, -WEB_MERCATOR_HALF, WEB_MERCATOR_HALF, WEB_MERCATOR_HALF];
        let actual = TileId { z: 0, x: 0, y: 0 }.bounds(0.1);
        assert!(actual.iter().zip(world).all(|(a, b)| (a - b).abs() < 1e-6));
    }
}
