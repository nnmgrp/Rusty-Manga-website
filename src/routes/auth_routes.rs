use askama::Template;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::auth::{
    build_clear_cookie, build_session_cookie, create_session, delete_session_by_headers,
    hash_password, safe_next_path, set_cookie_header_name, verify_csrf_token, verify_password,
    NavContext, OptionalUser,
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
}

pub async fn login_submit(State(state): State<AppState>, Form(form): Form<LoginForm>) -> Response {
    let username = form.username.trim().to_string();
    let next = safe_next_path(&form.next).to_string();
    let row = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT id, password_hash, banned_at FROM users WHERE LOWER(username) = LOWER(?)",
    )
    .bind(&username)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some((user_id, password_hash, banned_at)) = row else {
        return render_auth_error(
            &state,
            "login",
            &next,
            &username,
            "Неверный логин или пароль",
        )
        .await;
    };
    if banned_at.is_some() {
        return render_auth_error(&state, "login", &next, &username, "Аккаунт заблокирован").await;
    }
    if !verify_password(&form.password, &password_hash) {
        return render_auth_error(
            &state,
            "login",
            &next,
            &username,
            "Неверный логин или пароль",
        )
        .await;
    }

    let Ok((raw_token, _)) = create_session(&state.pool, user_id).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось создать сессию",
        )
            .into_response();
    };
    let mut res = Redirect::to(&next).into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_session_cookie(&raw_token, state.cookie_secure),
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
    Form(form): Form<RegisterForm>,
) -> Response {
    let username = form.username.trim().to_string();
    let next = safe_next_path(&form.next).to_string();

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

    let password_hash = match hash_password(&form.password) {
        Ok(h) => h,
        Err(err) => return render_auth_error(&state, "register", &next, &username, &err).await,
    };

    let Ok(mut tx) = state.pool.begin().await else {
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

    let Ok((raw_token, _)) = create_session(&state.pool, user_id).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось создать сессию",
        )
            .into_response();
    };
    let mut res = Redirect::to(&next).into_response();
    res.headers_mut().insert(
        set_cookie_header_name(),
        build_session_cookie(&raw_token, state.cookie_secure),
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
    let total_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    (
        StatusCode::BAD_REQUEST,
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
