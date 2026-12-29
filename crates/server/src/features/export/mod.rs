//! Qatlamni faylga chiqarish: `GeoJSON`, `GeoPackage`, Shapefile va Excel. Koordinatalar WGS 84 da.

mod excel;
mod geopackage;
mod shapefile;

use axum::{
    Router,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::task::spawn_blocking;

use super::{
    filter::Filter,
    store::{self, Selection},
};
use crate::{
    auth::Principal,
    error::{Error, Result},
    layers::{VectorSource, record},
    state::AppState,
};

const MAX_FEATURES: i64 = 500_000;

pub fn routes() -> Router<AppState> {
    Router::new().route("/layers/{id}/export", get(export))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    GeoJson,
    Gpkg,
    Shp,
    Xlsx,
}

impl Format {
    const fn extension_and_mime(self) -> (&'static str, &'static str) {
        match self {
            Self::GeoJson => ("geojson", "application/geo+json"),
            Self::Gpkg => ("gpkg", "application/geopackage+sqlite3"),
            Self::Shp => ("zip", "application/zip"),
            Self::Xlsx => ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        }
    }
}

/// Geometriya – ikki o'lchamli WKB.
pub struct Row {
    pub id: i64,
    pub wkb: Option<Vec<u8>>,
    pub properties: Map<String, Value>,
}

#[derive(Deserialize)]
struct ExportQuery {
    format: Format,
    filter: Option<String>,
}

async fn export(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    query: Result<Query<ExportQuery>, QueryRejection>,
) -> Result<Response> {
    let Query(ExportQuery { format, filter }) = query?;
    let source = record::find(&state.pool, &principal, id).await?.source(&state.pool).await?;
    let filter = filter.filter(|text| !text.trim().is_empty());
    let selection = Selection {
        filter: filter.map(|text| Filter::parse(&text, &source.fields)).transpose()?,
        limit: MAX_FEATURES,
        ..Selection::default()
    };
    let count = store::count(&state.pool, &source, &selection).await?;
    if count > MAX_FEATURES {
        return Err(Error::BadRequest(format!(
            "{count} ta obyekt juda ko'p: filtr bilan {MAX_FEATURES} tagacha kamaytiring"
        )));
    }

    let (extension, mime) = format.extension_and_mime();
    let name = format!("{}.{extension}", source.layer_name);
    let body = match format {
        Format::GeoJson => {
            let features = store::select_all(&state.pool, &source, &selection).await?;
            serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features }))
                .map_err(|error| Error::Internal(error.to_string()))?
        }
        Format::Gpkg | Format::Shp | Format::Xlsx => {
            let rows = store::select_wkb(&state.pool, &source, &selection).await?;
            spawn_blocking(move || encode(format, &source, &rows))
                .await
                .map_err(|error| Error::Internal(error.to_string()))??
        }
    };
    let headers = [
        (header::CONTENT_TYPE, mime.to_owned()),
        // Qatlam nomi faqat lotin harfi, raqam va `_` dan iborat, ekranlash shart emas.
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
    ];
    Ok((headers, body).into_response())
}

fn encode(format: Format, source: &VectorSource, rows: &[Row]) -> Result<Vec<u8>> {
    let failed = |error: String| Error::Internal(format!("fayl yaratilmadi: {error}"));
    match format {
        Format::Gpkg => geopackage::write(source, rows).map_err(|error| failed(error.to_string())),
        Format::Shp => shapefile::write(source, rows).map_err(|error| failed(error.to_string())),
        Format::Xlsx => excel::write(source, rows).map_err(|error| failed(error.to_string())),
        Format::GeoJson => Err(failed("format".into())),
    }
}
