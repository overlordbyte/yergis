//! Boshqa GIS dasturlar uchun mos API'lar. Faqat o'qish; begona saytlardan ham ochiq.

mod arcgis;
mod ogc;

use axum::{
    Router,
    http::{HeaderMap, Method, header},
};
use tower_http::cors::{Any, CorsLayer};

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    // Cookie'ga ruxsat berilmaydi, shuning uchun begona sayt faqat ochiq qatlamlarni o'qiydi.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    Router::new()
        .nest("/ogc", ogc::routes())
        // GDAL va QGIS manzilni oxirgi chiziqcha bilan ham so'raydi.
        .route("/ogc/", axum::routing::get(ogc::landing))
        .nest("/arcgis/rest", arcgis::routes())
        .layer(cors)
}

/// Havolalar uchun tashqi manzil: teskari proksi ortida ham to'g'ri chiqadi.
fn base_url(headers: &HeaderMap) -> String {
    let get = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let scheme = get("x-forwarded-proto").filter(|scheme| *scheme == "https").unwrap_or("http");
    let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or("localhost");
    format!("{scheme}://{host}")
}
