use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{BytesRejection, JsonRejection, QueryRejection},
    },
    http::StatusCode,
    routing::{get, patch, post, put},
};
use serde::Deserialize;
use sqlx::PgConnection;
use yergis_core::{
    Capability, Grant, Layer, LayerPosition, LayerSchema, LayerSettings, NewLayer, RasterFile, SpatialTable,
};

use super::{
    import,
    publish::{self, Data, Registration, TableRef},
    record,
};
use crate::{
    admin::audit,
    auth::Principal,
    error::{Error, Result},
    features::search,
    raster,
    state::AppState,
    viewport::to_degrees,
};

pub fn routes(max_upload: usize) -> Router<AppState> {
    Router::new()
        .route("/layers", get(list).post(create))
        .route("/layers/import", post(import_file).layer(DefaultBodyLimit::max(max_upload)))
        .route("/layers/order", put(reorder))
        .route("/layers/{id}", patch(update).delete(unpublish))
        .route("/layers/{id}/schema", get(schema))
        .route("/layers/{id}/values", get(values))
        .route("/layers/{id}/grants", get(grants).put(set_grants))
        .route("/tables", get(tables))
        .route("/rasters", get(rasters))
}

async fn list(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<Layer>>> {
    let records = record::list(&state.pool, &principal).await?;
    Ok(Json(records.into_iter().map(|record| record.into_layer(&principal)).collect()))
}

async fn tables(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<SpatialTable>>> {
    principal.require(Capability::ManageLayers)?;
    Ok(Json(publish::unpublished_tables(&state.pool).await?))
}

async fn rasters(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<RasterFile>>> {
    principal.require(Capability::ManageLayers)?;
    Ok(Json(raster::list(state.config.raster_dir.clone()).await?))
}

async fn create(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<NewLayer>, JsonRejection>,
) -> Result<(StatusCode, Json<Layer>)> {
    principal.require(Capability::ManageLayers)?;
    let Json(input) = body?;
    match input {
        NewLayer::Group { title, parent_id } => {
            let mut transaction = state.pool.begin().await?;
            let registration = Registration { title: &title, parent_id, editable: false, data: Data::Group };
            let id = publish::register(&mut transaction, registration).await?;
            audit::record(&mut *transaction, principal.username(), "group.create", &title).await?;
            transaction.commit().await?;
            created(&state, &principal, id).await
        }
        NewLayer::Raster { title, parent_id, file } => {
            let extent = raster::inspect(&state.pool, state.config.raster_dir.as_deref(), &file).await?;
            let mut transaction = state.pool.begin().await?;
            let data = Data::Raster { file: &file, extent };
            let registration = Registration { title: &title, parent_id, editable: false, data };
            let id = publish::register(&mut transaction, registration).await?;
            audit::record(&mut *transaction, principal.username(), "layer.publish", &title).await?;
            transaction.commit().await?;
            created(&state, &principal, id).await
        }
        NewLayer::Empty { title, parent_id, geometry, fields } => {
            let mut transaction = state.pool.begin().await?;
            let table = publish::create_table(&mut transaction, &title, geometry, &fields).await?;
            let registration = Registration {
                title: &title,
                parent_id,
                editable: true,
                data: Data::Table(table.reference()),
            };
            let id = publish::register(&mut transaction, registration).await?;
            audit::record(&mut *transaction, principal.username(), "layer.create", &title).await?;
            transaction.commit().await?;
            created(&state, &principal, id).await
        }
        NewLayer::Table { title, parent_id, schema, table, geom_column } => {
            let found = publish::unpublished_tables(&state.pool)
                .await?
                .into_iter()
                .find(|item| item.schema == schema && item.table == table && item.geom_column == geom_column)
                .ok_or(Error::NotFound)?;
            if let Some(problem) = found.problem {
                return Err(Error::BadRequest(format!("jadvalni nashr qilib bo'lmaydi: {problem}")));
            }
            let id_column = publish::primary_key(&state.pool, &found).await?;
            let reference = TableRef {
                schema: &found.schema,
                table: &found.table,
                id_column: &id_column,
                geom_column: &found.geom_column,
                geometry_type: &found.geometry_type,
                srid: found.srid,
            };
            let mut transaction = state.pool.begin().await?;
            // YerGIS'ning o'z jadvali avval ham tahrirlanardi; begona jadvalni ochish – egasining qarori.
            let editable = found.schema == publish::DATA_SCHEMA;
            let registration =
                Registration { title: &title, parent_id, editable, data: Data::Table(reference) };
            let id = publish::register(&mut transaction, registration).await?;
            search::enable_default(&mut transaction, id).await?;
            audit::record(&mut *transaction, principal.username(), "layer.publish", &title).await?;
            transaction.commit().await?;
            created(&state, &principal, id).await
        }
    }
}

#[derive(Deserialize)]
struct ImportQuery {
    title: String,
    parent_id: Option<i64>,
    /// Fayldagi koordinata tizimi noma'lum yoki xato bo'lsa.
    srid: Option<i32>,
}

/// Fayl so'rov tanasida keladi. Bir nechta qatlamli fayl uchun guruh ochiladi.
async fn import_file(
    State(state): State<AppState>,
    principal: Principal,
    query: Result<Query<ImportQuery>, QueryRejection>,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<Vec<Layer>>)> {
    principal.require(Capability::ManageLayers)?;
    let Query(ImportQuery { title, parent_id, srid }) = query?;
    let bytes = body?;
    // Import ko'p xotira oladi, shuning uchun bir vaqtdagilari cheklangan.
    let _permit = state.imports.acquire().await.map_err(|error| Error::Internal(error.to_string()))?;
    let datasets = tokio::task::spawn_blocking(move || import::read(&bytes))
        .await
        .map_err(|error| Error::Internal(error.to_string()))??;

    let mut transaction = state.pool.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '5min'").execute(&mut *transaction).await?;
    let several = datasets.len() > 1;
    let parent_id = if several {
        let group = Registration { title: &title, parent_id, editable: false, data: Data::Group };
        Some(publish::register(&mut transaction, group).await?)
    } else {
        parent_id
    };
    let mut ids = Vec::with_capacity(datasets.len());
    for dataset in datasets {
        let title = if several { dataset.name.clone() } else { title.clone() };
        let table = import::store(&mut transaction, &title, dataset, srid).await?;
        let registration =
            Registration { title: &title, parent_id, editable: true, data: Data::Table(table.reference()) };
        let id = publish::register(&mut transaction, registration).await?;
        search::enable_default(&mut transaction, id).await?;
        ids.push(id);
        audit::record(&mut *transaction, principal.username(), "layer.import", &title).await?;
    }
    transaction.commit().await?;

    let mut layers = Vec::with_capacity(ids.len());
    for id in ids {
        layers.push(record::find(&state.pool, &principal, id).await?.into_layer(&principal));
    }
    Ok((StatusCode::CREATED, Json(layers)))
}

async fn created(state: &AppState, principal: &Principal, id: i64) -> Result<(StatusCode, Json<Layer>)> {
    let record = record::find(&state.pool, principal, id).await?;
    Ok((StatusCode::CREATED, Json(record.into_layer(principal))))
}

async fn update(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    body: Result<Json<LayerSettings>, JsonRejection>,
) -> Result<Json<Layer>> {
    principal.require(Capability::ManageLayers)?;
    let Json(settings) = body?;
    let title = settings.title.trim();
    if title.is_empty() {
        return Err(Error::bad_request("qatlam nomini kiriting"));
    }
    if !settings.style.is_valid() {
        return Err(Error::bad_request("qatlam ko'rinishi noto'g'ri"));
    }
    if !(0..=24).contains(&settings.min_zoom) || !(settings.min_zoom..=24).contains(&settings.max_zoom) {
        return Err(Error::bad_request("masshtab oralig'i 0–24 ichida bo'lsin"));
    }

    let current = record::find(&state.pool, &principal, id).await?;
    let search_field = settings.search_field.filter(|field| !field.is_empty());
    let mut transaction = state.pool.begin().await?;
    if current.is_vector() && current.search_field != search_field {
        let source = current.source(&mut *transaction).await?;
        search::rebuild_index(&mut transaction, &source, search_field.as_deref()).await?;
    }
    if let Some(parent_id) = settings.parent_id {
        publish::ensure_group(&mut transaction, parent_id).await?;
        ensure_acyclic(&mut transaction, id, parent_id).await?;
    }
    sqlx::query(
        "UPDATE yergis.layers SET title = $2, description = $3, parent_id = $4, sort_order = $5,
            visibility = $6, editable = $7 AND table_name IS NOT NULL, style = $8,
            min_zoom = $9, max_zoom = $10, search_field = $11,
            version = version + 1
         WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(&settings.description)
    .bind(settings.parent_id)
    .bind(settings.sort_order)
    .bind(settings.visibility.as_str())
    .bind(settings.editable)
    .bind(sqlx::types::Json(&settings.style))
    .bind(settings.min_zoom)
    .bind(settings.max_zoom)
    .bind(search_field)
    .execute(&mut *transaction)
    .await?;
    audit::record(&mut *transaction, principal.username(), "layer.update", title).await?;
    transaction.commit().await?;
    Ok(Json(record::find(&state.pool, &principal, id).await?.into_layer(&principal)))
}

/// Daraxtda surish: bitta guruhdagi qatlamlarning yangi tartibi.
async fn reorder(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<Vec<LayerPosition>>, JsonRejection>,
) -> Result<StatusCode> {
    principal.require(Capability::ManageLayers)?;
    let Json(positions) = body?;
    let mut transaction = state.pool.begin().await?;
    for LayerPosition { id, parent_id, sort_order } in positions {
        if let Some(parent_id) = parent_id {
            publish::ensure_group(&mut transaction, parent_id).await?;
            ensure_acyclic(&mut transaction, id, parent_id).await?;
        }
        sqlx::query("UPDATE yergis.layers SET parent_id = $2, sort_order = $3 WHERE id = $1")
            .bind(id)
            .bind(parent_id)
            .bind(sort_order)
            .execute(&mut *transaction)
            .await?;
    }
    audit::record(&mut *transaction, principal.username(), "layer.order", "").await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Guruhni o'z avlodining ichiga ko'chirishga yo'l qo'ymaydi.
async fn ensure_acyclic(connection: &mut PgConnection, id: i64, parent_id: i64) -> Result<()> {
    let cyclic: bool = sqlx::query_scalar(
        "WITH RECURSIVE ancestors AS (
            SELECT id, parent_id FROM yergis.layers WHERE id = $1
            UNION SELECT l.id, l.parent_id FROM yergis.layers l JOIN ancestors a ON l.id = a.parent_id)
         SELECT EXISTS (SELECT 1 FROM ancestors WHERE id = $2)",
    )
    .bind(parent_id)
    .bind(id)
    .fetch_one(connection)
    .await?;
    if cyclic { Err(Error::bad_request("guruhni o'z ichiga joylab bo'lmaydi")) } else { Ok(()) }
}

/// Faqat nashrdan oladi: ma'lumot jadvali bazada qoladi.
async fn unpublish(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode> {
    principal.require(Capability::ManageLayers)?;
    let mut transaction = state.pool.begin().await?;
    let (title, schema, table): (String, Option<String>, Option<String>) =
        sqlx::query_as("DELETE FROM yergis.layers WHERE id = $1 RETURNING title, schema_name, table_name")
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(Error::NotFound)?;
    if let Some(table) = table.filter(|_| schema.as_deref() == Some(publish::DATA_SCHEMA)) {
        publish::remember_title(&mut transaction, &table, &title).await?;
    }
    audit::record(&mut *transaction, principal.username(), "layer.unpublish", &title).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn schema(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<LayerSchema>> {
    let layer = record::find(&state.pool, &principal, id).await?;
    if let Some((_, extent)) = layer.raster() {
        return Ok(Json(LayerSchema {
            fields: Vec::new(),
            feature_count: 0,
            extent: Some(to_degrees(extent)),
        }));
    }
    let source = layer.source(&state.pool).await?;
    Ok(Json(crate::features::store::describe(&state.pool, source).await?))
}

#[derive(Deserialize)]
struct ValuesQuery {
    field: String,
}

/// Ranglash uchun ustundagi eng ko'p uchraydigan qiymatlar.
async fn values(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    query: Result<Query<ValuesQuery>, QueryRejection>,
) -> Result<Json<Vec<String>>> {
    let Query(ValuesQuery { field }) = query?;
    let source = record::find(&state.pool, &principal, id).await?.source(&state.pool).await?;
    let limit = i64::try_from(yergis_core::MAX_CATEGORIES).unwrap_or(i64::MAX);
    Ok(Json(crate::features::store::values(&state.pool, &source, &field, limit).await?))
}

async fn grants(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Grant>>> {
    principal.require(Capability::ManageLayers)?;
    let rows: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT role_id, can_edit FROM yergis.layer_grants WHERE layer_id = $1 ORDER BY role_id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows.into_iter().map(|(role_id, can_edit)| Grant { role_id, can_edit }).collect()))
}

async fn set_grants(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    body: Result<Json<Vec<Grant>>, JsonRejection>,
) -> Result<StatusCode> {
    principal.require(Capability::ManageLayers)?;
    let Json(grants) = body?;
    let title = record::find(&state.pool, &principal, id).await?.title;
    let (roles, edits): (Vec<i64>, Vec<bool>) =
        grants.into_iter().map(|grant| (grant.role_id, grant.can_edit)).unzip();
    let mut transaction = state.pool.begin().await?;
    sqlx::query("DELETE FROM yergis.layer_grants WHERE layer_id = $1")
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO yergis.layer_grants (layer_id, role_id, can_edit)
         SELECT $1, role_id, can_edit FROM unnest($2::bigint[], $3::boolean[]) AS g (role_id, can_edit)",
    )
    .bind(id)
    .bind(roles)
    .bind(edits)
    .execute(&mut *transaction)
    .await?;
    audit::record(&mut *transaction, principal.username(), "layer.grants", &title).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
