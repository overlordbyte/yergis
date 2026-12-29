use std::{sync::Arc, time::Duration};

use moka::future::Cache;
use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::{
    config::Config, error::Result, extent::ExtentCache, mbtiles::Archive, metrics::Metrics,
    routing::NetworkCache, tiles::TileCache,
};

const LOGIN_WINDOW: Duration = Duration::from_secs(300);
const BASIC_SESSION: Duration = Duration::from_secs(3600);
const PARALLEL_IMPORTS: usize = 2;
const TRACKED_LOGINS: u64 = 100_000;

#[derive(Clone)]
pub struct AppState {
    pub(crate) pool: PgPool,
    pub(crate) config: Arc<Config>,
    pub(crate) tiles: TileCache,
    pub(crate) extents: ExtentCache,
    pub(crate) basemap: Option<Archive>,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) imports: Arc<Semaphore>,
    /// So'nggi muvaffaqiyatsiz kirish urinishlari soni.
    pub(crate) failed_logins: Cache<String, u32>,
    /// `Authorization: Basic` yuborgan dasturlar sessiyasi; kalit – sarlavha xeshi.
    pub(crate) basic_sessions: Cache<Vec<u8>, String>,
    pub(crate) networks: NetworkCache,
}

impl AppState {
    /// # Errors
    /// Sozlamada ko'rsatilgan fayl ochilmasa.
    pub fn new(pool: PgPool, config: Config) -> Result<Self> {
        Ok(Self {
            basemap: config.basemap_file.as_deref().map(Archive::open).transpose()?,
            pool,
            tiles: TileCache::new(config.tile_cache_mb, config.tile_cache_ttl),
            extents: ExtentCache::new(config.tile_cache_ttl),
            metrics: Arc::default(),
            imports: Arc::new(Semaphore::new(PARALLEL_IMPORTS)),
            failed_logins: Cache::builder().max_capacity(TRACKED_LOGINS).time_to_live(LOGIN_WINDOW).build(),
            basic_sessions: Cache::builder().max_capacity(TRACKED_LOGINS).time_to_live(BASIC_SESSION).build(),
            networks: NetworkCache::new(),
            config: Arc::new(config),
        })
    }
}
