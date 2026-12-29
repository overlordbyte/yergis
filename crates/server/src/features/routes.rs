use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use yergis_core::{Feature, FeatureCollection, FeatureInput, MergeRequest, SplitRequest};

use super::{
    filter::Filter,
    store::{self, BoundingBox, Selection, Shape},
    writer::Writer,
};
use crate::{
    auth::Principal,
    error::Result,
    layers::{publish::WGS84, record},
    state::AppState,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/layers/{id}/features", get(list).post(create))
        .route("/layers/{id}/features/{feature_id}", get(read).put(update).delete(delete))
        .route("/layers/{id}/features/{feature_id}/split", post(split))
        .route("/layers/{id}/features/{feature_id}/merge", post(merge))
}

#[derive(Deserialize)]
struct ListQuery {
    bbox: Option<String>,
    filter: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<FeatureCollection>> {
    let Query(query) = query?;
    let source = record::find(&state.pool, &principal, id).await?.source(&state.pool).await?;
    let filter = query.filter.filter(|text| !text.trim().is_empty());
    let selection = Selection {
        bbox: query.bbox.map(|text| BoundingBox::parse(&text, WGS84)).transpose()?,
        filter: filter.map(|text| Filter::parse(&text, &source.fields)).transpose()?,
        limit: query.limit.unwrap_or(100),
        offset: query.offset.unwrap_or(0),
        ..Selection::default()
    };
    let features = store::select(&state.pool, &source, &selection).await?;
    let matched = store::count(&state.pool, &source, &selection).await?;
    Ok(Json(FeatureCollection {
        kind: "FeatureCollection".into(),
        matched,
        returned: features.len(),
        features,
    }))
}

async fn read(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
) -> Result<Json<Feature>> {
    let source = record::find(&state.pool, &principal, id).await?.source(&state.pool).await?;
    Ok(Json(store::find(&state.pool, &source, feature_id).await?))
}

async fn create(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    body: Result<Json<FeatureInput>, JsonRejection>,
) -> Result<(StatusCode, Json<Feature>)> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Json(input) = body?;
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    let feature_id = writer.insert(input.into()).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(store::find(&state.pool, &source, feature_id).await?)))
}

async fn update(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
    body: Result<Json<FeatureInput>, JsonRejection>,
) -> Result<Json<Feature>> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Json(mut input) = body?;
    let revision = input.revision.take();
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    writer.update(feature_id, input.into(), revision.as_deref()).await?;
    transaction.commit().await?;
    Ok(Json(store::find(&state.pool, &source, feature_id).await?))
}

#[derive(Deserialize)]
struct DeleteQuery {
    revision: Option<String>,
}

async fn delete(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
    query: Result<Query<DeleteQuery>, QueryRejection>,
) -> Result<StatusCode> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Query(DeleteQuery { revision }) = query?;
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    writer.delete(feature_id, revision.as_deref()).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn split(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
    body: Result<Json<SplitRequest>, JsonRejection>,
) -> Result<Json<Vec<i64>>> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Json(SplitRequest { line, revision }) = body?;
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    let ids = writer.split(feature_id, Shape { geojson: line, srid: WGS84 }, revision.as_deref()).await?;
    transaction.commit().await?;
    Ok(Json(ids))
}

async fn merge(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
    body: Result<Json<MergeRequest>, JsonRejection>,
) -> Result<Json<Feature>> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let Json(MergeRequest { with, revision }) = body?;
    let mut transaction = state.pool.begin().await?;
    let mut writer = Writer { connection: &mut transaction, source: &source, username: principal.username() };
    writer.merge(feature_id, &with, revision.as_deref()).await?;
    transaction.commit().await?;
    Ok(Json(store::find(&state.pool, &source, feature_id).await?))
}
