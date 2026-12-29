use std::{sync::Arc, time::Duration};

use moka::future::Cache;
use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::{config::Config, extent::ExtentCache, tiles::TileCache};

const LOGIN_WINDOW: Duration = Duration::from_secs(300);
const PARALLEL_IMPORTS: usize = 2;
const TRACKED_LOGINS: u64 = 100_000;

#[derive(Clone)]
pub struct AppState {
    pub(crate) pool: PgPool,
    pub(crate) config: Arc<Config>,
    pub(crate) tiles: TileCache,
    pub(crate) extents: ExtentCache,
    pub(crate) imports: Arc<Semaphore>,
    /// So'nggi muvaffaqiyatsiz kirish urinishlari soni.
    pub(crate) failed_logins: Cache<String, u32>,
}

impl AppState {
    #[must_use]
    pub fn new(pool: PgPool, config: Config) -> Self {
        Self {
            pool,
            tiles: TileCache::new(config.tile_cache_mb, config.tile_cache_ttl),
            extents: ExtentCache::new(config.tile_cache_ttl),
            imports: Arc::new(Semaphore::new(PARALLEL_IMPORTS)),
            failed_logins: Cache::builder().max_capacity(TRACKED_LOGINS).time_to_live(LOGIN_WINDOW).build(),
            config: Arc::new(config),
        }
    }
}
