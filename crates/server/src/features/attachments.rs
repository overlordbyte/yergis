//! Obyektga biriktirilgan fayllar: rasm, hujjat, dalolatnoma.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{BytesRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use yergis_core::Attachment;

use super::store;
use crate::{
    admin::audit,
    auth::Principal,
    error::{Error, Result},
    layers::record,
    state::AppState,
};

const MAX_BYTES: usize = 25 * 1024 * 1024;
const MAX_NAME: usize = 200;
/// Brauzerda ochiladigan turlar. SVG va HTML bu yerda yo'q: ular ichida skript bo'lishi mumkin.
const INLINE: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "application/pdf"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/layers/{id}/features/{feature_id}/attachments",
            get(list).post(upload).layer(DefaultBodyLimit::max(MAX_BYTES)),
        )
        .route("/layers/{id}/attachments/{attachment}", get(download).delete(delete))
}

async fn list(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
) -> Result<Json<Vec<Attachment>>> {
    let layer = record::find(&state.pool, &principal, id).await?;
    let rows: Vec<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT id, name, mime, size FROM yergis.attachments
         WHERE layer_id = $1 AND feature_id = $2 ORDER BY id",
    )
    .bind(layer.id)
    .bind(feature_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows.into_iter().map(|(id, name, mime, size)| Attachment { id, name, mime, size }).collect()))
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
}

async fn upload(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
    query: Result<Query<UploadQuery>, QueryRejection>,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<Attachment>)> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Query(UploadQuery { name }) = query?;
    let data = body?;
    let name = name.trim();
    if name.is_empty()
        || name.len() > MAX_NAME
        || name.chars().any(|symbol| symbol.is_control() || symbol == '/')
    {
        return Err(Error::bad_request("fayl nomi noto'g'ri"));
    }
    if data.is_empty() {
        return Err(Error::bad_request("fayl bo'sh"));
    }
    store::find(&state.pool, &source, feature_id).await?;
    let mime = mime_guess::from_path(name).first_or_octet_stream().to_string();
    let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
    let mut transaction = state.pool.begin().await?;
    let attachment_id = sqlx::query_scalar(
        "INSERT INTO yergis.attachments (layer_id, feature_id, name, mime, size, data, username)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(source.layer_id)
    .bind(feature_id)
    .bind(name)
    .bind(&mime)
    .bind(size)
    .bind(data.as_ref())
    .bind(principal.username())
    .fetch_one(&mut *transaction)
    .await?;
    let target = format!("{}/{feature_id}: {name}", source.layer_name);
    audit::record(&mut *transaction, principal.username(), "attachment.create", &target).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(Attachment { id: attachment_id, name: name.to_owned(), mime, size })))
}

async fn download(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, attachment)): Path<(i64, i64)>,
) -> Result<Response> {
    let layer = record::find(&state.pool, &principal, id).await?;
    let (name, mime, data): (String, String, Vec<u8>) =
        sqlx::query_as("SELECT name, mime, data FROM yergis.attachments WHERE id = $1 AND layer_id = $2")
            .bind(attachment)
            .bind(layer.id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or(Error::NotFound)?;
    let disposition = if INLINE.contains(&mime.as_str()) { "inline" } else { "attachment" };
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CONTENT_DISPOSITION, format!("{disposition}; filename*=UTF-8''{}", percent_encode(&name))),
        (header::CACHE_CONTROL, "private, max-age=3600".into()),
    ];
    Ok((headers, data).into_response())
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn delete(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, attachment)): Path<(i64, i64)>,
) -> Result<StatusCode> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let mut transaction = state.pool.begin().await?;
    let (feature_id, name): (i64, String) = sqlx::query_as(
        "DELETE FROM yergis.attachments WHERE id = $1 AND layer_id = $2 RETURNING feature_id, name",
    )
    .bind(attachment)
    .bind(source.layer_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(Error::NotFound)?;
    let target = format!("{}/{feature_id}: {name}", source.layer_name);
    audit::record(&mut *transaction, principal.username(), "attachment.delete", &target).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
