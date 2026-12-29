//! Binar ichiga joylangan veb-interfeys.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;
use yergis_core::{Basemap, BasemapKind, ClientConfig};

use crate::{error::Error, mbtiles::TileFormat, state::AppState};

const EXTERNAL_MAX_ZOOM: u8 = 19;

#[derive(RustEmbed)]
#[folder = "../../dist"]
// Release binar interfeyssiz chiqib ketmasin: `cargo xtask build` avval `dist/` ni yaratadi.
#[cfg_attr(debug_assertions, allow_missing = true)]
struct Assets;

pub async fn client_config(State(state): State<AppState>) -> Json<ClientConfig> {
    let config = &state.config;
    let own = state.basemap.as_ref().map(|archive| Basemap {
        kind: if archive.format == TileFormat::Vector { BasemapKind::Vector } else { BasemapKind::Raster },
        url: "/basemap/{z}/{x}/{y}".into(),
        attribution: config.basemap_attribution.clone(),
        max_zoom: archive.max_zoom,
    });
    let external = || Basemap {
        kind: BasemapKind::Raster,
        url: config.basemap_url.clone(),
        attribution: config.basemap_attribution.clone(),
        max_zoom: EXTERNAL_MAX_ZOOM,
    };
    let basemap = own.or_else(|| (!config.basemap_url.is_empty()).then(external));
    Json(ClientConfig { version: env!("CARGO_PKG_VERSION").into(), basemap })
}

pub async fn asset(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return Error::NotFound.into_response();
    }
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let Some(file) = Assets::get(path) else {
        return Error::NotFound.into_response();
    };
    let etag = format!("\"{}\"", hex::encode(&file.metadata.sha256_hash()[..16]));
    if headers.get(header::IF_NONE_MATCH).is_some_and(|known| known.as_bytes() == etag.as_bytes()) {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let headers = [
        (header::CONTENT_TYPE, mime.to_string()),
        (header::CACHE_CONTROL, "no-cache".into()),
        (header::ETAG, etag),
    ];
    (headers, file.data).into_response()
}
