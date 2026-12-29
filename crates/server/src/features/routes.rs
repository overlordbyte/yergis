use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::StatusCode,
    routing::get,
};
use serde::Deserialize;
use yergis_core::{Feature, FeatureCollection, FeatureInput};

use super::{
    filter::Filter,
    store::{self, BoundingBox, Selection},
};
use crate::{
    admin::audit,
    auth::Principal,
    error::Result,
    layers::{publish::WGS84, record},
    state::AppState,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/layers/{id}/features", get(list).post(create))
        .route("/layers/{id}/features/{feature_id}", get(read).put(update).delete(delete))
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
    let feature_id = store::insert(&mut transaction, &source, input.into()).await?;
    let target = format!("{}/{feature_id}", source.layer_name);
    audit::record(&mut *transaction, principal.username(), "feature.create", &target).await?;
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
    let Json(input) = body?;
    let mut transaction = state.pool.begin().await?;
    store::update(&mut transaction, &source, feature_id, input.into()).await?;
    let target = format!("{}/{feature_id}", source.layer_name);
    audit::record(&mut *transaction, principal.username(), "feature.update", &target).await?;
    transaction.commit().await?;
    Ok(Json(store::find(&state.pool, &source, feature_id).await?))
}

async fn delete(
    State(state): State<AppState>,
    principal: Principal,
    Path((id, feature_id)): Path<(i64, i64)>,
) -> Result<StatusCode> {
    let source = record::find_editable(&state.pool, &principal, id).await?;
    let mut transaction = state.pool.begin().await?;
    store::delete(&mut transaction, &source, feature_id).await?;
    let target = format!("{}/{feature_id}", source.layer_name);
    audit::record(&mut *transaction, principal.username(), "feature.delete", &target).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
