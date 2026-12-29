//! Kirish, sessiya va ruxsatlar.

pub mod password;
pub mod policy;
mod session;

use axum::extract::rejection::JsonRejection;
use axum::{
    Json, Router,
    extract::State,
    http::header,
    response::{AppendHeaders, IntoResponse},
    routing::{get, post},
};
use yergis_core::{Credentials, PasswordChange, Profile};

pub use session::{LIFETIME_SECONDS, Principal};

use crate::{
    admin::audit,
    error::{Error, Result},
    state::AppState,
};

const MAX_FAILED_LOGINS: u32 = 10;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/password", post(change_password))
}

async fn login(
    State(state): State<AppState>,
    body: Result<Json<Credentials>, JsonRejection>,
) -> Result<impl IntoResponse> {
    let Json(credentials) = body?;
    let token = authenticate(&state, credentials).await?;
    let cookie = session::cookie(&token, state.config.secure_cookie);
    Ok((AppendHeaders([(header::SET_COOKIE, cookie)]), Json(serde_json::json!({ "token": token }))))
}

/// Login va parolni tekshirib, yangi sessiya tokenini qaytaradi.
pub async fn authenticate(state: &AppState, credentials: Credentials) -> Result<String> {
    let username = credentials.username.trim().to_lowercase();
    let failures = state.failed_logins.get(&username).await.unwrap_or(0);
    if failures >= MAX_FAILED_LOGINS {
        return Err(Error::TooManyAttempts);
    }

    let account: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM yergis.users WHERE username = $1 AND active")
            .bind(&username)
            .fetch_optional(&state.pool)
            .await?;
    let (user_id, hash) = account.unzip();
    let matches = password::verify(credentials.password, hash).await?;
    let Some(user_id) = user_id.filter(|_| matches) else {
        state.failed_logins.insert(username, failures + 1).await;
        return Err(Error::InvalidCredentials);
    };

    state.failed_logins.invalidate(&username).await;
    let token = session::create(&state.pool, user_id).await?;
    audit::record(&state.pool, Some(&username), "login", &username).await?;
    Ok(token)
}

async fn logout(State(state): State<AppState>, principal: Principal) -> Result<impl IntoResponse> {
    if let Some(user) = principal.user() {
        session::delete(&state.pool, &user.token_hash).await?;
    }
    Ok(AppendHeaders([(header::SET_COOKIE, session::expired_cookie(state.config.secure_cookie))]))
}

/// Kirmagan foydalanuvchi uchun `null`.
async fn me(principal: Principal) -> Json<Option<Profile>> {
    Json(principal.user().map(|user| user.profile.clone()))
}

/// O'z parolini almashtirish. Joriy sessiyadan tashqari hammasi yopiladi.
async fn change_password(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<PasswordChange>, JsonRejection>,
) -> Result<Json<()>> {
    let user = principal.user().ok_or(Error::Unauthorized)?;
    let Json(change) = body?;
    password::check_strength(&change.new)?;
    let username = &user.profile.username;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM yergis.users WHERE username = $1")
        .bind(username)
        .fetch_one(&state.pool)
        .await?;
    if !password::verify(change.current, Some(hash)).await? {
        return Err(Error::bad_request("hozirgi parol noto'g'ri"));
    }
    let hash = password::hash(change.new).await?;
    let mut transaction = state.pool.begin().await?;
    let user_id: i64 =
        sqlx::query_scalar("UPDATE yergis.users SET password_hash = $1 WHERE username = $2 RETURNING id")
            .bind(hash)
            .bind(username)
            .fetch_one(&mut *transaction)
            .await?;
    sqlx::query("DELETE FROM yergis.sessions WHERE user_id = $1 AND token_hash <> $2")
        .bind(user_id)
        .bind(&user.token_hash)
        .execute(&mut *transaction)
        .await?;
    audit::record(&mut *transaction, Some(username), "user.password", username).await?;
    transaction.commit().await?;
    Ok(Json(()))
}
