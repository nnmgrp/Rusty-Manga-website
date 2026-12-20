mod auth;
mod cli;
mod config;
mod db;
mod logging;
mod markdown;
mod media;
mod models;
mod routes;
mod thumbs;

use std::env;
use std::fs;
use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::Router;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::routes::AppState;

const MAX_UPLOAD_BYTES: usize = 256 * 1024 * 1024; // 256 МБ под крупные CBZ-главы
const MAX_JSON_BYTES: usize = 64 * 1024; // 64 КБ на JSON-запросы комментариев

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Config::from_env();
    let log_path = logging::init_logging(&cfg.log_dir)?;
    tracing::info!("Лог-файл: {}", log_path.display());

    fs::create_dir_all(&cfg.media_dir)?;
    let pool = db::init_pool(&cfg.database_url).await?;

    // CLI-режимы:
    //   cargo run -- import <slug> <num> <folder> [title]
    //   cargo run -- set-role <username> <user|mod|admin>
    //   cargo run -- reset-password <username> [new_password]
    //   cargo run -- rebuild-thumbs [--force]
    //   cargo run -- backup [output_path]
    //   cargo run -- check-media [--prune]
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("import") => return cli::run_import(&pool, &cfg.media_dir, &args[1..]).await,
        Some("set-role") => {
            cli::run_set_role(&pool, &args[1..]).await?;
            return Ok(());
        }
        Some("reset-password") => {
            cli::run_reset_password(&pool, &args[1..]).await?;
            return Ok(());
        }
        Some("rebuild-thumbs") => {
            return cli::run_rebuild_thumbs(&pool, &cfg.media_dir, &args[1..]).await;
        }
        Some("backup") => return cli::run_backup(&pool, &args[1..]).await,
        Some("check-media") => {
            return cli::run_check_media(&pool, &cfg.media_dir, &args[1..]).await
        }
        _ => {}
    }

    if !cfg.mrv_dist_dir.join("embed.js").is_file() {
        tracing::warn!(
            "Не найден {}/embed.js — укажите MRV_DIST_DIR на собранный dist/ читалки",
            cfg.mrv_dist_dir.display()
        );
    }

    if !is_loopback_bind(&cfg.bind) && !cfg.cookie_secure {
        tracing::warn!(
            "ВНИМАНИЕ: сервер слушает не-loopback адрес '{}' с COOKIE_SECURE=false — \
             для выкладки в сеть за HTTPS включите COOKIE_SECURE=true",
            cfg.bind
        );
    }

    match auth::cleanup_expired_sessions(&pool).await {
        Ok(removed) if removed > 0 => {
            tracing::info!("При старте очищено просроченных сессий: {removed}");
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!("Не удалось очистить просроченные сессии при старте: {err}");
        }
    }

    let cleanup_pool = pool.clone();
    let cleanup_media = cfg.media_dir.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            match auth::cleanup_expired_sessions(&cleanup_pool).await {
                Ok(removed) if removed > 0 => {
                    tracing::info!("Очищено просроченных сессий: {removed}");
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!("Не удалось очистить просроченные сессии: {err}");
                }
            }
            let orphan_removed =
                routes::forum::cleanup_orphan_forum_uploads(&cleanup_pool, &cleanup_media).await;
            if orphan_removed > 0 {
                tracing::info!("Очищено неприкреплённых загрузок форума: {orphan_removed}");
            }
        }
    });

    let state = AppState {
        pool,
        media_dir: cfg.media_dir.clone(),
        cookie_secure: cfg.cookie_secure,
        trust_proxy: cfg.trust_proxy,
        public_base_url: cfg.public_base_url.clone(),
        rate_limiter: auth::AuthRateLimiter::default(),
        banner: std::sync::Arc::default(),
        forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    state.refresh_banner().await;
    state.refresh_feature_flags().await;

    let upload_routes = Router::new()
        .route("/admin/series", post(routes::admin::create_series))
        .route(
            "/admin/series/{id}/edit",
            post(routes::admin::edit_series_submit),
        )
        .route("/admin/chapters", post(routes::admin::upload_chapter))
        .route(
            "/manga/{slug}/chapters",
            post(routes::admin::upload_chapter_for_series),
        )
        .route(
            "/team/{slug}/series/create",
            post(routes::teams::create_team_series),
        )
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES));

    let avatar_upload_routes = Router::new()
        .route(
            "/account/avatar",
            post(routes::profile::upload_avatar_submit),
        )
        .layer(DefaultBodyLimit::max(28 * 1024 * 1024));

    let forum_upload_routes = Router::new()
        .route("/forum/uploads", post(routes::forum::upload_forum_image))
        .route("/forum/topics", post(routes::forum::create_topic))
        .route("/forum/t/{id}/reply", post(routes::forum::reply_topic))
        .route(
            "/team/{slug}/avatar",
            post(routes::teams::upload_team_avatar),
        )
        .route(
            "/team/{slug}/banner",
            post(routes::teams::upload_team_banner),
        )
        .layer(DefaultBodyLimit::max(28 * 1024 * 1024));

    let comments_routes = Router::new()
        .route(
            "/api/comments",
            get(routes::comments::list_comments).post(routes::comments::create_comment),
        )
        .route(
            "/api/comments/{id}",
            delete(routes::comments::delete_comment),
        )
        .route(
            "/api/comments/{id}/like",
            put(routes::comments::toggle_like),
        )
        .route("/api/comments/{id}/pin", put(routes::comments::toggle_pin))
        .route(
            "/api/comments/{id}/hide",
            put(routes::comments::hide_comment),
        )
        .route(
            "/api/comments/{id}/restore",
            put(routes::comments::restore_comment),
        )
        .route(
            "/api/comments/{id}/report",
            post(routes::comments::report_comment),
        )
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES));

    let cookie_secure = cfg.cookie_secure;
    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/", get(routes::pages::catalog))
        .route("/robots.txt", get(routes::pages::robots_txt))
        .route("/feed.xml", get(routes::pages::atom_feed))
        .route("/manga/{slug}", get(routes::pages::series_detail))
        .route("/read/{chapter_id}", get(routes::pages::read_chapter))
        .route("/library", get(routes::pages::library))
        .route("/updates", get(routes::pages::updates))
        .route("/news", get(routes::news::news_page))
        .route("/forum", get(routes::forum::forum_index))
        .route("/forum/new", get(routes::forum::forum_new_page))
        .route(
            "/forum/categories/request",
            post(routes::forum::request_forum_category),
        )
        .route("/forum/t/{id}", get(routes::forum::forum_topic_page))
        .route(
            "/forum/t/{id}/partial",
            get(routes::forum::forum_topic_partial),
        )
        .route(
            "/forum/t/{id}/edit",
            get(routes::forum::edit_topic_page).post(routes::forum::edit_topic_submit),
        )
        .route("/forum/t/{id}/pin", post(routes::forum::toggle_pin_topic))
        .route("/forum/t/{id}/lock", post(routes::forum::toggle_lock_topic))
        .route("/forum/t/{id}/like", post(routes::forum::toggle_like_topic))
        .route(
            "/forum/t/{id}/bookmark",
            post(routes::forum::toggle_bookmark_topic),
        )
        .route("/forum/t/{id}/delete", post(routes::forum::delete_topic))
        .route("/forum/p/{id}/like", post(routes::forum::toggle_like_post))
        .route("/forum/p/{id}/pin", post(routes::forum::toggle_pin_post))
        .route("/forum/p/{id}/edit", post(routes::forum::edit_post_submit))
        .route("/forum/p/{id}/report", post(routes::forum::report_post))
        .route("/forum/p/{id}/delete", post(routes::forum::delete_post))
        .route(
            "/teams",
            get(routes::teams::teams_index).post(routes::teams::create_team),
        )
        .route("/teams/new", get(routes::teams::team_new_page))
        .route("/team/{slug}", get(routes::teams::team_detail_page))
        .route(
            "/team/{slug}/settings",
            get(routes::teams::team_settings_page).post(routes::teams::update_team_settings),
        )
        .route(
            "/team/{slug}/avatar/delete",
            post(routes::teams::delete_team_avatar),
        )
        .route(
            "/team/{slug}/banner/delete",
            post(routes::teams::delete_team_banner),
        )
        .route("/team/{slug}/ban", post(routes::teams::toggle_ban_team))
        .route("/team/{slug}/delete", post(routes::teams::delete_team))
        .route(
            "/team/{slug}/series/add",
            post(routes::teams::add_team_series),
        )
        .route(
            "/team/{slug}/series/{series_id}/remove",
            post(routes::teams::remove_team_series),
        )
        .route(
            "/team/{slug}/announcements",
            post(routes::teams::create_team_announcement),
        )
        .route(
            "/team/{slug}/announcements/{id}/delete",
            post(routes::teams::delete_team_announcement),
        )
        .route(
            "/team/{slug}/members/add",
            post(routes::teams::add_team_member),
        )
        .route(
            "/team/{slug}/members/{user_id}/role",
            post(routes::teams::update_team_member_role),
        )
        .route(
            "/team/{slug}/members/{user_id}/remove",
            post(routes::teams::remove_team_member),
        )
        .route("/history", get(routes::pages::history))
        .route("/history/clear", post(routes::user_api::clear_history))
        .route(
            "/manga/{slug}/library",
            post(routes::user_api::update_library),
        )
        .route(
            "/manga/{slug}/chapters/{id}/toggle-read",
            post(routes::user_api::toggle_chapter_read),
        )
        .route("/api/progress", post(routes::user_api::save_progress))
        .route(
            "/login",
            get(routes::auth_routes::login_page).post(routes::auth_routes::login_submit),
        )
        .route("/register", post(routes::auth_routes::register_submit))
        .route("/logout", post(routes::auth_routes::logout_submit))
        .route("/account", get(routes::auth_routes::account_page))
        .route(
            "/account/profile",
            post(routes::profile::update_profile_submit),
        )
        .route(
            "/account/avatar/delete",
            post(routes::profile::delete_avatar_submit),
        )
        .route("/u/{username}", get(routes::profile::profile_page))
        .route("/feed", get(routes::profile::feed_page))
        .route("/feed/read-all", post(routes::profile::mark_all_read))
        .route("/feed/{id}/read", post(routes::profile::mark_one_read))
        .route(
            "/account/password",
            post(routes::auth_routes::change_password_submit),
        )
        .route(
            "/account/logout-all",
            post(routes::auth_routes::logout_all_submit),
        )
        .route(
            "/api/chapters/{id}/manifest.json",
            get(routes::reader_api::chapter_manifest),
        )
        .route(
            "/api/series/{slug}/chapters.json",
            get(routes::reader_api::series_chapters),
        )
        .route(
            "/api/catalog/{slug}/chapters",
            get(routes::pages::catalog_series_chapters),
        )
        .route("/admin", get(routes::admin::admin_page))
        .route(
            "/admin/settings/registration",
            post(routes::admin::update_registration_settings),
        )
        .route(
            "/admin/settings/flags",
            post(routes::admin::update_site_flags),
        )
        .route(
            "/admin/forum/categories",
            post(routes::admin::create_forum_category),
        )
        .route(
            "/admin/forum/categories/{id}/update",
            post(routes::admin::update_forum_category),
        )
        .route(
            "/admin/forum/categories/{id}/delete",
            post(routes::admin::delete_forum_category),
        )
        .route(
            "/admin/settings/about",
            post(routes::news::update_about_submit),
        )
        .route(
            "/admin/announcements",
            post(routes::news::create_announcement),
        )
        .route(
            "/admin/announcements/{id}/update",
            post(routes::news::update_announcement),
        )
        .route(
            "/admin/announcements/{id}/toggle",
            post(routes::news::toggle_announcement),
        )
        .route(
            "/admin/announcements/{id}/delete",
            post(routes::news::delete_announcement),
        )
        .route(
            "/admin/markdown-preview",
            post(routes::news::markdown_preview).layer(DefaultBodyLimit::max(MAX_JSON_BYTES)),
        )
        .route("/admin/invites", post(routes::admin::create_invite))
        .route(
            "/admin/invites/{code}/revoke",
            post(routes::admin::revoke_invite),
        )
        .route(
            "/admin/recompress-pages",
            post(routes::admin::recompress_pages),
        )
        .route(
            "/admin/series/{id}/edit",
            get(routes::admin::edit_series_page),
        )
        .route(
            "/admin/chapters/{id}/edit",
            get(routes::admin::edit_chapter_page).post(routes::admin::edit_chapter_submit),
        )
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
        .route("/mod/reports", get(routes::moderation::reports_page))
        .route(
            "/mod/reports/{id}/resolve",
            post(routes::moderation::resolve_report),
        )
        .route(
            "/mod/reports/{id}/dismiss",
            post(routes::moderation::dismiss_report),
        )
        .route(
            "/mod/reports/{id}/hide",
            post(routes::moderation::hide_reported_comment),
        )
        .route(
            "/mod/reports/{id}/delete",
            post(routes::moderation::delete_reported_comment),
        )
        .route(
            "/mod/forum-reports/{id}/resolve",
            post(routes::moderation::resolve_forum_report),
        )
        .route(
            "/mod/forum-reports/{id}/dismiss",
            post(routes::moderation::dismiss_forum_report),
        )
        .route(
            "/mod/forum-reports/{id}/delete",
            post(routes::moderation::delete_reported_forum_post),
        )
        .route(
            "/mod/forum-categories/{id}/approve",
            post(routes::moderation::approve_forum_category),
        )
        .route(
            "/mod/forum-categories/{id}/reject",
            post(routes::moderation::reject_forum_category),
        )
        .route("/mod/users", get(routes::moderation::users_page))
        .route("/mod/users/{id}/mute", post(routes::moderation::mute_user))
        .route(
            "/mod/users/{id}/unmute",
            post(routes::moderation::unmute_user),
        )
        .route("/mod/users/{id}/ban", post(routes::moderation::ban_user))
        .route(
            "/mod/users/{id}/unban",
            post(routes::moderation::unban_user),
        )
        .route(
            "/mod/users/{id}/approve",
            post(routes::moderation::approve_user),
        )
        .route(
            "/mod/users/{id}/reject",
            post(routes::moderation::reject_user),
        )
        .route("/mod/log", get(routes::moderation::log_page))
        .merge(upload_routes)
        .merge(avatar_upload_routes)
        .merge(forum_upload_routes)
        .merge(comments_routes)
        .nest_service("/static/mrv", ServeDir::new(&cfg.mrv_dist_dir))
        .nest_service("/static", ServeDir::new("static"))
        .nest_service("/media", ServeDir::new(&cfg.media_dir))
        .fallback(routes::pages::not_found_fallback)
        .with_state(state)
        .layer(middleware::from_fn(mrv_cache_headers))
        .layer(middleware::from_fn(move |req, next| {
            security_headers(req, next, cookie_secure)
        }))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!("manga-site запущен: http://{}/", cfg.bind);
    tracing::info!("  Каталог:  http://{}/", cfg.bind);
    tracing::info!("  Админка:  http://{}/admin", cfg.bind);
    tracing::info!("  MRV dist: {}", cfg.mrv_dist_dir.display());
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn healthz(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    match sqlx::query_scalar::<_, i64>("SELECT 1")
        .fetch_one(&state.pool)
        .await
    {
        Ok(_) => (StatusCode::OK, "ok").into_response(),
        Err(err) => {
            tracing::error!("healthz: ошибка БД: {err}");
            (StatusCode::SERVICE_UNAVAILABLE, "db_error").into_response()
        }
    }
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("Получен сигнал завершения — остановка сервера...");
}

fn is_loopback_bind(bind: &str) -> bool {
    if let Ok(addr) = bind.parse::<SocketAddr>() {
        return addr.ip().is_loopback();
    }
    let host = bind
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(bind)
        .trim_matches(|c| c == '[' || c == ']');
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

async fn security_headers(req: Request, next: Next, cookie_secure: bool) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    // Базовая безопасная CSP (не ломает инлайн-скрипты и WASM-читалку; script-src ужесточим после выноса инлайна).
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "base-uri 'self'; form-action 'self'; frame-ancestors 'self'; object-src 'none'; img-src 'self' data: blob:",
        ),
    );
    if cookie_secure {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    res
}

async fn mrv_cache_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if !res.status().is_success() {
        return res;
    }
    let val = if path.starts_with("/static/mrv/") {
        if path.ends_with("/embed.js") || path.ends_with("/index.html") {
            "no-cache"
        } else if path.ends_with(".wasm") || path.ends_with(".js") {
            "public, max-age=31536000, immutable"
        } else {
            return res;
        }
    } else if path.starts_with("/media/") {
        // Имена обложек и их миниатюр перезаписываются при смене обложки — без immutable.
        "public, max-age=86400"
    } else {
        return res;
    };
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(val));
    res
}
