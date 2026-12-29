use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, header, request::Parts},
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use yergis_core::{Capability, Profile};

use crate::{
    error::{Error, Result},
    state::AppState,
};

const COOKIE_NAME: &str = "yergis_session";
pub const LIFETIME_SECONDS: i64 = 12 * 60 * 60;

/// So'rov egasi: tizimga kirgan foydalanuvchi yoki mehmon.
pub struct Principal(Option<SignedIn>);

pub struct SignedIn {
    pub role_id: i64,
    pub profile: Profile,
    pub token_hash: Vec<u8>,
}

impl Principal {
    pub fn user(&self) -> Option<&SignedIn> {
        self.0.as_ref()
    }

    pub fn username(&self) -> Option<&str> {
        self.user().map(|user| user.profile.username.as_str())
    }

    pub fn role_id(&self) -> Option<i64> {
        self.user().map(|user| user.role_id)
    }

    pub fn can(&self, capability: Capability) -> bool {
        self.user().is_some_and(|user| user.profile.can(capability))
    }

    /// Mehmonga 401, huquqi yetmaganga 403 qaytaradi.
    pub fn require(&self, capability: Capability) -> Result<()> {
        match self.user() {
            None => Err(Error::Unauthorized),
            Some(user) if user.profile.can(capability) => Ok(()),
            Some(_) => Err(Error::Forbidden),
        }
    }

    #[cfg(test)]
    pub fn for_test(capabilities: Option<&[Capability]>) -> Self {
        Self(capabilities.map(|capabilities| SignedIn {
            role_id: 1,
            token_hash: Vec::new(),
            profile: Profile {
                username: "test".into(),
                full_name: String::new(),
                role_name: String::new(),
                capabilities: capabilities.to_vec(),
            },
        }))
    }
}

impl FromRequestParts<AppState> for Principal {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        let Some(token) = token(&parts.headers) else {
            return Ok(Self(None));
        };
        let token_hash = hash(token);
        let row: Option<(String, String, i64, String, Vec<String>)> = sqlx::query_as(
            "SELECT u.username, u.full_name, r.id, r.name, r.capabilities
             FROM yergis.sessions s
             JOIN yergis.users u ON u.id = s.user_id
             JOIN yergis.roles r ON r.id = u.role_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.active",
        )
        .bind(&token_hash)
        .fetch_optional(&state.pool)
        .await?;

        Ok(Self(row.map(|(username, full_name, role_id, role_name, capabilities)| SignedIn {
            role_id,
            token_hash,
            profile: Profile {
                username,
                full_name,
                role_name,
                capabilities: capabilities.iter().filter_map(|name| name.parse().ok()).collect(),
            },
        })))
    }
}

/// Sessiya ochib, tokenni qaytaradi. Bazada faqat uning xeshi saqlanadi.
pub async fn create(pool: &PgPool, user_id: i64) -> Result<String> {
    let mut bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    sqlx::query("DELETE FROM yergis.sessions WHERE expires_at < now()").execute(pool).await?;
    sqlx::query(
        "INSERT INTO yergis.sessions (token_hash, user_id, expires_at)
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(hash(&token))
    .bind(user_id)
    .bind(LIFETIME_SECONDS as f64)
    .execute(pool)
    .await?;
    Ok(token)
}

pub async fn delete(pool: &PgPool, token_hash: &[u8]) -> Result<()> {
    sqlx::query("DELETE FROM yergis.sessions WHERE token_hash = $1").bind(token_hash).execute(pool).await?;
    Ok(())
}

/// `SameSite=Strict` begona saytdan yuborilgan so'rovlarda cookie'ni bermaydi (CSRF himoyasi).
pub fn cookie(token: &str, secure: bool) -> String {
    build_cookie(token, LIFETIME_SECONDS, secure)
}

pub fn expired_cookie(secure: bool) -> String {
    build_cookie("", 0, secure)
}

fn build_cookie(value: &str, max_age: i64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{COOKIE_NAME}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let bearer =
        headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    bearer.or_else(|| {
        headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok()).find_map(|cookies| {
            cookies.split(';').find_map(|pair| {
                let (name, value) = pair.trim().split_once('=')?;
                (name == COOKIE_NAME && !value.is_empty()).then_some(value)
            })
        })
    })
}

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
