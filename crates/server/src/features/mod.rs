//! Obyektlar (feature): o'qish, filtrlash va tahrirlash.

pub mod filter;
mod history;
mod routes;
pub mod store;
pub mod writer;

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    routes::routes().merge(history::routes())
}
