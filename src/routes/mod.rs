pub mod admin;
pub mod auth_routes;
pub mod comments;
pub mod forum;
pub mod moderation;
pub mod news;
pub mod pages;
pub mod profile;
pub mod reader_api;
pub mod teams;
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
    pub forum_threaded_replies: Arc<AtomicBool>,
    pub teams_enabled: Arc<AtomicBool>,
}

fn parse_flag_bool(val: &str) -> bool {
    !matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no" | ""
    )
}

impl AppState {
    pub fn active_banner(&self) -> Option<SiteBanner> {
        self.banner.read().ok().and_then(|g| g.clone())
    }

    pub fn is_forum_enabled(&self) -> bool {
        self.forum_enabled.load(Ordering::Relaxed)
    }

    pub fn is_forum_threaded_replies(&self) -> bool {
        self.forum_threaded_replies.load(Ordering::Relaxed)
    }

    pub fn is_teams_enabled(&self) -> bool {
        self.teams_enabled.load(Ordering::Relaxed)
    }

    pub async fn refresh_feature_flags(&self) {
        let forum = crate::db::get_setting(&self.pool, "forum_enabled", "1").await;
        let threaded = crate::db::get_setting(&self.pool, "forum_threaded_replies", "0").await;
        let teams = crate::db::get_setting(&self.pool, "teams_enabled", "0").await;
        self.forum_enabled
            .store(parse_flag_bool(&forum), Ordering::Relaxed);
        self.forum_threaded_replies
            .store(parse_flag_bool(&threaded), Ordering::Relaxed);
        self.teams_enabled
            .store(parse_flag_bool(&teams), Ordering::Relaxed);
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
