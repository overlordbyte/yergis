//! Server API'siga so'rovlar.

use gloo_net::http::{Request, RequestBuilder, Response};
use serde::{Serialize, de::DeserializeOwned};
use yergis_core::ErrorBody;

/// Foydalanuvchiga ko'rsatiladigan xato matni.
pub type Result<T> = std::result::Result<T, String>;

const OFFLINE: &str = "serverga ulanib bo'lmadi";

pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    json(send(Request::get(&url(path))).await?).await
}

pub async fn post<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Result<T> {
    json(send_json(Request::post(&url(path)), body).await?).await
}

/// Faylni so'rov tanasida, xotiraga o'qimasdan yuboradi.
pub async fn post_file<T: DeserializeOwned>(path: &str, file: web_sys::File) -> Result<T> {
    let request = Request::post(&url(path)).header("Content-Type", "application/octet-stream").body(file);
    let request = request.map_err(|error| error.to_string())?;
    json(check(request.send().await.map_err(|_| OFFLINE.to_owned())?).await?).await
}

pub async fn post_unit(path: &str, body: &impl Serialize) -> Result<()> {
    send_json(Request::post(&url(path)), body).await.map(drop)
}

pub async fn put<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Result<T> {
    json(send_json(Request::put(&url(path)), body).await?).await
}

pub async fn put_unit(path: &str, body: &impl Serialize) -> Result<()> {
    send_json(Request::put(&url(path)), body).await.map(drop)
}

pub async fn patch<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Result<T> {
    json(send_json(Request::patch(&url(path)), body).await?).await
}

pub async fn delete(path: &str) -> Result<()> {
    send(Request::delete(&url(path))).await.map(drop)
}

/// So'rov parametridagi maxsus belgilarni kodlaydi.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn url(path: &str) -> String {
    format!("/api{path}")
}

async fn send(request: RequestBuilder) -> Result<Response> {
    check(request.send().await.map_err(|_| OFFLINE.to_owned())?).await
}

async fn send_json(request: RequestBuilder, body: &impl Serialize) -> Result<Response> {
    let request = request.json(body).map_err(|error| error.to_string())?;
    check(request.send().await.map_err(|_| OFFLINE.to_owned())?).await
}

async fn check(response: Response) -> Result<Response> {
    if response.ok() {
        return Ok(response);
    }
    let status = response.status();
    Err(response
        .json::<ErrorBody>()
        .await
        .map_or_else(|_| format!("server xatosi: {status}"), |body| body.error))
}

async fn json<T: DeserializeOwned>(response: Response) -> Result<T> {
    response.json().await.map_err(|error| format!("server javobi tushunarsiz: {error}"))
}
