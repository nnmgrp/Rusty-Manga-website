use askama::Template;
use axum::extract::{Form, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::db::{get_setting, set_setting};
use crate::markdown::render_markdown;
use crate::routes::admin::url_encode;
use crate::routes::{AppState, HtmlTemplate};

const MAX_ABOUT_CHARS: usize = 2000;
const MAX_TITLE_CHARS: usize = 140;
const MAX_BODY_CHARS: usize = 2000;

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

    if let Err(err) = sqlx::query(
        "INSERT INTO site_announcements (kind, title, body, pinned, active, author_id)
         VALUES (?, ?, ?, ?, 1, ?)",
    )
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(pinned)
    .bind(admin.id)
    .execute(&state.pool)
    .await
    {
        tracing::error!("Не удалось создать анонс: {err}");
        return redirect_admin_err(&format!("Не удалось создать запись: {err}"));
    }
    state.refresh_banner().await;
    Redirect::to("/admin?tab=news&ok=announcement").into_response()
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
