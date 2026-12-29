//! Kirish, sessiya va ruxsatlar.

mod basic;
mod ldap;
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

pub use basic::accept_basic;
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

    let account: Option<Account> =
        sqlx::query_as("SELECT id, password_hash, active FROM yergis.users WHERE username = $1")
            .bind(&username)
            .fetch_optional(&state.pool)
            .await?;
    let user_id = match (&state.config.ldap_url, account) {
        (_, Some(account)) if !account.active => None,
        // Mahalliy paroli bor foydalanuvchi LDAP ishlamay qolganda ham kira oladi.
        (_, Some(Account { id, password_hash: Some(hash), .. })) => {
            password::verify(credentials.password, Some(hash)).await?.then_some(id)
        }
        (Some(url), account) => ldap_login(state, url, &username, &credentials.password, account).await?,
        (None, _) => {
            password::verify(credentials.password, None).await?;
            None
        }
    };
    let Some(user_id) = user_id else {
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

#[derive(sqlx::FromRow)]
struct Account {
    id: i64,
    /// LDAP foydalanuvchilarida bo'lmaydi.
    password_hash: Option<String>,
    active: bool,
}

/// LDAP tasdiqlasa, foydalanuvchi birinchi kirishda standart rol bilan yaratiladi.
async fn ldap_login(
    state: &AppState,
    url: &str,
    username: &str,
    password: &str,
    account: Option<Account>,
) -> Result<Option<i64>> {
    let template = state.config.ldap_user.as_deref().unwrap_or("{username}");
    if !ldap::verify(url, template, username, password).await? {
        return Ok(None);
    }
    if let Some(account) = account {
        return Ok(Some(account.id));
    }
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO yergis.users (username, role_id) SELECT $1, id FROM yergis.roles WHERE name = $2 RETURNING id",
    )
    .bind(username)
    .bind(&state.config.ldap_role)
    .fetch_optional(&state.pool)
    .await?;
    if id.is_none() {
        return Err(Error::Internal(format!("YERGIS_LDAP_ROLE: «{}» roli yo'q", state.config.ldap_role)));
    }
    audit::record(&state.pool, Some(username), "user.create", username).await?;
    Ok(id)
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
    let hash: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM yergis.users WHERE username = $1")
            .bind(username)
            .fetch_one(&state.pool)
            .await?;
    if hash.is_none() {
        return Err(Error::bad_request(
            "parolingiz tashkilot tizimida (LDAP) saqlanadi, uni o'sha yerda almashtiring",
        ));
    }
    if !password::verify(change.current, hash).await? {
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
