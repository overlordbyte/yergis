//! ArcGIS uslubidagi kirish: `generateToken` va so'rov ichidagi `token` parametri.

use axum::{
    Form, Json, Router,
    body::{Body, to_bytes},
    extract::{
        DefaultBodyLimit, FromRequest, FromRequestParts, Multipart, Request, State, rejection::FormRejection,
    },
    http::{HeaderMap, HeaderValue, Method, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use yergis_core::Credentials;

use super::EsriResult;
use crate::{
    auth::{self, LIFETIME_SECONDS, Principal},
    error::Error,
    state::AppState,
};

const INVALID_TOKEN: u16 = 498;
const MAX_FORM_BYTES: usize = 64 * 1024 * 1024;
const FORM: &str = "application/x-www-form-urlencoded";

/// Faqat POST: parol URL ichida loglarga tushib qolmasin.
pub fn routes() -> Router<AppState> {
    Router::new().route("/generateToken", post(generate)).layer(DefaultBodyLimit::max(16 * 1024))
}

async fn generate(
    State(state): State<AppState>,
    form: Result<Form<Credentials>, FormRejection>,
) -> EsriResult {
    let Form(credentials) = form?;
    let token = auth::authenticate(&state, credentials).await?;
    Ok(Json(json!({ "token": token, "expires": expiry_millis(), "ssl": state.config.secure_cookie })))
}

fn expiry_millis() -> i64 {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |elapsed| elapsed.as_secs());
    (i64::try_from(now).unwrap_or(0) + LIFETIME_SECONDS) * 1000
}

#[derive(Deserialize)]
struct TokenParameter {
    token: Option<String>,
}

/// ArcGIS tokenni URL, forma yoki o'z sarlavhasida yuboradi; bu yerda u `Authorization` ga ko'chiriladi.
///
/// Cookie e'tiborga olinmaydi: bu manzillar begona saytlardan ham ochiq, tahrir esa faqat aniq
/// yuborilgan token bilan mumkin bo'lishi kerak.
pub async fn unwrap_token(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let request = match flatten_multipart(request).await {
        Ok(request) => request,
        Err(error) => return super::EsriError(error).into_response(),
    };
    let (mut parts, body) = request.into_parts();
    parts.headers.remove(header::COOKIE);

    let mut token = esri_header(&parts.headers).or_else(|| parameter(parts.uri.query().unwrap_or_default()));
    let is_form = parts.method == Method::POST
        && parts
            .headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|kind| kind.as_bytes().starts_with(FORM.as_bytes()));
    let body = if token.is_none() && is_form {
        let Ok(bytes) = to_bytes(body, MAX_FORM_BYTES).await else {
            return Error::bad_request("so'rov juda katta").into_response();
        };
        token = std::str::from_utf8(&bytes).ok().and_then(parameter);
        Body::from(bytes)
    } else {
        body
    };
    let value = token.and_then(|token| HeaderValue::try_from(format!("Bearer {token}")).ok());
    if let Some(value) = value {
        parts.headers.insert(header::AUTHORIZATION, value);
        // Muddati o'tgan tokenni mehmon deb qabul qilsak, ArcGIS qayta kirishni taklif qilmaydi.
        match Principal::from_request_parts(&mut parts, &state).await {
            Ok(principal) if principal.user().is_some() => {}
            Ok(_) => return invalid_token().into_response(),
            Err(error) => return error.into_response(),
        }
    }
    next.run(Request::from_parts(parts, body)).await
}

/// Esri kutubxonalari tahrirni `multipart/form-data` qilib yuboradi. U oddiy formaga aylantiriladi,
/// shunda qolgan kod bitta ko'rinish bilan ishlaydi.
async fn flatten_multipart(request: Request) -> Result<Request, Error> {
    let is_multipart = request
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"multipart/form-data"));
    if !is_multipart {
        return Ok(request);
    }
    let (mut parts, body) = request.into_parts();
    let unreadable = |_| Error::bad_request("forma buzuq yoki juda katta");
    let mut form = Multipart::from_request(Request::from_parts(parts.clone(), body), &())
        .await
        .map_err(|error| unreadable(error.status()))?;
    let mut fields = Vec::new();
    while let Some(field) = form.next_field().await.map_err(|error| unreadable(error.status()))? {
        let name = field.name().unwrap_or_default().to_owned();
        fields.push((name, field.text().await.map_err(|error| unreadable(error.status()))?));
    }
    let body = serde_urlencoded::to_string(&fields).map_err(|error| Error::bad_request(error.to_string()))?;
    parts.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(FORM));
    parts.headers.remove(header::CONTENT_LENGTH);
    Ok(Request::from_parts(parts, Body::from(body)))
}

fn invalid_token() -> Json<Value> {
    Json(json!({ "error": { "code": INVALID_TOKEN, "message": "Invalid Token", "details": [] } }))
}

fn esri_header(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("x-esri-authorization")?.to_str().ok()?;
    value.strip_prefix("Bearer ").map(str::to_owned)
}

fn parameter(encoded: &str) -> Option<String> {
    let parsed: TokenParameter = serde_urlencoded::from_str(encoded).ok()?;
    parsed.token.filter(|token| !token.is_empty())
}
