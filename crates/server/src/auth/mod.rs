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
use yergis_core::{Credentials, Profile};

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
