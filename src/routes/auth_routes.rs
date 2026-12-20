use std::net::{IpAddr, SocketAddr};

use askama::Template;
use axum::extract::{ConnectInfo, Extension, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::auth::{
    build_clear_cookie, build_session_cookie, count_active_user_sessions, create_session,
    delete_all_user_sessions, delete_session_by_headers, dummy_password_hash, hash_password,
    safe_next_path, session_policy, set_cookie_header_name, verify_csrf_token, verify_password,
    AuthUser, NavContext, OptionalUser,
};
use crate::db::{get_registration_mode, RegistrationMode};
use crate::routes::{AppState, HtmlTemplate};

#[derive(Deserialize, Default)]
pub struct AuthQuery {
    #[serde(default)]
    pub next: String,
    #[serde(default)]
    pub tab: String,
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    nav: NavContext,
    mode: &'static str,
    next: String,
    error: String,
    notice_ok: String,
    username_val: String,
    invite_val: String,
    registration_mode: &'static str,
    is_first_user: bool,
}

pub async fn login_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<AuthQuery>,
) -> Response {
    if user.is_some() {
        return Redirect::to(safe_next_path(&q.next)).into_response();
    }
    let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    let reg_mode = get_registration_mode(&state.pool).await;
    let mode = if q.tab == "register" || total_users == 0 {
        "register"
    } else {
        "login"
    };
    HtmlTemplate(LoginTemplate {
        nav: NavContext::new("auth", None).with_state(&state),
        mode,
        next: safe_next_path(&q.next).to_string(),
        error: String::new(),
        notice_ok: String::new(),
        username_val: String::new(),
        invite_val: String::new(),
        registration_mode: reg_mode.as_str(),
        is_first_user: total_users == 0,
    })
    .into_response()
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub next: String,
    #[serde(default)]
    pub remember: Option<String>,
}

fn is_remember_checked(raw: Option<&str>) -> bool {
    match raw.map(str::trim) {
        None | Some("") | Some("0") => false,
        Some(v) if v.eq_ignore_ascii_case("false") => false,
        Some(_) => true,
    }
}

fn parse_header_ip(raw: Option<&str>) -> Option<String> {
    raw?.trim().parse::<IpAddr>().ok().map(|ip| ip.to_string())
}

fn client_ip(
    headers: &HeaderMap,
    ext: Option<&Extension<ConnectInfo<SocketAddr>>>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(ip) = parse_header_ip(
            headers
                .get("cf-connecting-ip")
                .and_then(|v| v.to_str().ok()),
        ) {
            return ip;
        }
        if let Some(first_xff) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
        {
            if let Some(ip) = parse_header_ip(Some(first_xff)) {
                return ip;
            }
        }
    }
    ext.map(|Extension(ConnectInfo(addr))| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

pub async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    ext: Option<Extension<ConnectInfo<SocketAddr>>>,
    Form(form): Form<LoginForm>,
) -> Response {
    let username = form.username.trim().to_string();
    let next = safe_next_path(&form.next).to_string();
    let ip = client_ip(&headers, ext.as_ref(), state.trust_proxy);
    if !state.rate_limiter.allow_login(&ip, &username) {
        return render_auth_status(
            &state,
            StatusCode::TOO_MANY_REQUESTS,
            "login",
            &next,
            &username,
            "Слишком много попыток, попробуйте через несколько минут",
        )
        .await;
    }

    let remember = is_remember_checked(form.remember.as_deref());
    let row = sqlx::query_as::<_, (i64, String, String, Option<String>, Option<String>)>(
        "SELECT id, password_hash, role, banned_at, approved_at FROM users WHERE LOWER(username) = LOWER(?)",
    )
    .bind(&username)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some((user_id, password_hash, role, banned_at, approved_at)) = row else {
        let password = form.password;
        let _ = tokio::task::spawn_blocking(move || {
            let _ = verify_password(&password, dummy_password_hash());
        })
        .await;
        return render_auth_error(
            &state,
            "login",
            &next,
            &username,
            "Неверный логин или пароль",
        )
        .await;
    };

    let password = form.password;
    let hash_for_check = password_hash;
    let password_ok =
        tokio::task::spawn_blocking(move || verify_password(&password, &hash_for_check))
            .await
            .unwrap_or(false);
    if !password_ok {
        return render_auth_error(
            &state,
            "login",
            &next,
            &username,
            "Неверный логин или пароль",
        )
        .await;
    }
    if banned_at.is_some() {
        return render_auth_error(&state, "login", &next, &username, "Аккаунт заблокирован").await;
    }
    if approved_at.is_none() {
        return render_auth_error(
            &state,
            "login",
            &next,
            &username,
            "Аккаунт ожидает подтверждения модератором",
        )
        .await;
    }

    let policy = session_policy(&role, remember);
    let Ok((raw_token, _)) = create_session(&state.pool, user_id, policy.ttl_secs).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось создать сессию",
        )
            .into_response();
    };
    let mut res = Redirect::to(&next).into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_session_cookie(&raw_token, state.cookie_secure, policy.max_age_secs),
    );
    res
}

#[derive(Deserialize)]
pub struct RegisterForm {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub invite_code: String,
    #[serde(default)]
    pub next: String,
}

pub async fn register_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    ext: Option<Extension<ConnectInfo<SocketAddr>>>,
    Form(form): Form<RegisterForm>,
) -> Response {
    let username = form.username.trim().to_string();
    let invite_code = form.invite_code.trim().to_uppercase();
    let next = safe_next_path(&form.next).to_string();
    let ip = client_ip(&headers, ext.as_ref(), state.trust_proxy);
    if !state.rate_limiter.allow_register(&ip) {
        return render_auth_status_with_invite(
            &state,
            StatusCode::TOO_MANY_REQUESTS,
            "register",
            &next,
            &username,
            &invite_code,
            "Слишком много попыток, попробуйте через несколько минут",
            "",
        )
        .await;
    }

    if username.chars().count() < 2 || username.chars().count() > 32 {
        return render_auth_status_with_invite(
            &state,
            StatusCode::BAD_REQUEST,
            "register",
            &next,
            &username,
            &invite_code,
            "Имя пользователя должно быть от 2 до 32 символов",
            "",
        )
        .await;
    }
    let pw_len = form.password.chars().count();
    if !(6..=128).contains(&pw_len) {
        return render_auth_status_with_invite(
            &state,
            StatusCode::BAD_REQUEST,
            "register",
            &next,
            &username,
            &invite_code,
            "Пароль должен быть от 6 до 128 символов",
            "",
        )
        .await;
    }

    let password = form.password;
    let password_hash = match tokio::task::spawn_blocking(move || hash_password(&password)).await {
        Ok(Ok(h)) => h,
        Ok(Err(err)) => {
            return render_auth_status_with_invite(
                &state,
                StatusCode::BAD_REQUEST,
                "register",
                &next,
                &username,
                &invite_code,
                &err,
                "",
            )
            .await
        }
        Err(_) => {
            return render_auth_status_with_invite(
                &state,
                StatusCode::INTERNAL_SERVER_ERROR,
                "register",
                &next,
                &username,
                &invite_code,
                "Ошибка хеширования пароля",
                "",
            )
            .await
        }
    };

    let Ok(mut tx) = state.pool.begin_with("BEGIN IMMEDIATE").await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Ошибка БД").into_response();
    };
    let exists: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE LOWER(username) = LOWER(?)")
            .bind(&username)
            .fetch_one(&mut *tx)
            .await
            .unwrap_or(0);
    if exists > 0 {
        let _ = tx.rollback().await;
        return render_auth_status_with_invite(
            &state,
            StatusCode::BAD_REQUEST,
            "register",
            &next,
            &username,
            &invite_code,
            "Пользователь с таким именем уже существует",
            "",
        )
        .await;
    }

    // Первый зарегистрированный аккаунт автоматически становится администратором и сразу подтверждён.
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await
        .unwrap_or(0);
    let is_first = total == 0;
    let role = if is_first { "admin" } else { "user" };

    let reg_mode = if is_first {
        RegistrationMode::Open
    } else {
        let raw: Option<String> =
            sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'registration_mode'")
                .fetch_optional(&mut *tx)
                .await
                .ok()
                .flatten();
        RegistrationMode::parse(raw.as_deref().unwrap_or("open"))
    };

    let mut auto_approve = true;
    if !is_first {
        match reg_mode {
            RegistrationMode::Closed => {
                let _ = tx.rollback().await;
                return render_auth_status_with_invite(
                    &state,
                    StatusCode::FORBIDDEN,
                    "register",
                    &next,
                    &username,
                    &invite_code,
                    "Регистрация сейчас закрыта",
                    "",
                )
                .await;
            }
            RegistrationMode::Approval => {
                auto_approve = false;
            }
            RegistrationMode::Invite => {
                if invite_code.is_empty() {
                    let _ = tx.rollback().await;
                    return render_auth_status_with_invite(
                        &state,
                        StatusCode::BAD_REQUEST,
                        "register",
                        &next,
                        &username,
                        &invite_code,
                        "Для регистрации нужен инвайт-код",
                        "",
                    )
                    .await;
                }
                let updated = sqlx::query(
                    "UPDATE invite_codes
                     SET uses = uses + 1
                     WHERE UPPER(code) = UPPER(?)
                       AND revoked_at IS NULL
                       AND uses < max_uses
                       AND (expires_at IS NULL OR expires_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
                )
                .bind(&invite_code)
                .execute(&mut *tx)
                .await;
                let rows = updated.map(|r| r.rows_affected()).unwrap_or(0);
                if rows == 0 {
                    let _ = tx.rollback().await;
                    return render_auth_status_with_invite(
                        &state,
                        StatusCode::BAD_REQUEST,
                        "register",
                        &next,
                        &username,
                        &invite_code,
                        "Инвайт-код недействителен, отозван или исчерпан",
                        "",
                    )
                    .await;
                }
            }
            RegistrationMode::Open => {}
        }
    }

    let user_id: Result<i64, _> = if auto_approve {
        sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role, approved_at)
             VALUES (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             RETURNING id",
        )
        .bind(&username)
        .bind(&password_hash)
        .bind(role)
        .fetch_one(&mut *tx)
        .await
    } else {
        sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role, approved_at)
             VALUES (?, ?, ?, NULL)
             RETURNING id",
        )
        .bind(&username)
        .bind(&password_hash)
        .bind(role)
        .fetch_one(&mut *tx)
        .await
    };

    let Ok(user_id) = user_id else {
        let _ = tx.rollback().await;
        return render_auth_status_with_invite(
            &state,
            StatusCode::INTERNAL_SERVER_ERROR,
            "register",
            &next,
            &username,
            &invite_code,
            "Не удалось создать пользователя",
            "",
        )
        .await;
    };
    if tx.commit().await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Ошибка фиксации БД").into_response();
    }

    if !auto_approve {
        return render_auth_status_with_invite(
            &state,
            StatusCode::OK,
            "login",
            &next,
            &username,
            "",
            "",
            "Аккаунт создан и ожидает подтверждения модератором.",
        )
        .await;
    }

    let policy = session_policy(role, false);
    let Ok((raw_token, _)) = create_session(&state.pool, user_id, policy.ttl_secs).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось создать сессию",
        )
            .into_response();
    };
    let mut res = Redirect::to(&next).into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_session_cookie(&raw_token, state.cookie_secure, policy.max_age_secs),
    );
    res
}

#[derive(Deserialize)]
pub struct LogoutForm {
    #[serde(default)]
    pub _csrf: String,
}

pub async fn logout_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Form(form): Form<LogoutForm>,
) -> Response {
    if let Some(ref u) = user {
        if !verify_csrf_token(u, &form._csrf) {
            return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
        }
    }
    delete_session_by_headers(&state.pool, &headers).await;
    let mut res = Redirect::to("/").into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_clear_cookie(state.cookie_secure),
    );
    res
}

/* ---------- Безопасность аккаунта ---------- */

#[derive(Deserialize, Default)]
pub struct AccountQuery {
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Template)]
#[template(path = "account.html")]
struct AccountTemplate {
    nav: NavContext,
    username: String,
    display_name: String,
    bio: String,
    avatar_url: String,
    initial: String,
    role_label: &'static str,
    active_sessions: i64,
    notice_ok: String,
    notice_err: String,
}

fn account_role_label(role: &str) -> &'static str {
    match role {
        "admin" => "Администратор",
        "mod" => "Модератор",
        _ => "Пользователь",
    }
}

async fn render_account(
    state: &AppState,
    user: &AuthUser,
    status: StatusCode,
    notice_ok: &str,
    notice_err: &str,
) -> Response {
    let active_sessions = count_active_user_sessions(&state.pool, user.id).await;
    let initial = user
        .label_name()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());
    (
        status,
        HtmlTemplate(AccountTemplate {
            nav: NavContext::new("account", Some(user)).with_state(&state),
            username: user.username.clone(),
            display_name: user.display_name.clone(),
            bio: user.bio.clone(),
            avatar_url: user.avatar_url.clone(),
            initial,
            role_label: account_role_label(&user.role),
            active_sessions,
            notice_ok: notice_ok.to_string(),
            notice_err: notice_err.to_string(),
        }),
    )
        .into_response()
}

pub async fn account_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<AccountQuery>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    let notice_ok = match q.ok.as_str() {
        "password" => "Пароль изменён. Все остальные сессии завершены.",
        "profile" => "Профиль обновлён.",
        "avatar" => "Аватар обновлён.",
        "avatar_deleted" => "Аватар удалён.",
        _ => "",
    };
    render_account(&state, &user, StatusCode::OK, notice_ok, q.err.trim()).await
}

#[derive(Deserialize)]
pub struct ChangePasswordForm {
    #[serde(default)]
    pub _csrf: String,
    pub current_password: String,
    pub new_password: String,
    pub confirm_password: String,
}

pub async fn change_password_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<ChangePasswordForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (
            StatusCode::FORBIDDEN,
            "Неверный CSRF-токен — обновите страницу",
        )
            .into_response();
    }
    if !state.rate_limiter.allow_password_change(user.id) {
        return render_account(
            &state,
            &user,
            StatusCode::TOO_MANY_REQUESTS,
            "",
            "Слишком много попыток, попробуйте через несколько минут",
        )
        .await;
    }
    let new_pw_len = form.new_password.chars().count();
    if !(6..=128).contains(&new_pw_len) {
        return render_account(
            &state,
            &user,
            StatusCode::BAD_REQUEST,
            "",
            "Новый пароль должен быть от 6 до 128 символов",
        )
        .await;
    }
    if form.new_password != form.confirm_password {
        return render_account(
            &state,
            &user,
            StatusCode::BAD_REQUEST,
            "",
            "Новый пароль и подтверждение не совпадают",
        )
        .await;
    }

    let current_hash: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(user.id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(current_hash) = current_hash else {
        return Redirect::to("/login?next=/account").into_response();
    };

    let current_pw = form.current_password;
    let current_ok =
        tokio::task::spawn_blocking(move || verify_password(&current_pw, &current_hash))
            .await
            .unwrap_or(false);
    if !current_ok {
        return render_account(
            &state,
            &user,
            StatusCode::BAD_REQUEST,
            "",
            "Неверный текущий пароль",
        )
        .await;
    }

    let new_pw = form.new_password;
    let new_hash = match tokio::task::spawn_blocking(move || hash_password(&new_pw)).await {
        Ok(Ok(h)) => h,
        _ => {
            return render_account(
                &state,
                &user,
                StatusCode::INTERNAL_SERVER_ERROR,
                "",
                "Не удалось захэшировать новый пароль",
            )
            .await;
        }
    };

    let Ok(mut tx) = state.pool.begin_with("BEGIN IMMEDIATE").await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Ошибка БД").into_response();
    };
    if sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(&new_hash)
        .bind(user.id)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(user.id)
            .execute(&mut *tx)
            .await
            .is_err()
        || tx.commit().await.is_err()
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Ошибка обновления БД").into_response();
    }

    let policy = session_policy(&user.role, false);
    let Ok((raw_token, _)) = create_session(&state.pool, user.id, policy.ttl_secs).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Пароль изменён, но не удалось создать новую сессию — войдите заново",
        )
            .into_response();
    };
    let mut res = Redirect::to("/account?ok=password").into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_session_cookie(&raw_token, state.cookie_secure, policy.max_age_secs),
    );
    res
}

pub async fn logout_all_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<LogoutForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (
            StatusCode::FORBIDDEN,
            "Неверный CSRF-токен — обновите страницу",
        )
            .into_response();
    }
    let _ = delete_all_user_sessions(&state.pool, user.id).await;
    let mut res = Redirect::to("/login").into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_clear_cookie(state.cookie_secure),
    );
    res
}

async fn render_auth_error(
    state: &AppState,
    mode: &'static str,
    next: &str,
    username: &str,
    error: &str,
) -> Response {
    render_auth_status(state, StatusCode::BAD_REQUEST, mode, next, username, error).await
}

async fn render_auth_status(
    state: &AppState,
    status: StatusCode,
    mode: &'static str,
    next: &str,
    username: &str,
    error: &str,
) -> Response {
    render_auth_status_with_invite(state, status, mode, next, username, "", error, "").await
}

#[allow(clippy::too_many_arguments)]
async fn render_auth_status_with_invite(
    state: &AppState,
    status: StatusCode,
    mode: &'static str,
    next: &str,
    username: &str,
    invite_val: &str,
    error: &str,
    notice_ok: &str,
) -> Response {
    let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    let reg_mode = get_registration_mode(&state.pool).await;
    (
        status,
        HtmlTemplate(LoginTemplate {
            nav: NavContext::new("auth", None).with_state(&state),
            mode,
            next: next.to_string(),
            error: error.to_string(),
            notice_ok: notice_ok.to_string(),
            username_val: username.to_string(),
            invite_val: invite_val.to_string(),
            registration_mode: reg_mode.as_str(),
            is_first_user: total_users == 0,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{
        cleanup_expired_sessions, LOGIN_IP_LIMIT, LOGIN_USER_LIMIT, STAFF_REMEMBER_TTL_SECS,
        STAFF_SESSION_TTL_SECS, USER_REMEMBER_TTL_SECS, USER_SESSION_TTL_SECS,
    };
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_state_with_users() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        let pw_hash = hash_password("secret123").expect("hash password");
        for (id, name, role) in [
            (1, "reader", "user"),
            (2, "moder", "mod"),
            (3, "boss", "admin"),
        ] {
            sqlx::query(
                "INSERT INTO users (id, username, password_hash, role, approved_at)
                 VALUES (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
            )
            .bind(id)
            .bind(name)
            .bind(&pw_hash)
            .bind(role)
            .execute(&pool)
            .await
            .expect("seed user");
        }
        AppState {
            pool,
            media_dir: std::path::PathBuf::from("."),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: String::new(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: std::sync::Arc::default(),
            forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    async fn expires_in_secs(state: &AppState, user_id: i64) -> i64 {
        sqlx::query_scalar(
            "SELECT CAST(ROUND((julianday(expires_at) - julianday('now')) * 86400) AS INTEGER)
             FROM sessions WHERE user_id = ? ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )
        .bind(user_id)
        .fetch_one(&state.pool)
        .await
        .expect("fetch expires_at")
    }

    #[tokio::test]
    async fn registration_modes_invite_approval_and_closed_work() {
        let state = test_state_with_users().await;
        let ip1: SocketAddr = "10.0.1.1:4000".parse().unwrap();
        let ip2: SocketAddr = "10.0.1.2:4000".parse().unwrap();
        let ip3: SocketAddr = "10.0.1.3:4000".parse().unwrap();
        let ip4: SocketAddr = "10.0.1.4:4000".parse().unwrap();

        // 1. closed: блокирует регистрацию.
        crate::db::set_setting(&state.pool, "registration_mode", "closed")
            .await
            .unwrap();
        let closed_res = register_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip1))),
            Form(RegisterForm {
                username: "closeduser".to_string(),
                password: "password123".to_string(),
                invite_code: String::new(),
                next: "/".to_string(),
            }),
        )
        .await;
        assert_eq!(closed_res.status(), StatusCode::FORBIDDEN);

        // 2. invite: требует валидный одноразовый код и сжигает его.
        crate::db::set_setting(&state.pool, "registration_mode", "invite")
            .await
            .unwrap();
        sqlx::query("INSERT INTO invite_codes (code, max_uses) VALUES ('TEST-1234', 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        let no_code = register_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip2))),
            Form(RegisterForm {
                username: "invuser1".to_string(),
                password: "password123".to_string(),
                invite_code: String::new(),
                next: "/".to_string(),
            }),
        )
        .await;
        assert_eq!(no_code.status(), StatusCode::BAD_REQUEST);

        let ok_code = register_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip2))),
            Form(RegisterForm {
                username: "invuser1".to_string(),
                password: "password123".to_string(),
                invite_code: "test-1234".to_string(),
                next: "/".to_string(),
            }),
        )
        .await;
        assert_eq!(ok_code.status(), StatusCode::SEE_OTHER);

        let reused = register_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip3))),
            Form(RegisterForm {
                username: "invuser2".to_string(),
                password: "password123".to_string(),
                invite_code: "TEST-1234".to_string(),
                next: "/".to_string(),
            }),
        )
        .await;
        assert_eq!(reused.status(), StatusCode::BAD_REQUEST);

        // 3. approval: создаёт pending аккаунт без входа, после одобрения вход разрешён.
        crate::db::set_setting(&state.pool, "registration_mode", "approval")
            .await
            .unwrap();
        let pending_res = register_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip4))),
            Form(RegisterForm {
                username: "pendinguser".to_string(),
                password: "password123".to_string(),
                invite_code: String::new(),
                next: "/".to_string(),
            }),
        )
        .await;
        assert_eq!(pending_res.status(), StatusCode::OK);
        assert!(pending_res
            .headers()
            .get(set_cookie_header_name())
            .is_none());

        let blocked_login = login_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip4))),
            Form(LoginForm {
                username: "pendinguser".to_string(),
                password: "password123".to_string(),
                next: "/".to_string(),
                remember: None,
            }),
        )
        .await;
        assert_eq!(blocked_login.status(), StatusCode::BAD_REQUEST);

        sqlx::query(
            "UPDATE users SET approved_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE username = 'pendinguser'",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let ok_login = login_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip4))),
            Form(LoginForm {
                username: "pendinguser".to_string(),
                password: "password123".to_string(),
                next: "/".to_string(),
                remember: None,
            }),
        )
        .await;
        assert_eq!(ok_login.status(), StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn login_cookie_and_session_ttl_depend_on_role_and_remember() {
        let state = test_state_with_users().await;
        let cases = [
            (1, "reader", None, USER_SESSION_TTL_SECS, None),
            (
                1,
                "reader",
                Some("1"),
                USER_REMEMBER_TTL_SECS,
                Some(USER_REMEMBER_TTL_SECS),
            ),
            (2, "moder", None, STAFF_SESSION_TTL_SECS, None),
            (
                2,
                "moder",
                Some("1"),
                STAFF_REMEMBER_TTL_SECS,
                Some(STAFF_REMEMBER_TTL_SECS),
            ),
            (3, "boss", Some("0"), STAFF_SESSION_TTL_SECS, None),
            (
                3,
                "boss",
                Some("on"),
                STAFF_REMEMBER_TTL_SECS,
                Some(STAFF_REMEMBER_TTL_SECS),
            ),
        ];

        for (idx, (user_id, username, remember, expected_ttl, expected_max_age)) in
            cases.into_iter().enumerate()
        {
            let ip: SocketAddr = format!("10.0.0.{}:4000", idx + 1).parse().unwrap();
            let res = login_submit(
                State(state.clone()),
                HeaderMap::new(),
                Some(Extension(ConnectInfo(ip))),
                Form(LoginForm {
                    username: username.to_string(),
                    password: "secret123".to_string(),
                    next: "/".to_string(),
                    remember: remember.map(str::to_string),
                }),
            )
            .await;
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            let cookie = res
                .headers()
                .get(set_cookie_header_name())
                .expect("set-cookie header")
                .to_str()
                .expect("valid header str");
            match expected_max_age {
                Some(secs) => {
                    assert!(
                        cookie.contains(&format!("Max-Age={secs}")),
                        "expected Max-Age={secs} in {cookie}"
                    );
                }
                None => {
                    assert!(
                        !cookie.contains("Max-Age="),
                        "expected session cookie without Max-Age, got {cookie}"
                    );
                    assert!(
                        !cookie.contains("Expires="),
                        "expected session cookie without Expires, got {cookie}"
                    );
                }
            }
            let actual_ttl = expires_in_secs(&state, user_id).await;
            assert!(
                (actual_ttl - expected_ttl).abs() <= 5,
                "role={username} remember={remember:?}: expected ~{expected_ttl}s, got {actual_ttl}s"
            );
        }
    }

    #[tokio::test]
    async fn login_rate_limit_returns_429_for_ip_and_username() {
        let state = test_state_with_users().await;
        let ip: SocketAddr = "192.0.2.10:12345".parse().unwrap();

        for i in 0..LOGIN_IP_LIMIT {
            let res = login_submit(
                State(state.clone()),
                HeaderMap::new(),
                Some(Extension(ConnectInfo(ip))),
                Form(LoginForm {
                    username: format!("missing-{i}"),
                    password: "wrong".to_string(),
                    next: "/".to_string(),
                    remember: None,
                }),
            )
            .await;
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "attempt {i}");
        }
        let blocked = login_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(ip))),
            Form(LoginForm {
                username: "missing-over".to_string(),
                password: "wrong".to_string(),
                next: "/".to_string(),
                remember: None,
            }),
        )
        .await;
        assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);

        for i in 0..LOGIN_USER_LIMIT {
            let other_ip: SocketAddr = format!("198.51.100.{}:12345", i + 1).parse().unwrap();
            let res = login_submit(
                State(state.clone()),
                HeaderMap::new(),
                Some(Extension(ConnectInfo(other_ip))),
                Form(LoginForm {
                    username: "Nobody".to_string(),
                    password: "wrong".to_string(),
                    next: "/".to_string(),
                    remember: None,
                }),
            )
            .await;
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "user attempt {i}");
        }
        let fresh_ip: SocketAddr = "203.0.113.9:12345".parse().unwrap();
        let blocked_user = login_submit(
            State(state.clone()),
            HeaderMap::new(),
            Some(Extension(ConnectInfo(fresh_ip))),
            Form(LoginForm {
                username: "nobody".to_string(),
                password: "wrong".to_string(),
                next: "/".to_string(),
                remember: None,
            }),
        )
        .await;
        assert_eq!(blocked_user.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn cleanup_expired_sessions_removes_only_expired_rows() {
        let state = test_state_with_users().await;
        sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at)
             VALUES ('expired-1', 1, 'c1', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-10 seconds')),
                    ('active-1',  1, 'c2', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+10 minutes'))",
        )
        .execute(&state.pool)
        .await
        .expect("seed sessions");

        let removed = cleanup_expired_sessions(&state.pool)
            .await
            .expect("cleanup sessions");
        assert_eq!(removed, 1);

        let remaining: Vec<String> = sqlx::query_scalar("SELECT token_hash FROM sessions")
            .fetch_all(&state.pool)
            .await
            .expect("fetch remaining");
        assert_eq!(remaining, vec!["active-1".to_string()]);
    }

    #[test]
    fn client_ip_respects_trust_proxy_and_validates_headers() {
        use axum::http::HeaderValue;
        let peer = Extension(ConnectInfo("127.0.0.1:4000".parse::<SocketAddr>().unwrap()));

        let mut headers = HeaderMap::new();
        headers.insert("cf-connecting-ip", HeaderValue::from_static("198.51.100.7"));
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("203.0.113.5, 10.0.0.1"),
        );

        // При trust_proxy = false прокси-заголовки полностью игнорируются.
        assert_eq!(client_ip(&headers, Some(&peer), false), "127.0.0.1");
        assert_eq!(client_ip(&headers, None, false), "unknown");

        // При trust_proxy = true приоритет у валидного CF-Connecting-IP.
        assert_eq!(client_ip(&headers, Some(&peer), true), "198.51.100.7");

        // Мусор в CF-Connecting-IP отбрасывается -> берётся первый валидный IP из X-Forwarded-For.
        headers.insert("cf-connecting-ip", HeaderValue::from_static("not-an-ip"));
        assert_eq!(client_ip(&headers, Some(&peer), true), "203.0.113.5");

        // Мусор в обоих заголовках -> откат на ConnectInfo.
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("garbage, 1.2.3.4"),
        );
        assert_eq!(client_ip(&headers, Some(&peer), true), "127.0.0.1");
        assert_eq!(client_ip(&headers, None, true), "unknown");

        // Валидный IPv6 тоже поддерживается.
        headers.insert(
            "cf-connecting-ip",
            HeaderValue::from_static(" 2001:db8::1 "),
        );
        assert_eq!(client_ip(&headers, Some(&peer), true), "2001:db8::1");
    }

    #[tokio::test]
    async fn account_password_change_validates_old_updates_hash_and_rotates_sessions() {
        let state = test_state_with_users().await;
        let (old_tok1, csrf) = create_session(&state.pool, 1, USER_SESSION_TTL_SECS)
            .await
            .expect("create s1");
        let (old_tok2, _) = create_session(&state.pool, 1, USER_SESSION_TTL_SECS)
            .await
            .expect("create s2");
        let (other_tok, _) = create_session(&state.pool, 2, STAFF_SESSION_TTL_SECS)
            .await
            .expect("create other user session");

        let user = AuthUser {
            id: 1,
            username: "reader".to_string(),
            display_name: String::new(),
            bio: String::new(),
            role: "user".to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: csrf.clone(),
            unread_notifications: 0,
        };

        // Без CSRF -> 403.
        let no_csrf = change_password_submit(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            Form(ChangePasswordForm {
                _csrf: String::new(),
                current_password: "secret123".to_string(),
                new_password: "newpassword".to_string(),
                confirm_password: "newpassword".to_string(),
            }),
        )
        .await;
        assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

        // Неверный текущий пароль -> 400, хэш и сессии не меняются.
        let wrong = change_password_submit(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            Form(ChangePasswordForm {
                _csrf: csrf.clone(),
                current_password: "badpassword".to_string(),
                new_password: "newpassword".to_string(),
                confirm_password: "newpassword".to_string(),
            }),
        )
        .await;
        assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
        assert_eq!(count_active_user_sessions(&state.pool, 1).await, 2);

        // Верный текущий пароль -> обновляет хэш, удаляет все старые сессии и выпускает новую.
        let ok_res = change_password_submit(
            State(state.clone()),
            OptionalUser(Some(user)),
            Form(ChangePasswordForm {
                _csrf: csrf,
                current_password: "secret123".to_string(),
                new_password: "newpassword".to_string(),
                confirm_password: "newpassword".to_string(),
            }),
        )
        .await;
        assert_eq!(ok_res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            ok_res
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok()),
            Some("/account?ok=password")
        );
        let set_cookie = ok_res
            .headers()
            .get(set_cookie_header_name())
            .expect("new session cookie")
            .to_str()
            .unwrap();
        assert!(!set_cookie.contains("Max-Age="));

        let stored_hash: String =
            sqlx::query_scalar("SELECT password_hash FROM users WHERE id = 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert!(verify_password("newpassword", &stored_hash));
        assert!(!verify_password("secret123", &stored_hash));

        let user1_hashes: Vec<String> =
            sqlx::query_scalar("SELECT token_hash FROM sessions WHERE user_id = 1")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(user1_hashes.len(), 1);
        assert!(!user1_hashes.contains(&crate::auth::hash_token(&old_tok1)));
        assert!(!user1_hashes.contains(&crate::auth::hash_token(&old_tok2)));

        let user2_hashes: Vec<String> =
            sqlx::query_scalar("SELECT token_hash FROM sessions WHERE user_id = 2")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(user2_hashes, vec![crate::auth::hash_token(&other_tok)]);
    }

    #[tokio::test]
    async fn account_logout_all_checks_csrf_and_clears_only_own_sessions() {
        let state = test_state_with_users().await;
        let (_, csrf) = create_session(&state.pool, 1, USER_SESSION_TTL_SECS)
            .await
            .unwrap();
        let _ = create_session(&state.pool, 1, USER_SESSION_TTL_SECS)
            .await
            .unwrap();
        let _ = create_session(&state.pool, 2, STAFF_SESSION_TTL_SECS)
            .await
            .unwrap();

        let user = AuthUser {
            id: 1,
            username: "reader".to_string(),
            display_name: String::new(),
            bio: String::new(),
            role: "user".to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: csrf.clone(),
            unread_notifications: 0,
        };

        let no_csrf = logout_all_submit(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            Form(LogoutForm {
                _csrf: String::new(),
            }),
        )
        .await;
        assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
        assert_eq!(count_active_user_sessions(&state.pool, 1).await, 2);

        let res = logout_all_submit(
            State(state.clone()),
            OptionalUser(Some(user)),
            Form(LogoutForm { _csrf: csrf }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").and_then(|v| v.to_str().ok()),
            Some("/login")
        );
        let clear_cookie = res
            .headers()
            .get(set_cookie_header_name())
            .expect("clear cookie")
            .to_str()
            .unwrap();
        assert!(clear_cookie.contains("Max-Age=0"));

        assert_eq!(count_active_user_sessions(&state.pool, 1).await, 0);
        assert_eq!(count_active_user_sessions(&state.pool, 2).await, 1);
    }
}
