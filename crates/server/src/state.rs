use std::{sync::Arc, time::Duration};

use moka::future::Cache;
use sqlx::PgPool;

use crate::{config::Config, tiles::TileCache};

const LOGIN_WINDOW: Duration = Duration::from_secs(300);
const TRACKED_LOGINS: u64 = 100_000;

#[derive(Clone)]
pub struct AppState {
    pub(crate) pool: PgPool,
    pub(crate) config: Arc<Config>,
    pub(crate) tiles: TileCache,
    /// So'nggi muvaffaqiyatsiz kirish urinishlari soni.
    pub(crate) failed_logins: Cache<String, u32>,
}

impl AppState {
    #[must_use]
    pub fn new(pool: PgPool, config: Config) -> Self {
        Self {
            pool,
            tiles: TileCache::new(config.tile_cache_mb, config.tile_cache_ttl),
            failed_logins: Cache::builder().max_capacity(TRACKED_LOGINS).time_to_live(LOGIN_WINDOW).build(),
            config: Arc::new(config),
        }
    }
}
