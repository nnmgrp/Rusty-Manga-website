pub mod admin;
pub mod auth_routes;
pub mod comments;
pub mod moderation;
pub mod pages;
pub mod profile;
pub mod reader_api;
pub mod user_api;

use std::path::PathBuf;

use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use sqlx::SqlitePool;

use crate::auth::AuthRateLimiter;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub media_dir: PathBuf,
    pub cookie_secure: bool,
    pub trust_proxy: bool,
    pub public_base_url: String,
    pub rate_limiter: AuthRateLimiter,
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
