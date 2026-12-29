//! Barcha ko'rinadigan qatlamlar bo'yicha qidiruv: kadastr raqami, nom, manzil.

use axum::{
    Json, Router,
    extract::{Query, State, rejection::QueryRejection},
    routing::get,
};
use serde::Deserialize;
use sqlx::PgPool;
use yergis_core::SearchHit;

use crate::{
    auth::Principal,
    error::Result,
    layers::{LayerRecord, record},
    sql::ident,
    state::AppState,
};

const MIN_LENGTH: usize = 2;
const HITS_PER_LAYER: i64 = 8;
const MAX_HITS: usize = 30;
/// Indekssiz katta jadval butun qidiruvni to'xtatib qo'ymasin.
const LAYER_TIME_LIMIT: &str = "SET LOCAL statement_timeout = '2s'";

pub fn routes() -> Router<AppState> {
    Router::new().route("/search", get(search))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> Result<Json<Vec<SearchHit>>> {
    let Query(SearchQuery { q }) = query?;
    let text = q.trim();
    let mut hits = Vec::new();
    if text.chars().count() < MIN_LENGTH {
        return Ok(Json(hits));
    }
    let pattern = format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    for layer in record::list(&state.pool, &principal).await? {
        if hits.len() >= MAX_HITS {
            break;
        }
        let Some(field) = layer.search_field.clone() else { continue };
        match search_layer(&state.pool, &layer, &field, &pattern).await {
            Ok(found) => hits.extend(found),
            Err(error) => tracing::warn!("«{}» qatlamida qidirib bo'lmadi: {error}", layer.name),
        }
    }
    hits.truncate(MAX_HITS);
    Ok(Json(hits))
}

async fn search_layer(
    pool: &PgPool,
    layer: &LayerRecord,
    field: &str,
    pattern: &str,
) -> Result<Vec<SearchHit>> {
    let source = layer.source(pool).await?;
    // Sozlamadan keyin jadvaldan ustun olib tashlangan bo'lishi mumkin.
    let Some(field) = source.field(field) else { return Ok(Vec::new()) };
    let column = ident(&field.name);
    let mut transaction = pool.begin().await?;
    sqlx::query(LAYER_TIME_LIMIT).execute(&mut *transaction).await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!(
        "SELECT {}::bigint, t.{column}::text FROM {} t WHERE t.{column}::text ILIKE $1 LIMIT $2",
        source.id_sql(),
        source.table_sql(),
    ))
    .bind(pattern)
    .bind(HITS_PER_LAYER)
    .fetch_all(&mut *transaction)
    .await?;
    let hit = |(feature_id, text)| SearchHit {
        layer_id: layer.id,
        layer_title: layer.title.clone(),
        feature_id,
        text,
    };
    Ok(rows.into_iter().map(hit).collect())
}
