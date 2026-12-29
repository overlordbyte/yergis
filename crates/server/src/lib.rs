//! `YerGIS` server: HTTP qatlami, ruxsatlar va `PostGIS` bilan ishlash.

mod admin;
mod analysis;
mod auth;
pub mod config;
pub mod db;
mod error;
mod extent;
mod features;
mod interop;
mod layers;
mod mbtiles;
mod metrics;
mod raster;
mod rings;
mod routing;
mod sql;
mod state;
mod tiles;
mod viewport;
mod web;
mod wkb;

use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::{HeaderName, HeaderValue, header},
    middleware::from_fn_with_state,
    routing::get,
};
use tokio::net::TcpListener;
use tower_http::{compression::CompressionLayer, set_header::SetResponseHeaderLayer, trace::TraceLayer};

pub use error::{Error, Result};
pub use state::AppState;

use crate::config::Config;

const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; connect-src 'self' https:; \
    worker-src blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Bazaga ulanadi, migratsiyalarni bajaradi va to'xtatish signaligacha ishlaydi.
///
/// # Errors
/// Bazaga ulanib bo'lmasa yoki port band bo'lsa.
pub async fn serve(config: Config) -> Result<()> {
    let pool = db::connect(db::parse_url(&config.database_url)?, config.max_connections).await?;
    db::prepare(&pool, config.admin_password.as_deref()).await?;

    let address = config.listen;
    let state = AppState::new(pool, config)?;
    let listener = TcpListener::bind(address).await.map_err(Error::Io)?;
    tracing::info!("YerGIS ishga tushdi: http://{address}");
    axum::serve(listener, router(state)).with_graceful_shutdown(shutdown_signal()).await.map_err(Error::Io)
}

/// Barcha yo'llar.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .merge(auth::routes())
        .merge(layers::routes(state.config.max_upload_mb * 1024 * 1024))
        .merge(features::routes())
        .merge(analysis::routes())
        .merge(routing::routes())
        .merge(admin::routes())
        .route("/config", get(web::client_config));

    Router::new()
        .nest("/api", api)
        .merge(tiles::routes().layer(from_fn_with_state(state.clone(), auth::accept_basic)))
        .merge(interop::routes(&state))
        .route("/healthz", get(health))
        .route("/metrics", get(metrics::report))
        .fallback(web::asset)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(CompressionLayer::new())
        .layer(header_layer(header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY))
        .layer(header_layer(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header_layer(header::REFERRER_POLICY, "strict-origin-when-cross-origin"))
        .layer(from_fn_with_state(state.clone(), metrics::track))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

fn header_layer(name: HeaderName, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
}

async fn health(axum::extract::State(state): axum::extract::State<AppState>) -> Result<Json<&'static str>> {
    sqlx::query("SELECT 1").execute(&state.pool).await?;
    Ok(Json("ok"))
}

async fn shutdown_signal() {
    let interrupt = async { tokio::signal::ctrl_c().await.ok() };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => signal.recv().await,
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = interrupt => {}, _ = terminate => {} }
    tracing::info!("server to'xtatilmoqda");
}
