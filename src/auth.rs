use std::convert::Infallible;

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqlitePool};

use crate::routes::AppState;

pub const SESSION_COOKIE_NAME: &str = "mrv_session";
const SESSION_TTL_DAYS: i64 = 30;

#[derive(Debug, Clone, FromRow)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub role: String,
    #[allow(dead_code)]
    pub avatar_url: String,
    pub muted_until: Option<String>,
    pub banned_at: Option<String>,
    pub csrf_token: String,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }

    pub fn can_moderate(&self) -> bool {
        self.role == "admin" || self.role == "mod"
    }

    pub fn role_label(&self) -> &'static str {
        match self.role.as_str() {
            "admin" => "Админ",
            "mod" => "Модератор",
            _ => "",
        }
    }
}

/// Общий контекст навигации для всех шаблонов, наследующих `base.html`.
#[derive(Debug, Clone)]
pub struct NavContext {
    pub active: &'static str,
    pub is_logged_in: bool,
    pub username: String,
    pub role_label: &'static str,
    pub is_admin: bool,
    pub is_moderator: bool,
    pub csrf_token: String,
}

impl NavContext {
    pub fn new(active: &'static str, user: Option<&AuthUser>) -> Self {
        match user {
            Some(u) => Self {
                active,
                is_logged_in: true,
                username: u.username.clone(),
                role_label: u.role_label(),
                is_admin: u.is_admin(),
                is_moderator: u.can_moderate(),
                csrf_token: u.csrf_token.clone(),
            },
            None => Self {
                active,
                is_logged_in: false,
                username: String::new(),
                role_label: "",
                is_admin: false,
                is_moderator: false,
                csrf_token: String::new(),
            },
        }
    }
}

/// Извлекает текущего авторизованного пользователя из HttpOnly cookie (или `None`).
pub struct OptionalUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for OptionalUser {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(raw_token) = extract_cookie(&parts.headers, SESSION_COOKIE_NAME) else {
            return Ok(OptionalUser(None));
        };
        let token_hash = hash_token(&raw_token);
        let row = sqlx::query_as::<_, AuthUser>(
            "SELECT u.id, u.username, u.role, u.avatar_url, u.muted_until, u.banned_at, s.csrf_token
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?
               AND s.expires_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
        )
        .bind(&token_hash)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();

        let user = match row {
            Some(u) if u.banned_at.is_none() => Some(u),
            Some(_) => {
                let _ = sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
                    .bind(&token_hash)
                    .execute(&state.pool)
                    .await;
                None
            }
            None => None,
        };
        Ok(OptionalUser(user))
    }
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let mut salt_bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt_bytes);
    let salt =
        SaltString::encode_b64(&salt_bytes).map_err(|e| format!("Ошибка генерации соли: {e}"))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("Ошибка хеширования пароля: {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn random_hex(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex_encode(&buf)
}

pub fn hash_token(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    hex_encode(&digest)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn verify_csrf_token(user: &AuthUser, candidate: &str) -> bool {
    !candidate.is_empty() && constant_time_eq(&user.csrf_token, candidate.trim())
}

pub fn verify_csrf_header(user: &AuthUser, headers: &HeaderMap) -> bool {
    headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .map(|v| verify_csrf_token(user, v))
        .unwrap_or(false)
}

pub async fn create_session(pool: &SqlitePool, user_id: i64) -> Result<(String, String), String> {
    let raw_token = random_hex(32);
    let token_hash = hash_token(&raw_token);
    let csrf_token = random_hex(24);
    let ttl = format!("+{SESSION_TTL_DAYS} days");

    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at)
         VALUES (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?))",
    )
    .bind(&token_hash)
    .bind(user_id)
    .bind(&csrf_token)
    .bind(&ttl)
    .execute(pool)
    .await
    .map_err(|e| format!("Не удалось создать сессию: {e}"))?;

    Ok((raw_token, csrf_token))
}

pub async fn delete_session_by_headers(pool: &SqlitePool, headers: &HeaderMap) {
    if let Some(raw) = extract_cookie(headers, SESSION_COOKIE_NAME) {
        let token_hash = hash_token(&raw);
        let _ = sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(&token_hash)
            .execute(pool)
            .await;
    }
}

pub fn build_session_cookie(raw_token: &str, secure: bool) -> HeaderValue {
    let max_age = SESSION_TTL_DAYS * 86_400;
    let sec = if secure { "; Secure" } else { "" };
    let val = format!(
        "{SESSION_COOKIE_NAME}={raw_token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}{sec}"
    );
    HeaderValue::from_str(&val).expect("valid set-cookie header")
}

pub fn build_clear_cookie(secure: bool) -> HeaderValue {
    let sec = if secure { "; Secure" } else { "" };
    let val = format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{sec}");
    HeaderValue::from_str(&val).expect("valid clear-cookie header")
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for header_val in headers.get_all(COOKIE) {
        let Ok(s) = header_val.to_str() else {
            continue;
        };
        for pair in s.split(';') {
            let Some((k, v)) = pair.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn safe_next_path(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') && !trimmed.starts_with("//") && !trimmed.starts_with("/\\") {
        trimmed
    } else {
        "/"
    }
}

pub fn set_cookie_header_name() -> axum::http::HeaderName {
    SET_COOKIE
}
