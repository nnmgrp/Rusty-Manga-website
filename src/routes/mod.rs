pub mod admin;
pub mod auth_routes;
pub mod comments;
pub mod forum;
pub mod moderation;
pub mod news;
pub mod pages;
pub mod profile;
pub mod reader_api;
pub mod user_api;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use sqlx::{FromRow, SqlitePool};

use crate::auth::AuthRateLimiter;

#[derive(Debug, Clone, FromRow)]
pub struct SiteBanner {
    pub id: i64,
    pub title: String,
    pub body: String,
}

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub media_dir: PathBuf,
    pub cookie_secure: bool,
    pub trust_proxy: bool,
    pub public_base_url: String,
    pub rate_limiter: AuthRateLimiter,
    pub banner: Arc<RwLock<Option<SiteBanner>>>,
    pub forum_enabled: Arc<AtomicBool>,
}

impl AppState {
    pub fn active_banner(&self) -> Option<SiteBanner> {
        self.banner.read().ok().and_then(|g| g.clone())
    }

    pub fn is_forum_enabled(&self) -> bool {
        self.forum_enabled.load(Ordering::Relaxed)
    }

    pub async fn refresh_forum_enabled(&self) {
        let val = crate::db::get_setting(&self.pool, "forum_enabled", "1").await;
        let enabled = !matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        );
        self.forum_enabled.store(enabled, Ordering::Relaxed);
    }

    pub async fn refresh_banner(&self) {
        let latest = sqlx::query_as::<_, SiteBanner>(
            "SELECT id, title, body
             FROM site_announcements
             WHERE kind = 'banner' AND active = 1
             ORDER BY pinned DESC, created_at DESC, id DESC
             LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        if let Ok(mut guard) = self.banner.write() {
            *guard = latest;
        }
    }
}

pub struct HtmlTemplate<T>(pub T);

impl<T: Template> IntoResponse for HtmlTemplate<T> {
    fn into_response(self) -> Response {
        match self.0.render() {
            Ok(html) => Html(html).into_response(),
            Err(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка рендера шаблона: {err}"),
            )
                .into_response(),
        }
    }
}
