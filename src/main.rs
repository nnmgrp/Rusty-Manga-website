mod cli;
mod config;
mod db;
mod media;
mod models;
mod routes;

use std::env;
use std::fs;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::routes::AppState;

const MAX_UPLOAD_BYTES: usize = 256 * 1024 * 1024; // 256 МБ под крупные CBZ-главы

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("manga_site=info,tower_http=info")),
        )
        .init();

    let cfg = Config::from_env();
    fs::create_dir_all(&cfg.media_dir)?;
    let pool = db::init_pool(&cfg.database_url).await?;

    // CLI-режим: `cargo run -- import <slug> <num> <folder> [title]`
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("import") {
        return cli::run_import(&pool, &cfg.media_dir, &args[1..]).await;
    }

    if !cfg.mrv_dist_dir.join("embed.js").is_file() {
        tracing::warn!(
            "Не найден {}/embed.js — укажите MRV_DIST_DIR на собранный dist/ читалки",
            cfg.mrv_dist_dir.display()
        );
    }

    let state = AppState {
        pool,
        media_dir: cfg.media_dir.clone(),
    };

    let upload_routes = Router::new()
        .route("/admin/series", post(routes::admin::create_series))
        .route("/admin/chapters", post(routes::admin::upload_chapter))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES));

    let app = Router::new()
        .route("/", get(routes::pages::catalog))
        .route("/manga/{slug}", get(routes::pages::series_detail))
        .route("/read/{chapter_id}", get(routes::pages::read_chapter))
        .route(
            "/api/chapters/{id}/manifest.json",
            get(routes::reader_api::chapter_manifest),
        )
        .route(
            "/api/series/{slug}/chapters.json",
            get(routes::reader_api::series_chapters),
        )
        .route("/admin", get(routes::admin::admin_page))
        .route(
            "/admin/chapters/{id}/toggle-status",
            post(routes::admin::toggle_chapter_status),
        )
        .route(
            "/admin/chapters/{id}/delete",
            post(routes::admin::delete_chapter),
        )
        .route(
            "/admin/series/{id}/delete",
            post(routes::admin::delete_series),
        )
        .merge(upload_routes)
        .nest_service("/static/mrv", ServeDir::new(&cfg.mrv_dist_dir))
        .nest_service("/static", ServeDir::new("static"))
        .nest_service("/media", ServeDir::new(&cfg.media_dir))
        .with_state(state)
        .layer(middleware::from_fn(mrv_cache_headers))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!("manga-site запущен: http://{}/", cfg.bind);
    tracing::info!("  Каталог:  http://{}/", cfg.bind);
    tracing::info!("  Админка:  http://{}/admin", cfg.bind);
    tracing::info!("  MRV dist: {}", cfg.mrv_dist_dir.display());
    axum::serve(listener, app).await?;
    Ok(())
}

async fn mrv_cache_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if res.status().is_success() && path.starts_with("/static/mrv/") {
        let val = if path.ends_with("/embed.js") || path.ends_with("/index.html") {
            "no-cache"
        } else if path.ends_with(".wasm") || path.ends_with(".js") {
            "public, max-age=31536000, immutable"
        } else {
            return res;
        };
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(val));
    }
    res
}
