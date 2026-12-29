use axum::{
    Json,
    extract::rejection::{BytesRejection, FormRejection, JsonRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use yergis_core::ErrorBody;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    BadRequest(String),
    #[error("tizimga kirish kerak")]
    Unauthorized,
    #[error("login yoki parol noto'g'ri")]
    InvalidCredentials,
    #[error("bu amal uchun ruxsatingiz yo'q")]
    Forbidden,
    #[error("topilmadi")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("urinishlar juda ko'p, birozdan keyin qayta urining")]
    TooManyAttempts,
    #[error("baza xatosi: {0}")]
    Database(#[from] sqlx::Error),
    #[error("migratsiya xatosi: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("{0}")]
    Io(std::io::Error),
    /// Server ishga tushishi uchun sharoit yetarli emas.
    #[error("{0}")]
    Setup(String),
    #[error("ichki xato: {0}")]
    Internal(String),
}

impl Error {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::BadRequest(message.into())
    }

    pub(crate) fn status_and_message(&self) -> (StatusCode, String) {
        let status = match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized | Self::InvalidCredentials => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::TooManyAttempts => StatusCode::TOO_MANY_REQUESTS,
            Self::Database(error) => return database_error(error),
            Self::Migration(_) | Self::Io(_) | Self::Setup(_) | Self::Internal(_) => {
                tracing::error!("{self}");
                return internal();
            }
        };
        (status, self.to_string())
    }
}

fn internal() -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, "serverda ichki xato yuz berdi".into())
}

/// Foydalanuvchi ma'lumoti sababli chiqqan SQL xatolarini 4xx ga aylantiradi; qolganlari yashiriladi.
fn database_error(error: &sqlx::Error) -> (StatusCode, String) {
    let sqlx::Error::Database(cause) = error else {
        tracing::error!("baza xatosi: {error}");
        return internal();
    };
    let code = cause.code().unwrap_or_default();
    match code.as_ref() {
        "23505" => (StatusCode::CONFLICT, "bunday yozuv allaqachon bor".into()),
        "23503" => (StatusCode::CONFLICT, "yozuv boshqa ma'lumotlar bilan bog'langan".into()),
        "57014" => (StatusCode::SERVICE_UNAVAILABLE, "so'rov juda uzoq davom etdi".into()),
        // 22: noto'g'ri qiymat, 23: cheklov buzilgan.
        code if code.starts_with("22") || code.starts_with("23") => {
            (StatusCode::BAD_REQUEST, format!("qiymat qabul qilinmadi: {}", cause.message()))
        }
        _ => {
            tracing::error!("baza xatosi: {error}");
            internal()
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, error) = self.status_and_message();
        (status, Json(ErrorBody { error })).into_response()
    }
}

macro_rules! from_rejection {
    ($($rejection:ty),+) => {
        $(impl From<$rejection> for Error {
            fn from(rejection: $rejection) -> Self {
                Self::BadRequest(rejection.body_text())
            }
        })+
    };
}
from_rejection!(BytesRejection, JsonRejection, QueryRejection, FormRejection);
