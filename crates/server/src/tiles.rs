//! Mapbox Vector Tile: `PostGIS`da yasaladi, xotirada keshlanadi.

use std::{f64::consts::PI, sync::Arc, time::Duration};

use axum::{
    Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use moka::future::Cache;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use yergis_core::FieldType;

use crate::{
    auth::Principal,
    error::{Error, Result},
    features::store,
    layers::{
        LayerRecord, VectorSource,
        publish::{WEB_MERCATOR, WGS84},
        record,
    },
    sql::ident,
    state::AppState,
};

const MAX_ZOOM: u8 = 24;
const MAX_FEATURES: i64 = 50_000;
const EXTENT: i32 = 4096;
const BUFFER: i32 = 128;
const WEB_MERCATOR_HALF: f64 = PI * 6_378_137.0;
const MIME: &str = "application/vnd.mapbox-vector-tile";

pub fn routes() -> Router<AppState> {
    Router::new().route("/tiles/{layer}/{z}/{x}/{y}", get(tile))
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
}

/// Web Mercator'dagi qatlam qamrovi; `None` – qatlam bo'sh.
type Extent = Option<[f64; 4]>;

#[derive(Clone)]
pub struct TileCache {
    tiles: Cache<CacheKey, CachedTile>,
    /// Kalit: qatlam va uning versiyasi.
    extents: Cache<(i64, i64), Extent>,
}

impl TileCache {
    pub fn new(megabytes: u64, ttl_seconds: u64) -> Self {
        let ttl = Duration::from_secs(ttl_seconds);
        let tiles = Cache::builder()
            .max_capacity(megabytes * 1024 * 1024)
            // Bo'sh tile ham joy egallaydi: kalit va yozuv uchun taxminan 128 bayt.
            .weigher(|_, tile: &CachedTile| u32::try_from(tile.body.len() + 128).unwrap_or(u32::MAX))
            .time_to_live(ttl)
            .build();
        Self { tiles, extents: Cache::builder().max_capacity(10_000).time_to_live(ttl).build() }
    }

    /// Bir tile'ni bir vaqtda ko'p mijoz so'rasa ham, baza bir marta ishlaydi.
    async fn get(&self, pool: &PgPool, layer: &LayerRecord, tile: TileId) -> Result<CachedTile> {
        let key = CacheKey { layer_id: layer.id, version: layer.version, tile };
        self.tiles
            .try_get_with(key, async {
                let source = layer.source(pool).await?;
                let body = match self.search_box(pool, layer, &source, tile).await? {
                    Some(search_box) => render(pool, &source, tile, search_box).await?,
                    None => Vec::new(),
                };
                let etag = format!("\"{}\"", hex::encode(&Sha256::digest(&body)[..12]));
                Ok(CachedTile { body: body.into(), etag: etag.into() })
            })
            .await
            .map_err(shared_error)
    }

    /// Indeks bo'yicha qidiriladigan to'rtburchak; `None` – tile'da obyekt bo'lishi mumkin emas.
    ///
    /// UTM kabi mahalliy tizimlar faqat o'z hududida ishlaydi: butun dunyo yoki uzoq tile
    /// chegarasini ularga o'girib bo'lmaydi. Shuning uchun u avval qatlam qamroviga qirqiladi.
    async fn search_box(
        &self,
        pool: &PgPool,
        layer: &LayerRecord,
        source: &VectorSource,
        tile: TileId,
    ) -> Result<Option<[f64; 4]>> {
        let bounds = tile.bounds(f64::from(BUFFER) / f64::from(EXTENT));
        if matches!(source.srid, WGS84 | WEB_MERCATOR) {
            return Ok(Some(bounds));
        }
        let extent = self
            .extents
            .try_get_with((layer.id, layer.version), store::extent(pool, source, WEB_MERCATOR))
            .await
            .map_err(shared_error)?;
        Ok(extent.and_then(|extent| intersect(bounds, extent)))
    }
}

/// Kesh xatoni kutayotgan hamma so'rovga `Arc` ichida beradi.
fn shared_error(error: Arc<Error>) -> Error {
    let (status, message) = error.status_and_message();
    if status == StatusCode::NOT_FOUND { Error::NotFound } else { Error::Internal(message) }
}

/// Qamrovga bir metr zaxira qo'shiladi: o'girishdagi yaxlitlash chetdagi obyektni yo'qotmasin.
fn intersect(tile: [f64; 4], extent: [f64; 4]) -> Option<[f64; 4]> {
    let west = tile[0].max(extent[0] - 1.0);
    let south = tile[1].max(extent[1] - 1.0);
    let east = tile[2].min(extent[2] + 1.0);
    let north = tile[3].min(extent[3] + 1.0);
    (west < east && south < north).then_some([west, south, east, north])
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
    let cached = state.tiles.get(&state.pool, &layer, tile).await?;

    let caching = [(header::CACHE_CONTROL, "private, no-cache"), (header::ETAG, cached.etag.as_ref())];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|known| known.as_bytes() == cached.etag.as_bytes()) {
        return Ok((StatusCode::NOT_MODIFIED, caching).into_response());
    }
    if cached.body.is_empty() {
        return Ok((StatusCode::NO_CONTENT, caching).into_response());
    }
    Ok((caching, [(header::CONTENT_TYPE, MIME)], cached.body).into_response())
}

async fn render(pool: &PgPool, source: &VectorSource, tile: TileId, search_box: [f64; 4]) -> Result<Vec<u8>> {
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
            WHERE {geom} && ST_Transform(ST_Segmentize(ST_MakeEnvelope($5, $6, $7, $8, 3857), {segment}), {srid})
            LIMIT {MAX_FEATURES})
         SELECT coalesce(ST_AsMVT(__features, $9, {EXTENT}, '__geom', '__id'), '')
         FROM __features WHERE __geom IS NOT NULL",
        geom = source.geom_sql(),
        id = source.id_sql(),
        table = source.table_sql(),
        srid = source.srid,
        // Mahalliy tizimda to'rtburchak qirrasi egri chiziqqa aylanadi, oraliq nuqtalar shuni hisobga oladi.
        segment = (search_box[2] - search_box[0]).max(search_box[3] - search_box[1]) / 16.0,
    );
    let mut query = sqlx::query_scalar(&sql);
    for corner in tile.bounds(0.0).into_iter().chain(search_box) {
        query = query.bind(corner);
    }
    Ok(query.bind(&source.layer_name).fetch_one(pool).await?)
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
