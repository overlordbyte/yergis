//! Foydalanuvchilar, rollar va amallar jurnali.

pub mod audit;
mod roles;
mod users;

use axum::{
    Router,
    routing::{get, put},
};
use sqlx::PgConnection;

use crate::{
    error::{Error, Result},
    state::AppState,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}", axum::routing::patch(users::update))
        .route("/roles", get(roles::list).post(roles::create))
        .route("/roles/{id}", put(roles::update).delete(roles::delete))
        .route("/audit", get(audit::list))
}

/// Tizim boshqaruvchisiz qolib ketmasligini tekshiradi. Tranzaksiya oxirida chaqiriladi.
async fn ensure_manager_remains(connection: &mut PgConnection) -> Result<()> {
    // Bir vaqtda ikki admin bir-birini o'chirib qo'ymasligi uchun navbatga qo'yamiz.
    sqlx::query("LOCK TABLE yergis.users IN SHARE ROW EXCLUSIVE MODE").execute(&mut *connection).await?;
    let remains: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM yergis.users u JOIN yergis.roles r ON r.id = u.role_id
            WHERE u.active AND 'manage_users' = ANY (r.capabilities))",
    )
    .fetch_one(connection)
    .await?;
    if remains {
        Ok(())
    } else {
        Err(Error::Conflict("kamida bitta faol administrator qolishi kerak".into()))
    }
}
