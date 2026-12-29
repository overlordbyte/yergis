//! O'zgarishlar tarixi: ko'rish va oldingi holatga qaytarish.

use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::QueryRejection},
    routing::{get, post},
};
use serde::Deserialize;
use sqlx::types::Json as SqlJson;
use yergis_core::{Feature, HistoryAction, HistoryEntry};

use super::{store, writer::Writer};
use crate::{auth::Principal, error::Result, layers::record, state::AppState};

const PAGE_SIZE: i64 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/layers/{id}/history", get(list))
        .route("/layers/{id}/history/{entry}/restore", post(restore))
}

/// `feature_id` bo'lmasa, qatlamdan o'chirilgan obyektlar qaytadi.
#[derive(Deserialize)]
struct ListQuery {
    feature_id: Option<i64>,
}

type Row =
    (i64, i64, String, Option<String>, String, Option<SqlJson<serde_json::Map<String, serde_json::Value>>>);

/// Tarixda yashirilgan eski qiymatlar bo'lishi mumkin, shuning uchun faqat tahrirlovchilarga ochiq.
async fn list(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Vec<HistoryEntry>>> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Query(ListQuery { feature_id }) = query?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, feature_id, to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS'), username, action, properties
         FROM yergis.feature_history
         WHERE layer_id = $1 AND CASE WHEN $2::bigint IS NULL THEN action = 'delete' ELSE feature_id = $2 END
         ORDER BY id DESC LIMIT $3",
    )
    .bind(source.layer_id)
    .bind(feature_id)
    .bind(PAGE_SIZE)
    .fetch_all(&state.pool)
    .await?;
    let entries = rows
        .into_iter()
        .filter_map(|(id, feature_id, at, username, action, properties)| {
            let action: HistoryAction = action.parse().ok()?;
            let properties = properties.map(|properties| properties.0);
            Some(HistoryEntry { id, feature_id, at, username, action, properties })
        })
        .collect();
    Ok(Json(entries))
}

async fn restore(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, entry)): Path<(i64, i64)>,
) -> Result<Json<Feature>> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    let feature_id = writer.restore(entry).await?;
    transaction.commit().await?;
    Ok(Json(store::find(&state.pool, &source, feature_id).await?))
}
