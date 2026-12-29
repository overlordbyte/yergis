//! Boshqa GIS dasturlar uchun mos API'lar; begona saytlardan ham ochiq.

mod arcgis;
mod nominatim;
mod ogc;
mod wfs;
mod wms;
mod xml;

use axum::{
    Router,
    http::{HeaderMap, Method, header},
    middleware::from_fn_with_state,
    routing::get,
};
use tower_http::cors::{Any, CorsLayer};

use crate::{auth::accept_basic, header_layer, state::AppState};

pub fn routes(state: &AppState) -> Router<AppState> {
    // Cookie'ga ruxsat berilmaydi, shuning uchun begona sayt tokensiz faqat ochiq qatlamlarni o'qiydi.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    let arcgis = arcgis::routes().layer(from_fn_with_state(state.clone(), arcgis::unwrap_token));
    Router::new()
        .nest("/ogc", ogc::routes())
        // GDAL va QGIS manzilni oxirgi chiziqcha bilan ham so'raydi.
        .route("/ogc/", get(ogc::landing))
        .nest("/nominatim", nominatim::routes())
        .nest("/arcgis/rest", arcgis)
        .nest("/arcgis/tokens", arcgis::token_routes())
        .route("/wms", get(wms::handle))
        .route("/wfs", get(wfs::handle))
        // Dastur mehmon sifatida olgan javobini kirgandan keyin ham ishlatib yurmasin.
        .layer(header_layer(header::CACHE_CONTROL, "no-store"))
        .layer(from_fn_with_state(state.clone(), accept_basic))
        .layer(cors)
}

/// Havolalar uchun tashqi manzil: teskari proksi ortida ham to'g'ri chiqadi.
fn base_url(headers: &HeaderMap) -> String {
    let get = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let scheme = get("x-forwarded-proto").filter(|scheme| *scheme == "https").unwrap_or("http");
    let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or("localhost");
    format!("{scheme}://{host}")
}
