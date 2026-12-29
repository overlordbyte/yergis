//! `MBTiles`: bitta `SQLite` faylidagi tayyor tile'lar.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use tokio::task::spawn_blocking;

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileFormat {
    Png,
    Jpeg,
    Webp,
    Vector,
}

impl TileFormat {
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Vector => "application/vnd.mapbox-vector-tile",
        }
    }
}

#[derive(Clone)]
pub struct Archive {
    connection: Arc<Mutex<Connection>>,
    pub format: TileFormat,
    pub max_zoom: u8,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let failed = |error: rusqlite::Error| {
            Error::Internal(format!("MBTiles fayli ochilmadi ({}): {error}", path.display()))
        };
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(failed)?;
        let metadata = |name: &str| -> Result<Option<String>> {
            connection
                .query_row("SELECT value FROM metadata WHERE name = ?1", [name], |row| row.get(0))
                .optional()
                .map_err(failed)
        };
        let format = match metadata("format")?.as_deref() {
            Some("pbf") => TileFormat::Vector,
            Some("jpg" | "jpeg") => TileFormat::Jpeg,
            Some("webp") => TileFormat::Webp,
            _ => TileFormat::Png,
        };
        let max_zoom = match metadata("maxzoom")?.and_then(|text| text.parse().ok()) {
            Some(zoom) => zoom,
            None => connection
                .query_row("SELECT coalesce(max(zoom_level), 0) FROM tiles", [], |row| row.get(0))
                .map_err(failed)?,
        };
        Ok(Self { connection: Arc::new(Mutex::new(connection)), format, max_zoom })
    }

    /// `y` – odatdagi (XYZ) hisobda, `MBTiles` ichida esa qatorlar pastdan sanaladi.
    pub async fn tile(&self, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>> {
        let connection = Arc::clone(&self.connection);
        let row = (1_u32 << z) - 1 - y;
        let read = move || {
            let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
            connection
                .prepare_cached("SELECT tile_data FROM tiles WHERE zoom_level = ?1 AND tile_column = ?2 AND tile_row = ?3")?
                .query_row((z, x, row), |row| row.get(0))
                .optional()
        };
        let tile = spawn_blocking(read).await.map_err(|error| Error::Internal(error.to_string()))?;
        tile.map_err(|error| Error::Internal(format!("MBTiles o'qilmadi: {error}")))
    }
}
