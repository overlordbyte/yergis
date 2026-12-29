use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
};
use yergis_core::{Capability, Role, RoleInput};

use super::{audit, ensure_manager_remains};
use crate::{
    auth::Principal,
    error::{Error, Result},
    state::AppState,
};

type RoleRow = (i64, String, Vec<String>, bool);

fn role_from_row((id, name, capabilities, builtin): RoleRow) -> Role {
    let capabilities = capabilities.iter().filter_map(|text| text.parse().ok()).collect();
    Role { id, name, capabilities, builtin }
}

/// Qatlam boshqaruvchisiga ham kerak: u ruxsatni rollarga beradi.
pub async fn list(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<Role>>> {
    if !principal.can(Capability::ManageLayers) {
        principal.require(Capability::ManageUsers)?;
    }
    let rows: Vec<RoleRow> =
        sqlx::query_as("SELECT id, name, capabilities, builtin FROM yergis.roles ORDER BY id")
            .fetch_all(&state.pool)
            .await?;
    Ok(Json(rows.into_iter().map(role_from_row).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<RoleInput>, JsonRejection>,
) -> Result<(StatusCode, Json<Role>)> {
    principal.require(Capability::ManageUsers)?;
    let (name, capabilities) = validate(body?.0)?;
    let mut transaction = state.pool.begin().await?;
    let row: RoleRow = sqlx::query_as(
        "INSERT INTO yergis.roles (name, capabilities) VALUES ($1, $2)
         RETURNING id, name, capabilities, builtin",
    )
    .bind(&name)
    .bind(capabilities)
    .fetch_one(&mut *transaction)
    .await?;
    audit::record(&mut *transaction, principal.username(), "role.create", &name).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(role_from_row(row))))
}

pub async fn update(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    body: Result<Json<RoleInput>, JsonRejection>,
) -> Result<Json<Role>> {
    principal.require(Capability::ManageUsers)?;
    let (name, capabilities) = validate(body?.0)?;
    let mut transaction = state.pool.begin().await?;
    let row: RoleRow = sqlx::query_as(
        "UPDATE yergis.roles SET name = $2, capabilities = $3 WHERE id = $1 AND NOT builtin
         RETURNING id, name, capabilities, builtin",
    )
    .bind(id)
    .bind(&name)
    .bind(capabilities)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(Error::NotFound)?;
    ensure_manager_remains(&mut transaction).await?;
    audit::record(&mut *transaction, principal.username(), "role.update", &name).await?;
    transaction.commit().await?;
    Ok(Json(role_from_row(row)))
}

pub async fn delete(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode> {
    principal.require(Capability::ManageUsers)?;
    let mut transaction = state.pool.begin().await?;
    let name: String =
        sqlx::query_scalar("DELETE FROM yergis.roles WHERE id = $1 AND NOT builtin RETURNING name")
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(Error::NotFound)?;
    audit::record(&mut *transaction, principal.username(), "role.delete", &name).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn validate(input: RoleInput) -> Result<(String, Vec<&'static str>)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(Error::bad_request("rol nomini kiriting"));
    }
    Ok((name, input.capabilities.into_iter().map(Capability::as_str).collect()))
}
