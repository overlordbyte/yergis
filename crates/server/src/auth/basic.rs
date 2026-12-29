//! `Authorization: Basic`: QGIS, GDAL va boshqa dasturlar login-parolni har so'rovda yuboradi.

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{HeaderValue, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use sha2::{Digest, Sha256};
use yergis_core::Credentials;

use super::{Principal, authenticate};
use crate::{
    error::{Error, Result},
    extent::shared_error,
    state::AppState,
};

/// Login-parolni sessiya tokeniga almashtiradi. Parol xeshi faqat birinchi so'rovda tekshiriladi:
/// u ataylab sekin, dastur esa bir ekranga o'nlab tile so'raydi.
pub async fn accept_basic(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    if let Some(encoded) = encoded(&parts)
        && let Err(error) = sign_in(&state, &mut parts, &encoded).await
    {
        return error.into_response();
    }
    next.run(Request::from_parts(parts, body)).await
}

fn encoded(parts: &Parts) -> Option<String> {
    let value = parts.headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, encoded) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("basic").then(|| encoded.trim().to_owned())
}

async fn sign_in(state: &AppState, parts: &mut Parts, encoded: &str) -> Result<()> {
    let key = Sha256::digest(encoded.as_bytes()).to_vec();
    // Saqlangan sessiya yopilgan bo'lishi mumkin (parol almashgan, foydalanuvchi bloklangan):
    // unda parol yana bir marta to'liq tekshiriladi.
    for _ in 0..2 {
        let open = async { authenticate(state, decode(encoded)?).await };
        let token = state.basic_sessions.try_get_with_by_ref(&key, open).await.map_err(shared_error)?;
        let value = HeaderValue::try_from(format!("Bearer {token}"));
        parts.headers.insert(header::AUTHORIZATION, value.map_err(|_| Error::InvalidCredentials)?);
        if Principal::from_request_parts(parts, state).await?.user().is_some() {
            return Ok(());
        }
        state.basic_sessions.invalidate(&key).await;
    }
    Err(Error::InvalidCredentials)
}

fn decode(encoded: &str) -> Result<Credentials> {
    let text = BASE64_STANDARD.decode(encoded).ok().and_then(|bytes| String::from_utf8(bytes).ok());
    let (username, password) =
        text.as_deref().and_then(|text| text.split_once(':')).ok_or(Error::InvalidCredentials)?;
    Ok(Credentials { username: username.into(), password: password.into() })
}
