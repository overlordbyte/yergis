use axum::{Json, extract::State};
use sqlx::PgExecutor;
use yergis_core::{AuditEntry, Capability};

use crate::{auth::Principal, error::Result, state::AppState};

const PAGE_SIZE: i64 = 200;

pub async fn record(
    executor: impl PgExecutor<'_>,
    username: Option<&str>,
    action: &str,
    target: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO yergis.audit_log (username, action, target) VALUES ($1, $2, $3)")
        .bind(username)
        .bind(action)
        .bind(target)
        .execute(executor)
        .await?;
    Ok(())
}

pub async fn list(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<AuditEntry>>> {
    principal.require(Capability::ManageUsers)?;
    let rows: Vec<(i64, String, Option<String>, String, String)> = sqlx::query_as(
        "SELECT id, to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS'), username, action, target
         FROM yergis.audit_log ORDER BY id DESC LIMIT $1",
    )
    .bind(PAGE_SIZE)
    .fetch_all(&state.pool)
    .await?;
    let entries = rows
        .into_iter()
        .map(|(id, at, username, action, target)| AuditEntry { id, at, username, action, target })
        .collect();
    Ok(Json(entries))
}
