use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use rand::{Rng, distr::Alphanumeric};
use tokio::task::spawn_blocking;

use crate::error::{Error, Result};

const MIN_LENGTH: usize = 10;
const MAX_LENGTH: usize = 256;

pub fn check_strength(password: &str) -> Result<()> {
    let length = password.chars().count();
    if (MIN_LENGTH..=MAX_LENGTH).contains(&length) {
        Ok(())
    } else {
        Err(Error::bad_request(format!("parol kamida {MIN_LENGTH} belgidan iborat bo'lsin")))
    }
}

pub fn generate() -> String {
    rand::rng().sample_iter(Alphanumeric).take(20).map(char::from).collect()
}

/// Argon2id ataylab og'ir, shuning uchun alohida oqimda ishlaydi.
pub async fn hash(password: String) -> Result<String> {
    run(move || hash_blocking(&password)).await
}

/// `hash` bo'lmasa ham bir xil vaqt sarflaydi: javob vaqtidan login borligini bilib bo'lmaydi.
pub async fn verify(password: String, hash: Option<String>) -> Result<bool> {
    run(move || {
        let Some(hash) = hash else {
            hash_blocking(&password)?;
            return Ok(false);
        };
        let parsed = PasswordHash::new(&hash).map_err(|error| Error::Internal(error.to_string()))?;
        Ok(Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
    })
    .await
}

fn hash_blocking(password: &str) -> Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|error| Error::Internal(error.to_string()))
}

async fn run<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    spawn_blocking(job).await.map_err(|error| Error::Internal(error.to_string()))?
}
