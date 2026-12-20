use askama::Template;
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use crate::auth::{verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::db::{get_setting, set_setting};
use crate::markdown::render_markdown;
use crate::routes::admin::url_encode;
use crate::routes::{AppState, HtmlTemplate};

const MAX_ABOUT_CHARS: usize = 2000;
const MAX_TITLE_CHARS: usize = 140;
const MAX_BODY_CHARS: usize = 2000;
const MAX_PREVIEW_CHARS: usize = 8000;

fn require_admin(user: &Option<AuthUser>) -> Result<&AuthUser, Response> {
    match user.as_ref() {
        None => Err(Redirect::to("/login?next=/admin").into_response()),
        Some(u) if u.is_admin() => Ok(u),
        Some(_) => Err((StatusCode::FORBIDDEN, "Доступ только для администратора").into_response()),
    }
}

#[derive(Deserialize, Default)]
pub struct NewsQuery {
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, FromRow)]
pub struct AnnouncementRow {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub active: bool,
    pub created_at: String,
    #[sqlx(default)]
    pub author_name: Option<String>,
}

impl AnnouncementRow {
    pub fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "banner" => "Плашка",
            "changelog" => "Обновление",
            _ => "Анонс",
        }
    }

    pub fn created_short(&self) -> String {
        if self.created_at.len() >= 10 {
            self.created_at[0..10].to_string()
        } else {
            self.created_at.clone()
        }
    }

    pub fn author_label(&self) -> &str {
        self.author_name.as_deref().unwrap_or("Команда")
    }

    pub fn body_html(&self) -> String {
        render_markdown(&self.body)
    }
}

#[derive(Template)]
#[template(path = "news.html")]
struct NewsTemplate {
    nav: NavContext,
    active_kind: &'static str,
    about_text: String,
    about_html: String,
    items: Vec<AnnouncementRow>,
}

/// GET /news
pub async fn news_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<NewsQuery>,
) -> Response {
    let active_kind = match q.kind.trim().to_ascii_lowercase().as_str() {
        "announcement" => "announcement",
        "changelog" => "changelog",
        _ => "all",
    };
    let about_text = get_setting(&state.pool, "site_about", "").await;
    let about_html = render_markdown(&about_text);
    let items = if active_kind == "all" {
        sqlx::query_as::<_, AnnouncementRow>(
            "SELECT a.id, a.kind, a.title, a.body, a.pinned, a.active, a.created_at,
                    u.username AS author_name
             FROM site_announcements a
             LEFT JOIN users u ON u.id = a.author_id
             WHERE a.active = 1 AND a.kind IN ('announcement', 'changelog')
             ORDER BY a.pinned DESC, a.created_at DESC, a.id DESC
             LIMIT 100",
        )
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
    } else {
        sqlx::query_as::<_, AnnouncementRow>(
            "SELECT a.id, a.kind, a.title, a.body, a.pinned, a.active, a.created_at,
                    u.username AS author_name
             FROM site_announcements a
             LEFT JOIN users u ON u.id = a.author_id
             WHERE a.active = 1 AND a.kind = ?
             ORDER BY a.pinned DESC, a.created_at DESC, a.id DESC
             LIMIT 100",
        )
        .bind(active_kind)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
    };

    HtmlTemplate(NewsTemplate {
        nav: NavContext::new("news", user.as_ref()).with_state(&state),
        active_kind,
        about_text,
        about_html,
        items,
    })
    .into_response()
}

#[derive(Deserialize)]
pub struct AboutForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub site_about: String,
}

#[derive(Deserialize)]
pub struct CreateAnnouncementForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub pinned: Option<String>,
    #[serde(default)]
    pub action: String,
}

#[derive(Deserialize)]
pub struct UpdateAnnouncementForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub pinned: Option<String>,
}

#[derive(Deserialize)]
pub struct MarkdownPreviewRequest {
    #[serde(default)]
    pub text: String,
}

#[derive(Serialize)]
pub struct MarkdownPreviewResponse {
    pub html: String,
}

#[derive(Deserialize)]
pub struct CsrfForm {
    #[serde(default)]
    pub _csrf: String,
}

fn redirect_admin_err(msg: &str) -> Response {
    Redirect::to(&format!("/admin?tab=news&err={}", url_encode(msg))).into_response()
}

/// POST /admin/settings/about
pub async fn update_about_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<AboutForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let cleaned = form.site_about.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > MAX_ABOUT_CHARS {
        return redirect_admin_err("Блок «О сайте» не должен быть длиннее 2000 символов");
    }
    if let Err(err) = set_setting(&state.pool, "site_about", trimmed).await {
        tracing::error!("Не удалось обновить site_about: {err}");
        return redirect_admin_err(&format!("Не удалось сохранить описание сайта: {err}"));
    }
    Redirect::to("/admin?tab=news&ok=about").into_response()
}

/// POST /admin/announcements
pub async fn create_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CreateAnnouncementForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let kind = match form.kind.trim().to_ascii_lowercase().as_str() {
        "banner" => "banner",
        "changelog" => "changelog",
        _ => "announcement",
    };
    let title = form.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return redirect_admin_err("Заголовок должен быть от 1 до 140 символов");
    }
    let body_norm = form.body.replace("\r\n", "\n").replace('\r', "\n");
    let body = body_norm.trim();
    if body.chars().count() > MAX_BODY_CHARS {
        return redirect_admin_err("Текст не должен быть длиннее 2000 символов");
    }
    let pinned = if form.pinned.is_some() { 1i64 } else { 0i64 };
    let is_draft = form.action.trim().eq_ignore_ascii_case("draft");
    let active = if is_draft { 0i64 } else { 1i64 };

    if let Err(err) = sqlx::query(
        "INSERT INTO site_announcements (kind, title, body, pinned, active, author_id)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(pinned)
    .bind(active)
    .bind(admin.id)
    .execute(&state.pool)
    .await
    {
        tracing::error!("Не удалось создать анонс: {err}");
        return redirect_admin_err(&format!("Не удалось создать запись: {err}"));
    }
    state.refresh_banner().await;
    if is_draft {
        Redirect::to("/admin?tab=news&ok=draft").into_response()
    } else {
        Redirect::to("/admin?tab=news&ok=announcement").into_response()
    }
}

/// POST /admin/announcements/{id}/update
pub async fn update_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<UpdateAnnouncementForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let kind = match form.kind.trim().to_ascii_lowercase().as_str() {
        "banner" => "banner",
        "changelog" => "changelog",
        _ => "announcement",
    };
    let title = form.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return redirect_admin_err("Заголовок должен быть от 1 до 140 символов");
    }
    let body_norm = form.body.replace("\r\n", "\n").replace('\r', "\n");
    let body = body_norm.trim();
    if body.chars().count() > MAX_BODY_CHARS {
        return redirect_admin_err("Текст не должен быть длиннее 2000 символов");
    }
    let pinned = if form.pinned.is_some() { 1i64 } else { 0i64 };

    match sqlx::query(
        "UPDATE site_announcements SET kind = ?, title = ?, body = ?, pinned = ? WHERE id = ?",
    )
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(pinned)
    .bind(id)
    .execute(&state.pool)
    .await
    {
        Ok(res) if res.rows_affected() == 0 => {
            return redirect_admin_err("Запись не найдена");
        }
        Ok(_) => {}
        Err(err) => {
            tracing::error!("Не удалось обновить анонс #{id}: {err}");
            return redirect_admin_err(&format!("Не удалось обновить запись: {err}"));
        }
    }
    state.refresh_banner().await;
    Redirect::to("/admin?tab=news&ok=announcement_updated").into_response()
}

/// POST /admin/markdown-preview
pub async fn markdown_preview(
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Json(req): Json<MarkdownPreviewRequest>,
) -> Response {
    let admin = match user.as_ref() {
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "Требуется вход" })),
            )
                .into_response()
        }
        Some(u) if u.is_admin() => u,
        Some(_) => {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "Доступ только для администратора" })),
            )
                .into_response()
        }
    };
    let csrf = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !verify_csrf_token(admin, csrf) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Неверный CSRF-токен" })),
        )
            .into_response();
    }
    if req.text.chars().count() > MAX_PREVIEW_CHARS {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Текст слишком длинный для предпросмотра" })),
        )
            .into_response();
    }
    Json(MarkdownPreviewResponse {
        html: render_markdown(&req.text),
    })
    .into_response()
}

/// POST /admin/announcements/{id}/toggle
pub async fn toggle_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query(
        "UPDATE site_announcements SET active = CASE WHEN active = 1 THEN 0 ELSE 1 END WHERE id = ?",
    )
    .bind(id)
    .execute(&state.pool)
    .await;
    state.refresh_banner().await;
    Redirect::to("/admin?tab=news&ok=status").into_response()
}

/// POST /admin/announcements/{id}/delete
pub async fn delete_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query("DELETE FROM site_announcements WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await;
    state.refresh_banner().await;
    Redirect::to("/admin?tab=news&ok=deleted").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    async fn test_state_and_admin() -> (AppState, AuthUser) {
        let pool = crate::db::init_pool("sqlite::memory:").await.expect("db");
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('admin_news', 'hash', 'admin') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("admin");
        let state = AppState {
            pool,
            media_dir: std::env::temp_dir().join("mrv-news-test-unused"),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: String::new(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: std::sync::Arc::new(std::sync::RwLock::new(None)),
            forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        };
        let admin = AuthUser {
            id,
            username: "admin_news".to_string(),
            display_name: "admin_news".to_string(),
            bio: String::new(),
            role: "admin".to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: None,
            csrf_token: "csrf-news-token".to_string(),
            unread_notifications: 0,
        };
        (state, admin)
    }

    #[tokio::test]
    async fn create_draft_update_and_preview_work() {
        let (state, admin) = test_state_and_admin().await;

        let resp = create_announcement(
            State(state.clone()),
            OptionalUser(Some(admin.clone())),
            Form(CreateAnnouncementForm {
                _csrf: admin.csrf_token.clone(),
                kind: "changelog".to_string(),
                title: "Черновик релиза".to_string(),
                body: "**Привет**".to_string(),
                pinned: Some("1".to_string()),
                action: "draft".to_string(),
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            resp.headers().get("location").and_then(|v| v.to_str().ok()),
            Some("/admin?tab=news&ok=draft")
        );

        let row: (i64, String, String, bool, bool) = sqlx::query_as(
            "SELECT id, kind, title, pinned, active FROM site_announcements LIMIT 1",
        )
        .fetch_one(&state.pool)
        .await
        .expect("row");
        assert_eq!(row.1, "changelog");
        assert_eq!(row.2, "Черновик релиза");
        assert!(row.3);
        assert!(!row.4);

        let upd = update_announcement(
            State(state.clone()),
            OptionalUser(Some(admin.clone())),
            Path(row.0),
            Form(UpdateAnnouncementForm {
                _csrf: admin.csrf_token.clone(),
                kind: "banner".to_string(),
                title: "Обновлённый заголовок".to_string(),
                body: "- пункт".to_string(),
                pinned: None,
            }),
        )
        .await;
        assert_eq!(upd.status(), StatusCode::SEE_OTHER);
        let updated: (String, String, bool) =
            sqlx::query_as("SELECT kind, title, pinned FROM site_announcements WHERE id = ?")
                .bind(row.0)
                .fetch_one(&state.pool)
                .await
                .expect("updated");
        assert_eq!(updated.0, "banner");
        assert_eq!(updated.1, "Обновлённый заголовок");
        assert!(!updated.2);

        let mut headers = HeaderMap::new();
        headers.insert("x-csrf-token", HeaderValue::from_static("csrf-news-token"));
        let pv = markdown_preview(
            OptionalUser(Some(admin)),
            headers,
            Json(MarkdownPreviewRequest {
                text: "**Жирный** <script>x</script>".to_string(),
            }),
        )
        .await;
        assert_eq!(pv.status(), StatusCode::OK);
        let body = axum::body::to_bytes(pv.into_body(), 4096)
            .await
            .expect("body");
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("json");
        let html = parsed["html"].as_str().unwrap_or("");
        assert!(html.contains("<strong>Жирный</strong>"));
        assert!(!html.contains("<script>"));
    }

    #[tokio::test]
    async fn markdown_preview_requires_admin_and_csrf() {
        let (_state, mut user) = test_state_and_admin().await;
        user.role = "user".to_string();
        let pv_forbidden = markdown_preview(
            OptionalUser(Some(user)),
            HeaderMap::new(),
            Json(MarkdownPreviewRequest {
                text: "test".to_string(),
            }),
        )
        .await;
        assert_eq!(pv_forbidden.status(), StatusCode::FORBIDDEN);

        let (_state, admin) = test_state_and_admin().await;
        let pv_csrf = markdown_preview(
            OptionalUser(Some(admin)),
            HeaderMap::new(),
            Json(MarkdownPreviewRequest {
                text: "test".to_string(),
            }),
        )
        .await;
        assert_eq!(pv_csrf.status(), StatusCode::FORBIDDEN);
    }
}
