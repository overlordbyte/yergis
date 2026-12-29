//! LDAP / Active Directory: parol tashkilot serverida tekshiriladi, bu yerda saqlanmaydi.

use std::time::Duration;

use ldap3::{LdapConnAsync, LdapConnSettings, LdapError};

use crate::error::{Error, Result};

const TIMEOUT: Duration = Duration::from_secs(5);
/// LDAP `invalidCredentials` kodi.
const INVALID_CREDENTIALS: u32 = 49;

/// `template` ichidagi `{username}` o'rniga login qo'yilib, shu nom bilan kirib ko'riladi.
pub async fn verify(url: &str, template: &str, username: &str, password: &str) -> Result<bool> {
    // Bo'sh parolni LDAP "mehmon" deb qabul qiladi va kirish muvaffaqiyatli bo'lib ko'rinadi.
    if password.is_empty() || !is_safe(username) {
        return Ok(false);
    }
    let failed = |error: LdapError| Error::Internal(format!("LDAP serveriga ulanib bo'lmadi: {error}"));
    let settings = LdapConnSettings::new().set_conn_timeout(TIMEOUT);
    let (connection, mut ldap) = LdapConnAsync::with_settings(settings, url).await.map_err(failed)?;
    ldap3::drive!(connection);
    let name = template.replace("{username}", username);
    let reply = ldap.with_timeout(TIMEOUT).simple_bind(&name, password).await.map_err(failed)?;
    ldap.unbind().await.ok();
    match reply.rc {
        0 => Ok(true),
        INVALID_CREDENTIALS => Ok(false),
        code => Err(Error::Internal(format!("LDAP xatosi {code}: {}", reply.text))),
    }
}

/// Bu belgilar DN ichida maxsus ma'noga ega emas, demak ekranlash shart emas.
fn is_safe(username: &str) -> bool {
    !username.is_empty()
        && username.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::is_safe;

    #[test]
    fn injected_names_are_refused() {
        assert!(is_safe("a.karimov"));
        for name in ["", "admin,dc=uz", "a)(uid=*", "a b", "\0"] {
            assert!(!is_safe(name), "{name:?}");
        }
    }
}
