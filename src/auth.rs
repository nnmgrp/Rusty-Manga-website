use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqlitePool};

use crate::routes::{AppState, SiteBanner};

pub const SESSION_COOKIE_NAME: &str = "mrv_session";
pub const USER_SESSION_TTL_SECS: i64 = 24 * 3600;
pub const USER_REMEMBER_TTL_SECS: i64 = 30 * 86_400;
pub const STAFF_SESSION_TTL_SECS: i64 = 12 * 3600;
pub const STAFF_REMEMBER_TTL_SECS: i64 = 7 * 86_400;

pub const LOGIN_IP_LIMIT: usize = 10;
pub const LOGIN_USER_LIMIT: usize = 8;
pub const LOGIN_WINDOW: Duration = Duration::from_secs(5 * 60);
pub const REGISTER_IP_LIMIT: usize = 5;
pub const REGISTER_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const PASSWORD_CHANGE_LIMIT: usize = 5;
pub const PASSWORD_CHANGE_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const FORUM_POST_LIMIT: usize = 15;
pub const FORUM_POST_WINDOW: Duration = Duration::from_secs(5 * 60);
pub const COMMENT_POST_LIMIT: usize = 20;
pub const COMMENT_POST_WINDOW: Duration = Duration::from_secs(5 * 60);
pub const COMMENT_BURST_LIMIT: usize = 5;
pub const COMMENT_BURST_WINDOW: Duration = Duration::from_secs(30);
const RATE_PRUNE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPolicy {
    pub ttl_secs: i64,
    pub max_age_secs: Option<i64>,
}

pub fn session_policy(role: &str, remember: bool) -> SessionPolicy {
    let is_staff = role == "admin" || role == "mod";
    match (is_staff, remember) {
        (true, false) => SessionPolicy {
            ttl_secs: STAFF_SESSION_TTL_SECS,
            max_age_secs: None,
        },
        (true, true) => SessionPolicy {
            ttl_secs: STAFF_REMEMBER_TTL_SECS,
            max_age_secs: Some(STAFF_REMEMBER_TTL_SECS),
        },
        (false, false) => SessionPolicy {
            ttl_secs: USER_SESSION_TTL_SECS,
            max_age_secs: None,
        },
        (false, true) => SessionPolicy {
            ttl_secs: USER_REMEMBER_TTL_SECS,
            max_age_secs: Some(USER_REMEMBER_TTL_SECS),
        },
    }
}

#[derive(Clone, Default)]
pub struct AuthRateLimiter {
    inner: Arc<Mutex<RateLimiterState>>,
}

#[derive(Default)]
struct RateLimiterState {
    buckets: HashMap<String, RateBucket>,
    last_prune: Option<Instant>,
}

struct RateBucket {
    window: Duration,
    hits: VecDeque<Instant>,
}

impl AuthRateLimiter {
    pub fn allow_login(&self, ip: &str, username: &str) -> bool {
        let now = Instant::now();
        let norm_user = username.trim().to_lowercase();
        let ip_key = format!("login:ip:{ip}");
        let user_key = (!norm_user.is_empty()).then(|| format!("login:user:{norm_user}"));

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.maybe_prune(now);

        if state.count_active(&ip_key, LOGIN_WINDOW, now) >= LOGIN_IP_LIMIT {
            return false;
        }
        if let Some(ref uk) = user_key {
            if state.count_active(uk, LOGIN_WINDOW, now) >= LOGIN_USER_LIMIT {
                return false;
            }
        }

        state.record(ip_key, LOGIN_WINDOW, now);
        if let Some(uk) = user_key {
            state.record(uk, LOGIN_WINDOW, now);
        }
        true
    }

    pub fn allow_register(&self, ip: &str) -> bool {
        let now = Instant::now();
        let ip_key = format!("register:ip:{ip}");

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.maybe_prune(now);

        if state.count_active(&ip_key, REGISTER_WINDOW, now) >= REGISTER_IP_LIMIT {
            return false;
        }
        state.record(ip_key, REGISTER_WINDOW, now);
        true
    }

    pub fn allow_password_change(&self, user_id: i64) -> bool {
        let now = Instant::now();
        let key = format!("pwchange:user:{user_id}");

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.maybe_prune(now);

        if state.count_active(&key, PASSWORD_CHANGE_WINDOW, now) >= PASSWORD_CHANGE_LIMIT {
            return false;
        }
        state.record(key, PASSWORD_CHANGE_WINDOW, now);
        true
    }

    pub fn allow_forum_post(&self, user_id: i64) -> bool {
        let now = Instant::now();
        let key = format!("forum:user:{user_id}");

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.maybe_prune(now);

        if state.count_active(&key, FORUM_POST_WINDOW, now) >= FORUM_POST_LIMIT {
            return false;
        }
        state.record(key, FORUM_POST_WINDOW, now);
        true
    }

    pub fn allow_comment(&self, user_id: i64) -> bool {
        let now = Instant::now();
        let key = format!("comment:user:{user_id}");
        let burst_key = format!("comment:burst:{user_id}");

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.maybe_prune(now);

        if state.count_active(&burst_key, COMMENT_BURST_WINDOW, now) >= COMMENT_BURST_LIMIT {
            return false;
        }
        if state.count_active(&key, COMMENT_POST_WINDOW, now) >= COMMENT_POST_LIMIT {
            return false;
        }
        state.record(burst_key, COMMENT_BURST_WINDOW, now);
        state.record(key, COMMENT_POST_WINDOW, now);
        true
    }
}

impl RateLimiterState {
    fn maybe_prune(&mut self, now: Instant) {
        let due = self
            .last_prune
            .is_none_or(|t| now.saturating_duration_since(t) >= RATE_PRUNE_INTERVAL)
            || self.buckets.len() > 2048;
        if !due {
            return;
        }
        self.last_prune = Some(now);
        self.buckets.retain(|_, bucket| {
            let window = bucket.window;
            while bucket
                .hits
                .front()
                .is_some_and(|t| now.saturating_duration_since(*t) >= window)
            {
                bucket.hits.pop_front();
            }
            !bucket.hits.is_empty()
        });
    }

    fn count_active(&mut self, key: &str, window: Duration, now: Instant) -> usize {
        let Some(bucket) = self.buckets.get_mut(key) else {
            return 0;
        };
        while bucket
            .hits
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= window)
        {
            bucket.hits.pop_front();
        }
        bucket.hits.len()
    }

    fn record(&mut self, key: String, window: Duration, now: Instant) {
        let bucket = self.buckets.entry(key).or_insert_with(|| RateBucket {
            window,
            hits: VecDeque::new(),
        });
        bucket.window = window;
        bucket.hits.push_back(now);
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub bio: String,
    pub role: String,
    pub avatar_url: String,
    pub muted_until: Option<String>,
    pub banned_at: Option<String>,
    #[sqlx(default)]
    pub approved_at: Option<String>,
    pub csrf_token: String,
    #[sqlx(default)]
    pub unread_notifications: i64,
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

    pub fn label_name(&self) -> &str {
        let trimmed = self.display_name.trim();
        if trimmed.is_empty() {
            &self.username
        } else {
            trimmed
        }
    }
}

/// Общий контекст навигации для всех шаблонов, наследующих `base.html`.
#[derive(Debug, Clone)]
pub struct NavContext {
    pub active: &'static str,
    pub is_logged_in: bool,
    pub username: String,
    pub display_name: String,
    pub avatar_url: String,
    pub role_label: &'static str,
    pub is_admin: bool,
    pub is_moderator: bool,
    pub csrf_token: String,
    pub unread_notifications: i64,
    pub banner: Option<SiteBanner>,
    pub forum_enabled: bool,
    pub teams_enabled: bool,
}

impl NavContext {
    pub fn new(active: &'static str, user: Option<&AuthUser>) -> Self {
        match user {
            Some(u) => Self {
                active,
                is_logged_in: true,
                username: u.username.clone(),
                display_name: u.label_name().to_string(),
                avatar_url: u.avatar_url.clone(),
                role_label: u.role_label(),
                is_admin: u.is_admin(),
                is_moderator: u.can_moderate(),
                csrf_token: u.csrf_token.clone(),
                unread_notifications: u.unread_notifications,
                banner: None,
                forum_enabled: true,
                teams_enabled: false,
            },
            None => Self {
                active,
                is_logged_in: false,
                username: String::new(),
                display_name: String::new(),
                avatar_url: String::new(),
                role_label: "",
                is_admin: false,
                is_moderator: false,
                csrf_token: String::new(),
                unread_notifications: 0,
                banner: None,
                forum_enabled: true,
                teams_enabled: false,
            },
        }
    }

    pub fn with_state(mut self, state: &AppState) -> Self {
        self.banner = state.active_banner();
        self.forum_enabled = state.is_forum_enabled();
        self.teams_enabled = state.is_teams_enabled();
        self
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
            "SELECT u.id, u.username, u.display_name, u.bio, u.role, u.avatar_url, u.muted_until, u.banned_at, u.approved_at, s.csrf_token,
                    (SELECT COUNT(*) FROM notifications n WHERE n.user_id = u.id AND n.read_at IS NULL) AS unread_notifications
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
            Some(u) if u.banned_at.is_none() && u.approved_at.is_some() => Some(u),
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

pub fn dummy_password_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_password("mrv-timing-equalizer-never-matches-user-input").unwrap_or_else(|_| {
            "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string()
        })
    })
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn require_admin(user: &Option<AuthUser>) -> Result<&AuthUser, axum::response::Response> {
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Redirect};
    match user.as_ref() {
        None => Err(Redirect::to("/login?next=/admin").into_response()),
        Some(u) if u.is_admin() => Ok(u),
        Some(_) => Err((StatusCode::FORBIDDEN, "Доступ только для администратора").into_response()),
    }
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

pub async fn create_session(
    pool: &SqlitePool,
    user_id: i64,
    ttl_secs: i64,
) -> Result<(String, String), String> {
    let raw_token = random_hex(32);
    let token_hash = hash_token(&raw_token);
    let csrf_token = random_hex(24);
    let ttl = format!("+{} seconds", ttl_secs.max(1));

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

pub async fn cleanup_expired_sessions(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        "DELETE FROM sessions WHERE expires_at <= strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
    )
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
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

pub async fn delete_all_user_sessions(pool: &SqlitePool, user_id: i64) -> Result<u64, sqlx::Error> {
    let res = sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

pub async fn count_active_user_sessions(pool: &SqlitePool, user_id: i64) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM sessions
         WHERE user_id = ? AND expires_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap_or(0)
}

pub fn build_session_cookie(
    raw_token: &str,
    secure: bool,
    max_age_secs: Option<i64>,
) -> HeaderValue {
    let max_age = match max_age_secs {
        Some(secs) => format!("; Max-Age={}", secs.max(0)),
        None => String::new(),
    };
    let sec = if secure { "; Secure" } else { "" };
    let val =
        format!("{SESSION_COOKIE_NAME}={raw_token}; HttpOnly; SameSite=Lax; Path=/{max_age}{sec}");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_comment_enforces_burst_limit() {
        let limiter = AuthRateLimiter::default();
        for _ in 0..COMMENT_BURST_LIMIT {
            assert!(limiter.allow_comment(42));
        }
        // Next comment within 30s burst window is blocked for user 42 only.
        assert!(!limiter.allow_comment(42));
        assert!(limiter.allow_comment(99));
    }
}
