//! Obyektlar (feature): o'qish, filtrlash va tahrirlash.

mod attachments;
pub mod export;
pub mod filter;
mod history;
mod routes;
pub mod search;
pub mod store;
pub mod summary;
pub mod writer;

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    routes::routes()
        .merge(history::routes())
        .merge(export::routes())
        .merge(search::routes())
        .merge(attachments::routes())
}
