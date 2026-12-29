use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
};
use sqlx::{FromRow, PgExecutor};
use yergis_core::{Capability, NewUser, User, UserPatch};

use super::{audit, ensure_manager_remains};
use crate::{
    auth::{Principal, password},
    error::{Error, Result},
    state::AppState,
};

const SELECT: &str = "SELECT u.id, u.username, u.full_name, u.role_id, r.name AS role_name, u.active
    FROM yergis.users u JOIN yergis.roles r ON r.id = u.role_id";

#[derive(FromRow)]
struct UserRow {
    id: i64,
    username: String,
    full_name: String,
    role_id: i64,
    role_name: String,
    active: bool,
}

impl From<UserRow> for User {
    fn from(row: UserRow) -> Self {
        let UserRow { id, username, full_name, role_id, role_name, active } = row;
        Self { id, username, full_name, role_id, role_name, active }
    }
}

async fn find(executor: impl PgExecutor<'_>, id: i64) -> Result<User> {
    let row: Option<UserRow> =
        sqlx::query_as(&format!("{SELECT} WHERE u.id = $1")).bind(id).fetch_optional(executor).await?;
    row.map(User::from).ok_or(Error::NotFound)
}

pub async fn list(State(state): State<AppState>, principal: Principal) -> Result<Json<Vec<User>>> {
    principal.require(Capability::ManageUsers)?;
    let rows: Vec<UserRow> =
        sqlx::query_as(&format!("{SELECT} ORDER BY u.username")).fetch_all(&state.pool).await?;
    Ok(Json(rows.into_iter().map(User::from).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<NewUser>, JsonRejection>,
) -> Result<(StatusCode, Json<User>)> {
    principal.require(Capability::ManageUsers)?;
    let Json(input) = body?;
    let username = input.username.trim().to_lowercase();
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte);
    if username.len() < 3 || username.len() > 64 || !username.bytes().all(allowed) {
        return Err(Error::bad_request("login 3–64 belgi: lotin harflari, raqam va . _ - @"));
    }
    password::check_strength(&input.password)?;
    let hash = password::hash(input.password).await?;

    let mut transaction = state.pool.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO yergis.users (username, full_name, password_hash, role_id)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(&username)
    .bind(input.full_name.trim())
    .bind(hash)
    .bind(input.role_id)
    .fetch_one(&mut *transaction)
    .await?;
    audit::record(&mut *transaction, principal.username(), "user.create", &username).await?;
    let user = find(&mut *transaction, id).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn update(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    body: Result<Json<UserPatch>, JsonRejection>,
) -> Result<Json<User>> {
    principal.require(Capability::ManageUsers)?;
    let Json(patch) = body?;
    let hash = match patch.password {
        Some(password) => {
            password::check_strength(&password)?;
            Some(password::hash(password).await?)
        }
        None => None,
    };
    let close_sessions = hash.is_some() || patch.active == Some(false);

    let mut transaction = state.pool.begin().await?;
    sqlx::query(
        "UPDATE yergis.users SET
            full_name = coalesce($2, full_name),
            password_hash = coalesce($3, password_hash),
            role_id = coalesce($4, role_id),
            active = coalesce($5, active)
         WHERE id = $1",
    )
    .bind(id)
    .bind(patch.full_name)
    .bind(hash)
    .bind(patch.role_id)
    .bind(patch.active)
    .execute(&mut *transaction)
    .await?;
    let user = find(&mut *transaction, id).await?;
    ensure_manager_remains(&mut transaction).await?;
    if close_sessions {
        sqlx::query("DELETE FROM yergis.sessions WHERE user_id = $1")
            .bind(id)
            .execute(&mut *transaction)
            .await?;
    }
    audit::record(&mut *transaction, principal.username(), "user.update", &user.username).await?;
    transaction.commit().await?;
    Ok(Json(user))
}
