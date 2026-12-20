use std::net::{IpAddr, SocketAddr};

use askama::Template;
use axum::extract::{ConnectInfo, Extension, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::auth::{
    build_clear_cookie, build_session_cookie, create_session, delete_session_by_headers,
    dummy_password_hash, hash_password, safe_next_path, session_policy, set_cookie_header_name,
    verify_csrf_token, verify_password, NavContext, OptionalUser,
};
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
    username_val: String,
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
    let mode = if q.tab == "register" || total_users == 0 {
        "register"
    } else {
        "login"
    };
    HtmlTemplate(LoginTemplate {
        nav: NavContext::new("auth", None),
        mode,
        next: safe_next_path(&q.next).to_string(),
        error: String::new(),
        username_val: String::new(),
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
    let row = sqlx::query_as::<_, (i64, String, String, Option<String>)>(
        "SELECT id, password_hash, role, banned_at FROM users WHERE LOWER(username) = LOWER(?)",
    )
    .bind(&username)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some((user_id, password_hash, role, banned_at)) = row else {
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
    pub next: String,
}

pub async fn register_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    ext: Option<Extension<ConnectInfo<SocketAddr>>>,
    Form(form): Form<RegisterForm>,
) -> Response {
    let username = form.username.trim().to_string();
    let next = safe_next_path(&form.next).to_string();
    let ip = client_ip(&headers, ext.as_ref(), state.trust_proxy);
    if !state.rate_limiter.allow_register(&ip) {
        return render_auth_status(
            &state,
            StatusCode::TOO_MANY_REQUESTS,
            "register",
            &next,
            &username,
            "Слишком много попыток, попробуйте через несколько минут",
        )
        .await;
    }

    if username.chars().count() < 2 || username.chars().count() > 32 {
        return render_auth_error(
            &state,
            "register",
            &next,
            &username,
            "Имя пользователя должно быть от 2 до 32 символов",
        )
        .await;
    }
    if form.password.chars().count() < 6 {
        return render_auth_error(
            &state,
            "register",
            &next,
            &username,
            "Пароль должен быть не короче 6 символов",
        )
        .await;
    }

    let password = form.password;
    let password_hash = match tokio::task::spawn_blocking(move || hash_password(&password)).await {
        Ok(Ok(h)) => h,
        Ok(Err(err)) => return render_auth_error(&state, "register", &next, &username, &err).await,
        Err(_) => {
            return render_auth_error(
                &state,
                "register",
                &next,
                &username,
                "Ошибка хеширования пароля",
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
        return render_auth_error(
            &state,
            "register",
            &next,
            &username,
            "Пользователь с таким именем уже существует",
        )
        .await;
    }

    // Первый зарегистрированный аккаунт автоматически становится администратором.
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await
        .unwrap_or(0);
    let role = if total == 0 { "admin" } else { "user" };

    let user_id: Result<i64, _> = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, role) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(&username)
    .bind(&password_hash)
    .bind(role)
    .fetch_one(&mut *tx)
    .await;

    let Ok(user_id) = user_id else {
        let _ = tx.rollback().await;
        return render_auth_error(
            &state,
            "register",
            &next,
            &username,
            "Не удалось создать пользователя",
        )
        .await;
    };
    if tx.commit().await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Ошибка фиксации БД").into_response();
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
    let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    (
        status,
        HtmlTemplate(LoginTemplate {
            nav: NavContext::new("auth", None),
            mode,
            next: next.to_string(),
            error: error.to_string(),
            username_val: username.to_string(),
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
                "INSERT INTO users (id, username, password_hash, role) VALUES (?, ?, ?, ?)",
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
            rate_limiter: crate::auth::AuthRateLimiter::default(),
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
}
