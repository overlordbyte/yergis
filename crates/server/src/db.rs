//! Ulanish, migratsiya va birinchi administrator.

use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use crate::{
    auth::password,
    error::{Error, Result},
};

/// Rol nomi `yergis` yoki `gis` bo'lsa, `"$user"` tufayli xizmat jadvallari shu sxemaga tushib qolardi.
const SESSION_SETUP: &str = "SELECT
    set_config('statement_timeout', '30s', false),
    set_config('search_path', coalesce(
        (SELECT string_agg(quote_ident(name), ', ') FROM unnest(current_schemas(false)) name
         WHERE name NOT IN ('yergis', 'gis')), 'public'), false)";

/// # Errors
/// Manzil noto'g'ri bo'lsa.
pub fn parse_url(url: &str) -> Result<PgConnectOptions> {
    Ok(url.parse()?)
}

/// # Errors
/// Bazaga ulanib bo'lmasa.
pub async fn connect(options: PgConnectOptions, max_connections: u32) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query(SESSION_SETUP).execute(connection).await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?;
    Ok(pool)
}

/// Migratsiyalarni bajaradi va foydalanuvchi bo'lmasa, `admin` yaratadi.
///
/// # Errors
/// Migratsiya yoki yozish muvaffaqiyatsiz bo'lsa.
pub async fn prepare(pool: &PgPool, admin_password: Option<&str>) -> Result<()> {
    let encoding: String =
        sqlx::query_scalar("SELECT current_setting('server_encoding')").fetch_one(pool).await?;
    if encoding != "UTF8" {
        return Err(Error::Setup(format!(
            "baza kodirovkasi {encoding}, UTF8 kerak: CREATE DATABASE … ENCODING 'UTF8' TEMPLATE template0"
        )));
    }
    sqlx::migrate!().run(pool).await?;

    let has_users: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM yergis.users)").fetch_one(pool).await?;
    if has_users {
        return Ok(());
    }
    let password = match admin_password {
        Some(password) => {
            password::check_strength(password)?;
            password.to_owned()
        }
        None => {
            let generated = password::generate();
            tracing::warn!("`admin` foydalanuvchisi yaratildi, parol: {generated}");
            generated
        }
    };
    let hash = password::hash(password).await?;
    sqlx::query(
        "INSERT INTO yergis.users (username, full_name, password_hash, role_id)
         SELECT 'admin', 'Administrator', $1, id FROM yergis.roles WHERE name = 'Administrator'
         ON CONFLICT (username) DO NOTHING",
    )
    .bind(hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// Yangi tasodifiy parol o'rnatib, uni qaytaradi.
///
/// # Errors
/// Foydalanuvchi topilmasa yoki baza xato bersa.
pub async fn reset_password(database_url: &str, username: &str) -> Result<String> {
    let pool = connect(parse_url(database_url)?, 1).await?;
    let password = password::generate();
    let hash = password::hash(password.clone()).await?;
    let user_id: i64 = sqlx::query_scalar(
        "UPDATE yergis.users SET password_hash = $1 WHERE username = lower($2) RETURNING id",
    )
    .bind(hash)
    .bind(username)
    .fetch_optional(&pool)
    .await?
    .ok_or(Error::NotFound)?;
    sqlx::query("DELETE FROM yergis.sessions WHERE user_id = $1").bind(user_id).execute(&pool).await?;
    Ok(password)
}
