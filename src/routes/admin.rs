use std::fs;

use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::auth::{
    random_hex, require_admin, verify_csrf_token, AuthUser, NavContext, OptionalUser,
};
use crate::db::{get_registration_mode, get_setting, set_setting, RegistrationMode};
use crate::media::{self, RawUploadFile};
use crate::models::{ChapterRow, SeriesRow};
use crate::routes::news::AnnouncementRow;
use crate::routes::{AppState, HtmlTemplate};
use crate::thumbs;

#[derive(Deserialize)]
pub struct AdminCsrfForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub translator: String,
    #[serde(default)]
    pub status: String,
}

fn forbidden_csrf() -> Response {
    (
        StatusCode::FORBIDDEN,
        "Неверный CSRF-токен — обновите страницу",
    )
        .into_response()
}

#[derive(Deserialize, Default)]
pub struct AdminQuery {
    #[serde(default)]
    pub tab: String,
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
    #[serde(default)]
    pub msg: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AdminForumCategoryRow {
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub sort_order: i64,
    pub locked: bool,
    pub topic_count: i64,
}

#[derive(Deserialize)]
pub struct SiteFlagsForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub forum_enabled: Option<String>,
    #[serde(default)]
    pub forum_threaded_replies: Option<String>,
    #[serde(default)]
    pub forum_max_images: String,
    #[serde(default)]
    pub allow_forum_comment_gifs: Option<String>,
    #[serde(default)]
    pub allow_user_forum_categories: Option<String>,
    #[serde(default)]
    pub forum_category_require_approval: Option<String>,
    #[serde(default)]
    pub forum_category_limit_day: String,
    #[serde(default)]
    pub forum_category_limit_week: String,
    #[serde(default)]
    pub teams_enabled: Option<String>,
    #[serde(default)]
    pub allow_user_team_creation: Option<String>,
    #[serde(default)]
    pub translation_branches_enabled: Option<String>,
    #[serde(default)]
    pub teams_can_create_series: Option<String>,
    #[serde(default)]
    pub teams_can_upload_chapters: Option<String>,
    #[serde(default)]
    pub team_series_limit_day: String,
    #[serde(default)]
    pub team_chapters_limit_day: String,
}

#[derive(Deserialize)]
pub struct ForumCategoryForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub sort_order: String,
    #[serde(default)]
    pub locked: Option<String>,
}

#[derive(Deserialize)]
pub struct RecompressForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub compression_preset: String,
}

#[allow(dead_code)]
pub struct AdminChapterView {
    pub id: i64,
    pub label: String,
    pub title: String,
    pub status: String,
    pub is_draft: bool,
    pub page_count: i64,
}

#[allow(dead_code)]
pub struct AdminSeriesView {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub cover_url: String,
    pub format_label: &'static str,
    pub status_label: &'static str,
    pub reading_direction: String,
    pub finished: bool,
    pub draft_count: usize,
    pub page_total: i64,
    pub chapters: Vec<AdminChapterView>,
}

#[derive(Deserialize)]
pub struct RegistrationSettingsForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub registration_mode: String,
}

#[derive(Deserialize)]
pub struct CreateInviteForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub max_uses: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub custom_code: String,
}

#[derive(Debug, sqlx::FromRow)]
pub struct InviteRow {
    pub code: String,
    pub max_uses: i64,
    pub uses: i64,
    pub note: String,
    pub revoked_at: Option<String>,
    pub created_at: String,
}

impl InviteRow {
    pub fn is_revoked(&self) -> bool {
        self.revoked_at.is_some()
    }
    pub fn is_exhausted(&self) -> bool {
        self.uses >= self.max_uses
    }
    pub fn created_short(&self) -> &str {
        self.created_at.get(0..10).unwrap_or(&self.created_at)
    }
}

#[derive(Template)]
#[template(path = "admin.html")]
struct AdminTemplate {
    nav: NavContext,
    active_tab: &'static str,
    notice_ok: String,
    notice_err: String,
    series: Vec<AdminSeriesView>,
    total_chapters: usize,
    total_drafts: usize,
    total_pages: i64,
    registration_mode: &'static str,
    invites: Vec<InviteRow>,
    site_about: String,
    announcements: Vec<AnnouncementRow>,
    forum_enabled: bool,
    forum_threaded_replies: bool,
    forum_max_images: i64,
    allow_forum_comment_gifs: bool,
    allow_user_forum_categories: bool,
    forum_category_require_approval: bool,
    forum_category_limit_day: i64,
    forum_category_limit_week: i64,
    forum_open_categories: usize,
    forum_locked_categories: usize,
    forum_topics_total: i64,
    pending_forum_categories: i64,
    teams_enabled: bool,
    allow_user_team_creation: bool,
    translation_branches_enabled: bool,
    teams_can_create_series: bool,
    teams_can_upload_chapters: bool,
    team_series_limit_day: i64,
    team_chapters_limit_day: i64,
    forum_categories: Vec<AdminForumCategoryRow>,
}

pub async fn admin_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<AdminQuery>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let series_rows =
        sqlx::query_as::<_, SeriesRow>("SELECT * FROM series ORDER BY updated_at DESC, id DESC")
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();

    let chapter_rows = sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                '' AS first_page_path
         FROM chapters c
         ORDER BY c.number DESC, c.id DESC",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let mut series_views = Vec::with_capacity(series_rows.len());
    let mut total_chapters = 0usize;
    let mut total_drafts = 0usize;
    let mut total_pages = 0i64;
    for s in series_rows {
        let chs: Vec<AdminChapterView> = chapter_rows
            .iter()
            .filter(|c| c.series_id == s.id)
            .map(|c| AdminChapterView {
                id: c.id,
                label: c.display_label(),
                title: c.title.clone(),
                status: c.status.clone(),
                is_draft: c.is_draft(),
                page_count: c.page_count,
            })
            .collect();
        let draft_count = chs.iter().filter(|c| c.is_draft).count();
        let page_total: i64 = chs.iter().map(|c| c.page_count).sum();
        total_chapters += chs.len();
        total_drafts += draft_count;
        total_pages += page_total;
        let cover_url = thumbs::cover_display_url(&state.media_dir, &s.cover_path);
        let format_label = s.format_label();
        let status_label = s.status_label();
        series_views.push(AdminSeriesView {
            id: s.id,
            slug: s.slug,
            title: s.title,
            cover_url,
            format_label,
            status_label,
            reading_direction: s.reading_direction,
            finished: s.finished,
            draft_count,
            page_total,
            chapters: chs,
        });
    }

    let active_tab = match q.tab.trim().to_ascii_lowercase().as_str() {
        "media" => "media",
        "news" => "news",
        "forum" => "forum",
        "settings" => "settings",
        _ => "content",
    };

    let notice_ok = match q.ok.as_str() {
        "series" => "Тайтл создан.".to_string(),
        "chapter" => "Глава загружена и сжата в WebP.".to_string(),
        "status" => "Статус обновлён.".to_string(),
        "deleted" => "Удалено.".to_string(),
        "settings" => "Настройки регистрации обновлены.".to_string(),
        "flags" => "Настройки разделов сайта сохранены.".to_string(),
        "category" => "Категория форума создана.".to_string(),
        "category_saved" => "Категория форума обновлена.".to_string(),
        "category_deleted" => "Категория форума удалена.".to_string(),
        "about" => "Блок «О сайте» обновлён.".to_string(),
        "announcement" => "Запись опубликована.".to_string(),
        "draft" => "Черновик сохранён.".to_string(),
        "announcement_updated" => "Запись обновлена.".to_string(),
        "invite" if !q.msg.is_empty() => q.msg,
        "invite" => "Инвайт-код создан.".to_string(),
        "invite_revoked" => "Инвайт-код отозван.".to_string(),
        "recompress" if !q.msg.is_empty() => q.msg,
        "recompress" => "Сжатие страниц завершено.".to_string(),
        _ => String::new(),
    };

    let reg_mode = get_registration_mode(&state.pool).await;
    let site_about = get_setting(&state.pool, "site_about", "").await;
    let forum_enabled = state.is_forum_enabled();
    let forum_threaded_replies = state.is_forum_threaded_replies();
    let forum_max_images = get_setting(&state.pool, "forum_max_images", "5")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(5)
        .clamp(0, 10);
    let allow_forum_comment_gifs =
        get_setting(&state.pool, "allow_forum_comment_gifs", "0").await == "1";
    let allow_user_forum_categories =
        get_setting(&state.pool, "allow_user_forum_categories", "0").await == "1";
    let forum_category_require_approval =
        get_setting(&state.pool, "forum_category_require_approval", "1").await != "0";
    let forum_category_limit_day = get_setting(&state.pool, "forum_category_limit_day", "1")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(1)
        .clamp(1, 20);
    let forum_category_limit_week = get_setting(&state.pool, "forum_category_limit_week", "3")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(3)
        .clamp(1, 50);
    let teams_enabled = state.is_teams_enabled();
    let allow_user_team_creation =
        crate::db::get_setting(&state.pool, "allow_user_team_creation", "0").await == "1";
    let translation_branches_enabled =
        crate::db::get_setting(&state.pool, "translation_branches_enabled", "0").await == "1";
    let teams_can_create_series =
        crate::db::get_setting(&state.pool, "teams_can_create_series", "0").await == "1";
    let teams_can_upload_chapters =
        crate::db::get_setting(&state.pool, "teams_can_upload_chapters", "1").await == "1";
    let team_series_limit_day = get_setting(&state.pool, "team_series_limit_day", "2")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(2)
        .clamp(0, 100);
    let team_chapters_limit_day = get_setting(&state.pool, "team_chapters_limit_day", "10")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(10)
        .clamp(0, 500);
    let invites = sqlx::query_as::<_, InviteRow>(
        "SELECT code, max_uses, uses, note, revoked_at, created_at
         FROM invite_codes
         ORDER BY created_at DESC, code DESC
         LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let announcements = sqlx::query_as::<_, AnnouncementRow>(
        "SELECT a.id, a.kind, a.title, a.body, a.pinned, a.active, a.created_at,
                u.username AS author_name
         FROM site_announcements a
         LEFT JOIN users u ON u.id = a.author_id
         ORDER BY a.pinned DESC, a.created_at DESC, a.id DESC
         LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let forum_categories = sqlx::query_as::<_, AdminForumCategoryRow>(
        "SELECT c.id, c.slug, c.name, c.description, c.sort_order, c.locked,
                (SELECT COUNT(*) FROM forum_topics t WHERE t.category_id = c.id AND t.deleted = 0) AS topic_count
         FROM forum_categories c
         WHERE c.status = 'approved'
         ORDER BY c.sort_order ASC, c.id ASC",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let forum_locked_categories = forum_categories.iter().filter(|c| c.locked).count();
    let forum_open_categories = forum_categories
        .len()
        .saturating_sub(forum_locked_categories);
    let forum_topics_total: i64 = forum_categories.iter().map(|c| c.topic_count).sum();
    let pending_forum_categories: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM forum_categories WHERE status = 'pending'")
            .fetch_one(&state.pool)
            .await
            .unwrap_or(0);

    HtmlTemplate(AdminTemplate {
        nav: NavContext::new("admin", Some(&admin)).with_state(&state),
        active_tab,
        notice_ok,
        notice_err: q.err,
        series: series_views,
        total_chapters,
        total_drafts,
        total_pages,
        registration_mode: reg_mode.as_str(),
        invites,
        site_about,
        announcements,
        forum_enabled,
        forum_threaded_replies,
        forum_max_images,
        allow_forum_comment_gifs,
        allow_user_forum_categories,
        forum_category_require_approval,
        forum_category_limit_day,
        forum_category_limit_week,
        forum_open_categories,
        forum_locked_categories,
        forum_topics_total,
        pending_forum_categories,
        teams_enabled,
        allow_user_team_creation,
        translation_branches_enabled,
        teams_can_create_series,
        teams_can_upload_chapters,
        team_series_limit_day,
        team_chapters_limit_day,
        forum_categories,
    })
    .into_response()
}

pub async fn insert_series_from_multipart(
    state: &AppState,
    uploader: &AuthUser,
    mut multipart: Multipart,
) -> Result<(i64, String), (StatusCode, String)> {
    let mut csrf_token = String::new();
    let mut title = String::new();
    let mut slug_input = String::new();
    let mut alt_titles = String::new();
    let mut description = String::new();
    let mut year_str = String::new();
    let mut country = "Япония".to_string();
    let mut status = "ongoing".to_string();
    let mut format = "manga".to_string();
    let mut reading_direction = String::new();
    let mut default_mode = String::new();
    let mut age_rating = String::new();
    let mut author = String::new();
    let mut genres_raw = String::new();
    let mut cover_file: Option<RawUploadFile> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "cover" {
            let filename = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() && !filename.is_empty() {
                    cover_file = Some(RawUploadFile {
                        name: filename,
                        bytes: bytes.to_vec(),
                    });
                }
            }
            continue;
        }
        let val = field.text().await.unwrap_or_default();
        match name.as_str() {
            "title" => title = val.trim().to_string(),
            "slug" => slug_input = val.trim().to_string(),
            "alt_titles" => alt_titles = val.trim().to_string(),
            "description" => description = val.trim().to_string(),
            "year" => year_str = val.trim().to_string(),
            "country" if !val.trim().is_empty() => country = val.trim().to_string(),
            "status" => status = val.trim().to_string(),
            "format" => format = val.trim().to_string(),
            "reading_direction" => reading_direction = val.trim().to_string(),
            "default_mode" => default_mode = val.trim().to_string(),
            "age_rating" => age_rating = val.trim().to_string(),
            "author" => author = val.trim().to_string(),
            "genres" => genres_raw = val,
            "_csrf" => csrf_token = val.trim().to_string(),
            _ => {}
        }
    }

    if !verify_csrf_token(uploader, &csrf_token) {
        return Err((StatusCode::FORBIDDEN, "Неверный CSRF-токен".to_string()));
    }
    if title.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Укажите название тайтла".to_string(),
        ));
    }

    let clean_status = match status.as_str() {
        "completed" | "hiatus" => status,
        _ => "ongoing".to_string(),
    };
    let clean_format = match format.as_str() {
        "manhwa" | "comic" => format,
        _ => "manga".to_string(),
    };
    let clean_dir = match reading_direction.as_str() {
        "ltr" => "ltr",
        "rtl" => "rtl",
        _ => {
            if clean_format == "manga" {
                "rtl"
            } else {
                "ltr"
            }
        }
    };
    let clean_mode = match default_mode.as_str() {
        "single" | "feed" | "double" => default_mode.as_str(),
        _ => {
            if clean_format == "manhwa" {
                "feed"
            } else {
                "single"
            }
        }
    };

    let base_slug = if slug_input.is_empty() {
        media::slugify(&title)
    } else {
        media::slugify(&slug_input)
    };
    let slug = unique_slug(&state.pool, &base_slug).await;
    let year: Option<i64> = year_str.parse().ok();
    let genres: Vec<String> = genres_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let genres_json = serde_json::to_string(&genres).unwrap_or_else(|_| "[]".to_string());

    let cover_path = match cover_file {
        Some(f) => {
            let media_dir = state.media_dir.clone();
            let slug_owned = slug.clone();
            match tokio::task::spawn_blocking(move || -> Result<String, String> {
                if media::allowed_image_ext(&f.name).is_none() {
                    return Err("Обложка должна быть в формате jpg, png, webp или gif".to_string());
                }
                let thumb_jpeg = thumbs::encode_cover_thumb_jpeg(&f.bytes)?;
                let rel = media::save_series_cover(&media_dir, &slug_owned, &f.name, &f.bytes)?;
                if let Err(err) = thumbs::write_cover_thumb_bytes(&media_dir, &rel, &thumb_jpeg) {
                    let _ = fs::remove_file(media_dir.join(&rel));
                    return Err(err);
                }
                Ok(rel)
            })
            .await
            {
                Ok(Ok(rel)) => rel,
                Ok(Err(err)) => return Err((StatusCode::BAD_REQUEST, err)),
                Err(_) => {
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Ошибка обработки обложки".to_string(),
                    ))
                }
            }
        }
        None => String::new(),
    };

    let finished = clean_status == "completed";
    let res = sqlx::query_scalar::<_, i64>(
        "INSERT INTO series
            (slug, title, alt_titles, description, year, country, status, format,
             reading_direction, default_mode, age_rating, author, genres_json, cover_path, finished)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(&slug)
    .bind(&title)
    .bind(&alt_titles)
    .bind(&description)
    .bind(year)
    .bind(&country)
    .bind(&clean_status)
    .bind(&clean_format)
    .bind(clean_dir)
    .bind(clean_mode)
    .bind(&age_rating)
    .bind(&author)
    .bind(&genres_json)
    .bind(&cover_path)
    .bind(finished)
    .fetch_one(&state.pool)
    .await;

    match res {
        Ok(id) => Ok((id, slug)),
        Err(err) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка сохранения тайтла: {err}"),
        )),
    }
}

pub async fn create_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    multipart: Multipart,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    match insert_series_from_multipart(&state, &admin, multipart).await {
        Ok(_) => Redirect::to("/admin?ok=series").into_response(),
        Err((StatusCode::FORBIDDEN, _)) => forbidden_csrf(),
        Err((_, msg)) => redirect_err(&msg),
    }
}

/// Проверяет, может ли пользователь загружать главы в указанный тайтл:
/// только администратор или владелец/редактор незаблокированной команды, привязанной к тайтлу.
/// Модератор без роли в команде права загрузки не получает.
pub async fn can_upload_to_series(
    state: &AppState,
    user: Option<&AuthUser>,
    series_id: i64,
) -> bool {
    let Some(u) = user else {
        return false;
    };
    if u.is_admin() {
        return true;
    }
    if !state.is_teams_enabled() {
        return false;
    }
    let allowed_setting =
        crate::db::get_setting(&state.pool, "teams_can_upload_chapters", "1").await == "1";
    if !allowed_setting {
        return false;
    }
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1
            FROM team_series ts
            JOIN teams t ON t.id = ts.team_id
            JOIN team_members tm ON tm.team_id = ts.team_id
            WHERE ts.series_id = ?
              AND tm.user_id = ?
              AND tm.role IN ('owner', 'editor')
              AND t.banned_at IS NULL
        )",
    )
    .bind(series_id)
    .bind(u.id)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(false);
    allowed
}

async fn resolve_uploader_team_id(
    pool: &sqlx::SqlitePool,
    uploader: &AuthUser,
    series_id: i64,
    requested_team_id: Option<i64>,
) -> Option<i64> {
    if uploader.is_admin() {
        if let Some(tid) = requested_team_id {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM teams WHERE id = ?)")
                    .bind(tid)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(false);
            return exists.then_some(tid);
        }
        return None;
    }
    if let Some(tid) = requested_team_id {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1
                FROM team_series ts
                JOIN teams t ON t.id = ts.team_id
                JOIN team_members tm ON tm.team_id = ts.team_id
                WHERE ts.series_id = ? AND ts.team_id = ?
                  AND tm.user_id = ? AND tm.role IN ('owner', 'editor') AND t.banned_at IS NULL
            )",
        )
        .bind(series_id)
        .bind(tid)
        .bind(uploader.id)
        .fetch_one(pool)
        .await
        .unwrap_or(false);
        if valid {
            return Some(tid);
        }
    }
    sqlx::query_scalar(
        "SELECT ts.team_id
         FROM team_series ts
         JOIN teams t ON t.id = ts.team_id
         JOIN team_members tm ON tm.team_id = ts.team_id
         WHERE ts.series_id = ? AND tm.user_id = ?
           AND tm.role IN ('owner', 'editor') AND t.banned_at IS NULL
         ORDER BY ts.added_at ASC, ts.team_id ASC
         LIMIT 1",
    )
    .bind(series_id)
    .bind(uploader.id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

async fn handle_chapter_upload(
    state: AppState,
    uploader: AuthUser,
    mut multipart: Multipart,
    forced_series_id: Option<i64>,
    ok_redirect: &str,
    err_redirect_prefix: &str,
) -> Response {
    let mut csrf_token = String::new();
    let mut series_id_str = String::new();
    let mut team_id_str = String::new();
    let mut number_str = String::new();
    let mut label = String::new();
    let mut title = String::new();
    let mut translator = String::new();
    let mut status = "published".to_string();
    let mut preset_str = "standard".to_string();
    let mut archive_bytes: Option<Vec<u8>> = None;
    let mut raw_images: Vec<RawUploadFile> = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "archive" => {
                if let Ok(bytes) = field.bytes().await {
                    if !bytes.is_empty() {
                        archive_bytes = Some(bytes.to_vec());
                    }
                }
            }
            "images" => {
                let filename = field.file_name().unwrap_or("").to_string();
                if let Ok(bytes) = field.bytes().await {
                    if !bytes.is_empty() && !filename.is_empty() {
                        raw_images.push(RawUploadFile {
                            name: filename,
                            bytes: bytes.to_vec(),
                        });
                    }
                }
            }
            "series_id" => series_id_str = field.text().await.unwrap_or_default(),
            "team_id" => team_id_str = field.text().await.unwrap_or_default(),
            "number" => number_str = field.text().await.unwrap_or_default(),
            "label" => label = field.text().await.unwrap_or_default(),
            "title" => title = field.text().await.unwrap_or_default(),
            "translator" => translator = field.text().await.unwrap_or_default(),
            "status" => status = field.text().await.unwrap_or_default(),
            "compression_preset" => preset_str = field.text().await.unwrap_or_default(),
            "_csrf" => csrf_token = field.text().await.unwrap_or_default().trim().to_string(),
            _ => {}
        }
    }

    if !verify_csrf_token(&uploader, &csrf_token) {
        return forbidden_csrf();
    }

    let err_redir = |msg: &str| {
        Redirect::to(&format!("{err_redirect_prefix}{}", url_encode(msg))).into_response()
    };

    let series_id = match forced_series_id {
        Some(id) => id,
        None => match series_id_str.trim().parse::<i64>() {
            Ok(id) => id,
            Err(_) => return err_redir("Выберите тайтл"),
        },
    };
    let requested_team_id = team_id_str.trim().parse::<i64>().ok().filter(|&v| v > 0);
    let resolved_team_id =
        resolve_uploader_team_id(&state.pool, &uploader, series_id, requested_team_id).await;

    if !uploader.is_admin() {
        let Some(tid) = resolved_team_id else {
            return err_redir("Команда не привязана к этому тайтлу");
        };
        let limit_day = get_setting(&state.pool, "team_chapters_limit_day", "10")
            .await
            .trim()
            .parse::<i64>()
            .unwrap_or(10)
            .clamp(0, 500);
        if limit_day > 0 {
            let today_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM chapters
                 WHERE team_id = ? AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 day')",
            )
            .bind(tid)
            .fetch_one(&state.pool)
            .await
            .unwrap_or(0);
            if today_count >= limit_day {
                return err_redir(&format!(
                    "Достигнут суточный лимит загрузки глав для команды ({limit_day}/сутки)"
                ));
            }
        }
    }

    let Ok(number) = number_str.trim().replace(',', ".").parse::<f64>() else {
        return err_redir("Укажите корректный номер главы (например, 1 или 12.5)");
    };

    let _upload_permit = match CHAPTER_UPLOAD_SEMAPHORE
        .get_or_init(|| tokio::sync::Semaphore::new(2))
        .try_acquire()
    {
        Ok(permit) => permit,
        Err(_) => {
            return err_redir(
                "Сервер сейчас обрабатывает другие главы — повторите загрузку через минуту",
            );
        }
    };

    let pages = if let Some(zip_bytes) = archive_bytes {
        match tokio::task::spawn_blocking(move || media::extract_archive_images(&zip_bytes)).await {
            Ok(Ok(list)) => list,
            Ok(Err(err)) => return err_redir(&err),
            Err(err) => {
                tracing::error!("Ошибка фоновой распаковки архива: {err}");
                return err_redir("Не удалось распаковать архив");
            }
        }
    } else {
        match media::prepare_uploaded_images(raw_images) {
            Ok(list) => list,
            Err(err) => return err_redir(&err),
        }
    };

    let preset =
        media::CompressionPreset::parse(&preset_str).unwrap_or(media::CompressionPreset::Standard);

    match media::create_chapter_with_pages_for_team(
        &state.pool,
        &state.media_dir,
        series_id,
        resolved_team_id,
        number,
        &label,
        &title,
        &translator,
        &status,
        pages,
        preset,
    )
    .await
    {
        Ok(_) => Redirect::to(ok_redirect).into_response(),
        Err(err) => err_redir(&err),
    }
}

pub async fn upload_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    multipart: Multipart,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    handle_chapter_upload(
        state,
        admin,
        multipart,
        None,
        "/admin?ok=chapter",
        "/admin?err=",
    )
    .await
}

/// POST /manga/{slug}/chapters — быстрая загрузка главы со страницы тайтла (admin или owner/editor команды тайтла).
pub async fn upload_chapter_for_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    multipart: Multipart,
) -> Response {
    let Some(uploader) = user.clone() else {
        return Redirect::to(&format!("/login?next=/manga/{slug}")).into_response();
    };
    let series_id: Option<i64> = sqlx::query_scalar("SELECT id FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let Some(series_id) = series_id else {
        return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response();
    };
    if !can_upload_to_series(&state, Some(&uploader), series_id).await {
        return (
            StatusCode::FORBIDDEN,
            "Загружать главы может только администратор или лидер/редактор команды",
        )
            .into_response();
    }
    let ok_url = format!("/manga/{slug}?ok=chapter");
    let err_prefix = format!("/manga/{slug}?err=");
    handle_chapter_upload(
        state,
        uploader,
        multipart,
        Some(series_id),
        &ok_url,
        &err_prefix,
    )
    .await
}

pub async fn recompress_pages(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<RecompressForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let Some(preset) = media::CompressionPreset::parse(&form.compression_preset) else {
        return redirect_err("Неверный пресет сжатия");
    };
    match media::recompress_all_pages(&state.pool, &state.media_dir, preset).await {
        Ok(summary) => {
            let saved_mb = summary.saved_bytes() as f64 / (1024.0 * 1024.0);
            let msg = format!(
                "Готово ({}): пережато {}, пропущено {}, ошибок {}, экономия {:.2} МБ.",
                preset.label(),
                summary.recompressed,
                summary.skipped,
                summary.errors,
                saved_mb
            );
            let encoded = url_encode(&msg);
            Redirect::to(&format!("/admin?tab=media&ok=recompress&msg={encoded}")).into_response()
        }
        Err(err) => redirect_err(&err),
    }
}

pub async fn toggle_chapter_status(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let res = sqlx::query(
        "UPDATE chapters
         SET status = CASE WHEN status = 'published' THEN 'draft' ELSE 'published' END,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(chapter_id)
    .execute(&state.pool)
    .await;

    match res {
        Ok(_) => Redirect::to("/admin?ok=status").into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

static CHAPTER_UPLOAD_SEMAPHORE: std::sync::OnceLock<tokio::sync::Semaphore> =
    std::sync::OnceLock::new();

pub async fn delete_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let series_id: Option<i64> = sqlx::query_scalar("SELECT series_id FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let sample_page_path: Option<String> = sqlx::query_scalar(
        "SELECT file_path FROM chapter_pages WHERE chapter_id = ? ORDER BY page_index ASC LIMIT 1",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let _ = sqlx::query("DELETE FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .execute(&state.pool)
        .await;

    if let Some(sid) = series_id {
        let prefix = format!("series/{sid}/ch-");
        let dir_rel = sample_page_path
            .as_deref()
            .and_then(|fp| std::path::Path::new(fp).parent())
            .and_then(|p| p.to_str())
            .map(|s| s.replace('\\', "/"))
            .filter(|s| s.starts_with(&prefix) && !s.contains(".."));
        let target = dir_rel.unwrap_or_else(|| format!("series/{sid}/ch-{chapter_id}"));
        let dir = state.media_dir.join(target);
        let _ = fs::remove_dir_all(dir);
    }

    Redirect::to("/admin?ok=deleted").into_response()
}

pub async fn delete_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(series_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let cover: Option<String> = sqlx::query_scalar("SELECT cover_path FROM series WHERE id = ?")
        .bind(series_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();

    let _ = sqlx::query("DELETE FROM series WHERE id = ?")
        .bind(series_id)
        .execute(&state.pool)
        .await;

    let _ = fs::remove_dir_all(state.media_dir.join(format!("series/{series_id}")));
    if let Some(rel) = cover.filter(|s| !s.is_empty()) {
        thumbs::remove_thumb_for_cover(&state.media_dir, &rel);
        let _ = fs::remove_file(state.media_dir.join(rel));
    }

    Redirect::to("/admin?ok=deleted").into_response()
}

#[derive(Template)]
#[template(path = "series_edit.html")]
struct SeriesEditTemplate {
    nav: NavContext,
    series: SeriesRow,
    genres_joined: String,
    cover_url: String,
    notice_ok: String,
    notice_err: String,
}

pub async fn edit_series_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(series_id): Path<i64>,
    Query(q): Query<AdminQuery>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let Some(series) = sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE id = ?")
        .bind(series_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
    else {
        return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response();
    };
    let genres_joined = series.genres().join(", ");
    let cover_url = thumbs::cover_display_url(&state.media_dir, &series.cover_path);
    let notice_ok = if q.ok == "saved" {
        "Изменения сохранены.".to_string()
    } else {
        String::new()
    };
    HtmlTemplate(SeriesEditTemplate {
        nav: NavContext::new("admin", Some(&admin)),
        series,
        genres_joined,
        cover_url,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

pub async fn edit_series_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(series_id): Path<i64>,
    mut multipart: Multipart,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let back = format!("/admin/series/{series_id}/edit");
    let Some(series) = sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE id = ?")
        .bind(series_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
    else {
        return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response();
    };

    let mut csrf_token = String::new();
    let mut title = String::new();
    let mut alt_titles = String::new();
    let mut description = String::new();
    let mut year_str = String::new();
    let mut country = series.country.clone();
    let mut status = series.status.clone();
    let mut format = series.format.clone();
    let mut reading_direction = String::new();
    let mut default_mode = String::new();
    let mut age_rating = String::new();
    let mut author = String::new();
    let mut artist = String::new();
    let mut publisher = String::new();
    let mut magazine = String::new();
    let mut genres_raw = String::new();
    let mut cover_file: Option<RawUploadFile> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "cover" {
            let filename = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() && !filename.is_empty() {
                    cover_file = Some(RawUploadFile {
                        name: filename,
                        bytes: bytes.to_vec(),
                    });
                }
            }
            continue;
        }
        let val = field.text().await.unwrap_or_default();
        match name.as_str() {
            "title" => title = val.trim().to_string(),
            "alt_titles" => alt_titles = val.trim().to_string(),
            "description" => description = val.trim().to_string(),
            "year" => year_str = val.trim().to_string(),
            "country" if !val.trim().is_empty() => country = val.trim().to_string(),
            "status" => status = val.trim().to_string(),
            "format" => format = val.trim().to_string(),
            "reading_direction" => reading_direction = val.trim().to_string(),
            "default_mode" => default_mode = val.trim().to_string(),
            "age_rating" => age_rating = val.trim().to_string(),
            "author" => author = val.trim().to_string(),
            "artist" => artist = val.trim().to_string(),
            "publisher" => publisher = val.trim().to_string(),
            "magazine" => magazine = val.trim().to_string(),
            "genres" => genres_raw = val,
            "_csrf" => csrf_token = val.trim().to_string(),
            _ => {}
        }
    }

    if !verify_csrf_token(&admin, &csrf_token) {
        return forbidden_csrf();
    }
    if title.is_empty() {
        return redirect_err_to(&back, "Укажите название тайтла");
    }

    let clean_status = match status.as_str() {
        "completed" | "hiatus" => status,
        _ => "ongoing".to_string(),
    };
    let clean_format = match format.as_str() {
        "manhwa" | "comic" => format,
        _ => "manga".to_string(),
    };
    let clean_dir = match reading_direction.as_str() {
        "ltr" => "ltr",
        "rtl" => "rtl",
        _ => {
            if clean_format == "manga" {
                "rtl"
            } else {
                "ltr"
            }
        }
    };
    let clean_mode = match default_mode.as_str() {
        "single" | "feed" | "double" => default_mode.as_str(),
        _ => {
            if clean_format == "manhwa" {
                "feed"
            } else {
                "single"
            }
        }
    };
    let year: Option<i64> = year_str.parse().ok();
    let genres: Vec<String> = genres_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let genres_json = serde_json::to_string(&genres).unwrap_or_else(|_| "[]".to_string());

    let mut cover_path = series.cover_path.clone();
    if let Some(f) = cover_file {
        let media_dir = state.media_dir.clone();
        let slug_owned = series.slug.clone();
        let old_cover = cover_path.clone();
        match tokio::task::spawn_blocking(move || -> Result<String, String> {
            if media::allowed_image_ext(&f.name).is_none() {
                return Err("Обложка должна быть в формате jpg, png, webp или gif".to_string());
            }
            // Валидируем и пережимаем до перезаписи оригинала, чтобы битый файл не испортил старую обложку.
            let thumb_jpeg = thumbs::encode_cover_thumb_jpeg(&f.bytes)?;
            let rel = media::save_series_cover(&media_dir, &slug_owned, &f.name, &f.bytes)?;
            if let Err(err) = thumbs::write_cover_thumb_bytes(&media_dir, &rel, &thumb_jpeg) {
                if old_cover != rel {
                    let _ = fs::remove_file(media_dir.join(&rel));
                }
                return Err(err);
            }
            Ok(rel)
        })
        .await
        {
            Ok(Ok(rel)) => {
                let old_cover = cover_path.clone();
                cover_path = rel;
                if !old_cover.is_empty() && old_cover != cover_path {
                    let _ = fs::remove_file(state.media_dir.join(&old_cover));
                    if thumbs::thumb_rel_path(&old_cover) != thumbs::thumb_rel_path(&cover_path) {
                        thumbs::remove_thumb_for_cover(&state.media_dir, &old_cover);
                    }
                }
            }
            Ok(Err(err)) => return redirect_err_to(&back, &err),
            Err(_) => return redirect_err_to(&back, "Ошибка обработки обложки"),
        }
    }

    let finished = clean_status == "completed";
    let res = sqlx::query(
        "UPDATE series
         SET title = ?, alt_titles = ?, description = ?, year = ?, country = ?,
             status = ?, format = ?, reading_direction = ?, default_mode = ?,
             age_rating = ?, author = ?, artist = ?, publisher = ?, magazine = ?,
             genres_json = ?, cover_path = ?, finished = ?,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(&title)
    .bind(&alt_titles)
    .bind(&description)
    .bind(year)
    .bind(&country)
    .bind(&clean_status)
    .bind(&clean_format)
    .bind(clean_dir)
    .bind(clean_mode)
    .bind(&age_rating)
    .bind(&author)
    .bind(&artist)
    .bind(&publisher)
    .bind(&magazine)
    .bind(&genres_json)
    .bind(&cover_path)
    .bind(finished)
    .bind(series_id)
    .execute(&state.pool)
    .await;

    match res {
        Ok(_) => Redirect::to(&format!("{back}?ok=saved")).into_response(),
        Err(err) => redirect_err_to(&back, &format!("Ошибка сохранения тайтла: {err}")),
    }
}

#[derive(Template)]
#[template(path = "chapter_edit.html")]
struct ChapterEditTemplate {
    nav: NavContext,
    chapter: ChapterRow,
    series_title: String,
    notice_ok: String,
    notice_err: String,
}

pub async fn edit_chapter_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Query(q): Query<AdminQuery>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let Some(chapter) = fetch_chapter_view(&state, chapter_id).await else {
        return (StatusCode::NOT_FOUND, "Глава не найдена").into_response();
    };
    let series_title: Option<String> = sqlx::query_scalar("SELECT title FROM series WHERE id = ?")
        .bind(chapter.series_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let notice_ok = if q.ok == "saved" {
        "Изменения сохранены.".to_string()
    } else {
        String::new()
    };
    HtmlTemplate(ChapterEditTemplate {
        nav: NavContext::new("admin", Some(&admin)),
        chapter,
        series_title: series_title.unwrap_or_default(),
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

pub async fn edit_chapter_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let back = format!("/admin/chapters/{chapter_id}/edit");
    if fetch_chapter_view(&state, chapter_id).await.is_none() {
        return (StatusCode::NOT_FOUND, "Глава не найдена").into_response();
    }
    let Ok(number) = form.number.trim().replace(',', ".").parse::<f64>() else {
        return redirect_err_to(
            &back,
            "Укажите корректный номер главы (например, 1 или 12.5)",
        );
    };
    let status = match form.status.trim() {
        "published" => "published",
        "draft" => "draft",
        _ => "published",
    };
    let res = sqlx::query(
        "UPDATE chapters
         SET number = ?, label = ?, title = ?, translator = ?, status = ?,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(number)
    .bind(form.label.trim())
    .bind(form.title.trim())
    .bind(form.translator.trim())
    .bind(status)
    .bind(chapter_id)
    .execute(&state.pool)
    .await;

    match res {
        Ok(_) => Redirect::to(&format!("{back}?ok=saved")).into_response(),
        Err(err) => redirect_err_to(&back, &format!("Ошибка сохранения главы: {err}")),
    }
}

async fn fetch_chapter_view(state: &AppState, chapter_id: i64) -> Option<ChapterRow> {
    sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                '' AS first_page_path
         FROM chapters c
         WHERE c.id = ?",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()
}

async fn unique_slug(pool: &sqlx::SqlitePool, base: &str) -> String {
    let mut candidate = base.to_string();
    let mut suffix = 2u32;
    loop {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM series WHERE slug = ?")
            .bind(&candidate)
            .fetch_one(pool)
            .await
            .unwrap_or(0);
        if exists == 0 {
            return candidate;
        }
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
}

fn redirect_err(msg: &str) -> Response {
    redirect_err_to("/admin", msg)
}

pub(crate) fn url_encode(msg: &str) -> String {
    let mut encoded = String::with_capacity(msg.len() * 2);
    for b in msg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    encoded
}

pub async fn update_registration_settings(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<RegistrationSettingsForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let mode = RegistrationMode::parse(&form.registration_mode);
    if let Err(err) = set_setting(&state.pool, "registration_mode", mode.as_str()).await {
        return redirect_err(&format!("Не удалось сохранить настройку: {err}"));
    }
    Redirect::to("/admin?tab=settings&ok=settings").into_response()
}

pub async fn create_invite(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CreateInviteForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let max_uses = form
        .max_uses
        .trim()
        .parse::<i64>()
        .unwrap_or(1)
        .clamp(1, 100);
    let note: String = form.note.trim().chars().take(120).collect();
    let custom = form.custom_code.trim().to_uppercase();
    let code = if custom.is_empty() {
        let hex = random_hex(4).to_uppercase();
        format!("{}-{}", &hex[0..4], &hex[4..8])
    } else if custom.len() >= 4
        && custom.len() <= 32
        && custom
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        custom
    } else {
        return redirect_err("Код должен быть 4–32 символа (латиница, цифры, - или _)");
    };

    if let Err(err) = sqlx::query(
        "INSERT INTO invite_codes (code, created_by, max_uses, note) VALUES (?, ?, ?, ?)",
    )
    .bind(&code)
    .bind(admin.id)
    .bind(max_uses)
    .bind(&note)
    .execute(&state.pool)
    .await
    {
        return redirect_err(&format!("Не удалось создать инвайт: {err}"));
    }
    let msg = format!("Инвайт создан: {code}");
    Redirect::to(&format!(
        "/admin?tab=settings&ok=invite&msg={}",
        url_encode(&msg)
    ))
    .into_response()
}

pub async fn revoke_invite(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(code): Path<String>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let _ = sqlx::query(
        "UPDATE invite_codes
         SET revoked_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE UPPER(code) = UPPER(?) AND revoked_at IS NULL",
    )
    .bind(code.trim())
    .execute(&state.pool)
    .await;
    Redirect::to("/admin?tab=settings&ok=invite_revoked").into_response()
}

pub async fn update_site_flags(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<SiteFlagsForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let forum_val = if form.forum_enabled.is_some() {
        "1"
    } else {
        "0"
    };
    let threaded_val = if form.forum_threaded_replies.is_some() {
        "1"
    } else {
        "0"
    };
    let teams_val = if form.teams_enabled.is_some() {
        "1"
    } else {
        "0"
    };
    let team_create_val = if form.allow_user_team_creation.is_some() {
        "1"
    } else {
        "0"
    };
    let branches_val = if form.translation_branches_enabled.is_some() {
        "1"
    } else {
        "0"
    };
    let team_series_val = if form.teams_can_create_series.is_some() {
        "1"
    } else {
        "0"
    };
    let team_chapters_val = if form.teams_can_upload_chapters.is_some() {
        "1"
    } else {
        "0"
    };
    let team_series_limit = form
        .team_series_limit_day
        .trim()
        .parse::<i64>()
        .unwrap_or(2)
        .clamp(0, 100)
        .to_string();
    let team_chapters_limit = form
        .team_chapters_limit_day
        .trim()
        .parse::<i64>()
        .unwrap_or(10)
        .clamp(0, 500)
        .to_string();
    let max_images = form
        .forum_max_images
        .trim()
        .parse::<i64>()
        .unwrap_or(5)
        .clamp(0, 10)
        .to_string();
    let gif_val = if form.allow_forum_comment_gifs.is_some() {
        "1"
    } else {
        "0"
    };
    let user_cats_val = if form.allow_user_forum_categories.is_some() {
        "1"
    } else {
        "0"
    };
    let cat_approval_val = if form.forum_category_require_approval.is_some() {
        "1"
    } else {
        "0"
    };
    let cat_day = form
        .forum_category_limit_day
        .trim()
        .parse::<i64>()
        .unwrap_or(1)
        .clamp(1, 20)
        .to_string();
    let cat_week = form
        .forum_category_limit_week
        .trim()
        .parse::<i64>()
        .unwrap_or(3)
        .clamp(1, 50)
        .to_string();
    let _ = set_setting(&state.pool, "forum_enabled", forum_val).await;
    let _ = set_setting(&state.pool, "forum_threaded_replies", threaded_val).await;
    let _ = set_setting(&state.pool, "forum_max_images", &max_images).await;
    let _ = set_setting(&state.pool, "allow_forum_comment_gifs", gif_val).await;
    let _ = set_setting(&state.pool, "allow_user_forum_categories", user_cats_val).await;
    let _ = set_setting(
        &state.pool,
        "forum_category_require_approval",
        cat_approval_val,
    )
    .await;
    let _ = set_setting(&state.pool, "forum_category_limit_day", &cat_day).await;
    let _ = set_setting(&state.pool, "forum_category_limit_week", &cat_week).await;
    let _ = set_setting(&state.pool, "teams_enabled", teams_val).await;
    let _ = set_setting(&state.pool, "allow_user_team_creation", team_create_val).await;
    let _ = set_setting(&state.pool, "translation_branches_enabled", branches_val).await;
    let _ = set_setting(&state.pool, "teams_can_create_series", team_series_val).await;
    let _ = set_setting(&state.pool, "teams_can_upload_chapters", team_chapters_val).await;
    let _ = set_setting(&state.pool, "team_series_limit_day", &team_series_limit).await;
    let _ = set_setting(&state.pool, "team_chapters_limit_day", &team_chapters_limit).await;
    state.refresh_feature_flags().await;
    Redirect::to("/admin?tab=settings&ok=flags").into_response()
}

pub async fn create_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<ForumCategoryForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let name = form.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Redirect::to(&format!(
            "/admin?tab=forum&err={}",
            url_encode("Название категории: 1–64 символа")
        ))
        .into_response();
    }
    let raw_slug = if form.slug.trim().is_empty() {
        media::slugify(name)
    } else {
        media::slugify(&form.slug)
    };
    let slug = if raw_slug.is_empty() {
        format!("cat-{}", random_hex(3))
    } else {
        raw_slug
    };
    let description: String = form.description.trim().chars().take(240).collect();
    let sort_order = form.sort_order.trim().parse::<i64>().unwrap_or(0);
    let locked = if form.locked.is_some() { 1i64 } else { 0i64 };

    if let Err(err) = sqlx::query(
        "INSERT INTO forum_categories (slug, name, description, sort_order, locked)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&slug)
    .bind(name)
    .bind(&description)
    .bind(sort_order)
    .bind(locked)
    .execute(&state.pool)
    .await
    {
        return Redirect::to(&format!(
            "/admin?tab=forum&err={}",
            url_encode(&format!("Не удалось создать категорию: {err}"))
        ))
        .into_response();
    }
    Redirect::to("/admin?tab=forum&ok=category").into_response()
}

pub async fn update_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<ForumCategoryForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let name = form.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Redirect::to(&format!(
            "/admin?tab=forum&err={}",
            url_encode("Название категории: 1–64 символа")
        ))
        .into_response();
    }
    let description: String = form.description.trim().chars().take(240).collect();
    let sort_order = form.sort_order.trim().parse::<i64>().unwrap_or(0);
    let locked = if form.locked.is_some() { 1i64 } else { 0i64 };
    let _ = sqlx::query(
        "UPDATE forum_categories
         SET name = ?, description = ?, sort_order = ?, locked = ?
         WHERE id = ?",
    )
    .bind(name)
    .bind(&description)
    .bind(sort_order)
    .bind(locked)
    .bind(id)
    .execute(&state.pool)
    .await;
    Redirect::to("/admin?tab=forum&ok=category_saved").into_response()
}

pub async fn delete_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&admin, &form._csrf) {
        return forbidden_csrf();
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM forum_topics WHERE category_id = ?")
        .bind(id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    if count > 0 {
        return Redirect::to(&format!(
            "/admin?tab=forum&err={}",
            url_encode("В категории есть темы — сначала удалите их или закройте категорию")
        ))
        .into_response();
    }
    let _ = sqlx::query("DELETE FROM forum_categories WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await;
    Redirect::to("/admin?tab=forum&ok=category_deleted").into_response()
}

fn redirect_err_to(back: &str, msg: &str) -> Response {
    let encoded = url_encode(msg);
    Redirect::to(&format!("{back}?err={encoded}")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_user(id: i64, role: &str) -> AuthUser {
        AuthUser {
            id,
            username: format!("u{id}"),
            display_name: format!("u{id}"),
            bio: String::new(),
            role: role.to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: None,
            csrf_token: "csrf".to_string(),
            unread_notifications: 0,
        }
    }

    #[tokio::test]
    async fn can_upload_to_series_enforces_admin_and_team_roles_without_mod() {
        let pool = crate::db::init_pool("sqlite::memory:").await.expect("db");
        let state = AppState {
            pool: pool.clone(),
            media_dir: std::env::temp_dir().join("mrv-admin-rbac-unused"),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: String::new(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: std::sync::Arc::default(),
            forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        };

        let admin_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('adm', 'h', 'admin') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let mod_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('modu', 'h', 'mod') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let owner_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('own', 'h', 'user') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let editor_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('edt', 'h', 'user') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let member_id: i64 = sqlx::query_scalar(
            "INSERT INTO users (username, password_hash, role) VALUES ('mem', 'h', 'user') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let series_id: i64 = sqlx::query_scalar(
            "INSERT INTO series (slug, title) VALUES ('s-test', 'Test Series') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let team_id: i64 = sqlx::query_scalar(
            "INSERT INTO teams (slug, name, owner_id) VALUES ('t1', 'Team 1', ?) RETURNING id",
        )
        .bind(owner_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO team_members (team_id, user_id, role) VALUES (?, ?, 'owner'), (?, ?, 'editor'), (?, ?, 'member')")
            .bind(team_id)
            .bind(owner_id)
            .bind(team_id)
            .bind(editor_id)
            .bind(team_id)
            .bind(member_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO team_series (team_id, series_id) VALUES (?, ?)")
            .bind(team_id)
            .bind(series_id)
            .execute(&pool)
            .await
            .unwrap();

        assert!(!can_upload_to_series(&state, None, series_id).await);
        assert!(can_upload_to_series(&state, Some(&mk_user(admin_id, "admin")), series_id).await);
        assert!(!can_upload_to_series(&state, Some(&mk_user(mod_id, "mod")), series_id).await);
        assert!(can_upload_to_series(&state, Some(&mk_user(owner_id, "user")), series_id).await);
        assert!(can_upload_to_series(&state, Some(&mk_user(editor_id, "user")), series_id).await);
        assert!(!can_upload_to_series(&state, Some(&mk_user(member_id, "user")), series_id).await);

        // Заблокированная команда теряет право загрузки
        sqlx::query("UPDATE teams SET banned_at = '2026-12-20T00:00:00Z' WHERE id = ?")
            .bind(team_id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(!can_upload_to_series(&state, Some(&mk_user(owner_id, "user")), series_id).await);

        // Разбаним и проверим флаг teams_can_upload_chapters
        sqlx::query("UPDATE teams SET banned_at = NULL WHERE id = ?")
            .bind(team_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT OR REPLACE INTO site_settings (key, value) VALUES ('teams_can_upload_chapters', '0')",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(can_upload_to_series(&state, Some(&mk_user(admin_id, "admin")), series_id).await);
        assert!(!can_upload_to_series(&state, Some(&mk_user(owner_id, "user")), series_id).await);
        assert!(!can_upload_to_series(&state, Some(&mk_user(editor_id, "user")), series_id).await);
    }
}
