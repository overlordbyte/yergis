//! Qatlam qamrovi va indeks bo'yicha qidirish to'rtburchagi.

use std::{sync::Arc, time::Duration};

use axum::http::StatusCode;
use moka::future::Cache;
use sqlx::PgPool;

use crate::{
    error::{Error, Result},
    features::store,
    layers::{
        LayerRecord, VectorSource,
        publish::{WEB_MERCATOR, WGS84},
    },
};

/// Web Mercator'dagi qamrov; `None` – qatlam bo'sh. Kalit: qatlam va uning versiyasi.
#[derive(Clone)]
pub struct ExtentCache(Cache<(i64, i64), Option<[f64; 4]>>);

impl ExtentCache {
    pub fn new(ttl_seconds: u64) -> Self {
        let ttl = Duration::from_secs(ttl_seconds);
        Self(Cache::builder().max_capacity(10_000).time_to_live(ttl).build())
    }

    /// `bounds` – Web Mercator'da. `None` – u yerda obyekt bo'lishi mumkin emas.
    ///
    /// UTM kabi mahalliy tizimlar faqat o'z hududida ishlaydi: butun dunyo yoki uzoq joy
    /// chegarasini ularga o'girib bo'lmaydi. Shuning uchun u avval qatlam qamroviga qirqiladi.
    pub async fn search_box(
        &self,
        pool: &PgPool,
        layer: &LayerRecord,
        source: &VectorSource,
        bounds: [f64; 4],
    ) -> Result<Option<SearchBox>> {
        if matches!(source.srid, WGS84 | WEB_MERCATOR) {
            return Ok(Some(SearchBox(bounds)));
        }
        let extent = self
            .0
            .try_get_with((layer.id, layer.version), store::extent(pool, source, WEB_MERCATOR))
            .await
            .map_err(shared_error)?;
        Ok(extent.and_then(|extent| intersect(bounds, extent)).map(SearchBox))
    }
}

/// Qatlam tizimiga xavfsiz o'giriladigan Web Mercator to'rtburchagi.
#[derive(Debug, Clone, Copy)]
pub struct SearchBox([f64; 4]);

impl SearchBox {
    /// Indeksdan foydalanadigan shart. `first` dan boshlab beshta parametr kutadi.
    pub fn sql(source: &VectorSource, first: usize) -> String {
        let [west, south, east, north, step] = [0, 1, 2, 3, 4].map(|index| first + index);
        // Mahalliy tizimda to'rtburchak qirrasi egri chiziqqa aylanadi, oraliq nuqtalar shuni hisobga oladi.
        format!(
            "{geom} && ST_Transform(ST_Segmentize(
                ST_MakeEnvelope(${west}, ${south}, ${east}, ${north}, {WEB_MERCATOR}), ${step}::float8), {srid})",
            geom = source.geom_sql(),
            srid = source.srid,
        )
    }

    pub fn parameters(self) -> [f64; 5] {
        let [west, south, east, north] = self.0;
        [west, south, east, north, (east - west).max(north - south) / 16.0]
    }
}

/// Kesh xatoni kutayotgan hamma so'rovga `Arc` ichida beradi.
pub fn shared_error(error: Arc<Error>) -> Error {
    let (status, message) = error.status_and_message();
    match status {
        StatusCode::NOT_FOUND => Error::NotFound,
        StatusCode::BAD_REQUEST => Error::BadRequest(message),
        StatusCode::UNAUTHORIZED => Error::InvalidCredentials,
        StatusCode::TOO_MANY_REQUESTS => Error::TooManyAttempts,
        _ => Error::Internal(message),
    }
}

/// Qamrovga bir metr zaxira qo'shiladi: o'girishdagi yaxlitlash chetdagi obyektni yo'qotmasin.
fn intersect(area: [f64; 4], extent: [f64; 4]) -> Option<[f64; 4]> {
    let west = area[0].max(extent[0] - 1.0);
    let south = area[1].max(extent[1] - 1.0);
    let east = area[2].min(extent[2] + 1.0);
    let north = area[3].min(extent[3] + 1.0);
    (west < east && south < north).then_some([west, south, east, north])
}
