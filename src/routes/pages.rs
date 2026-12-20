use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{AuthUser, NavContext, OptionalUser};
use crate::models::{format_chapter_number, SeriesCatalogRow, SeriesRow};
use crate::routes::{AppState, HtmlTemplate};
use crate::thumbs;

#[derive(Deserialize, Default)]
pub struct CatalogQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Template)]
#[template(path = "catalog.html")]
struct CatalogTemplate {
    nav: NavContext,
    q: String,
    format: String,
    status: String,
    series: Vec<SeriesCatalogRow>,
}

pub async fn catalog(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let pattern = format!("%{}%", query.q.trim());
    let rows = sqlx::query_as::<_, SeriesCatalogRow>(
        "SELECT s.id, s.slug, s.title, s.year, s.status, s.format, s.cover_path,
                (SELECT COUNT(*) FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published') AS chapter_count
         FROM series s
         WHERE (? = '%%' OR s.title LIKE ? OR s.alt_titles LIKE ? OR s.author LIKE ?)
           AND (? = '' OR s.format = ?)
           AND (? = '' OR s.status = ?)
         ORDER BY s.updated_at DESC, s.id DESC",
    )
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(query.format.trim())
    .bind(query.format.trim())
    .bind(query.status.trim())
    .bind(query.status.trim())
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut series) => {
            for item in &mut series {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(CatalogTemplate {
                nav: NavContext::new("catalog", user.as_ref()),
                q: query.q,
                format: query.format,
                status: query.status,
                series,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения каталога: {err}"),
        )
            .into_response(),
    }
}

#[derive(FromRow)]
struct DetailChapterDb {
    id: i64,
    number: f64,
    label: String,
    title: String,
    translator: String,
    created_at: String,
    page_count: i64,
    is_read: bool,
}

impl DetailChapterDb {
    fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    fn short_date(&self) -> &str {
        self.created_at.get(..10).unwrap_or(&self.created_at)
    }
}

pub struct DetailChapterView {
    pub id: i64,
    pub label: String,
    pub title: String,
    pub translator: String,
    pub date: String,
    pub page_count: i64,
    pub is_read: bool,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
    nav: NavContext,
    series: SeriesRow,
    cover_url: String,
    status_label: &'static str,
    format_label: &'static str,
    genres: Vec<String>,
    chapters: Vec<DetailChapterView>,
    primary_chapter_id: Option<i64>,
    primary_chapter_cta: String,
    lib_status: String,
    user_rating: i64,
}

pub async fn series_detail(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
) -> Response {
    let series = match sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка БД: {err}"),
            )
                .into_response()
        }
    };

    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let chapters_raw = sqlx::query_as::<_, DetailChapterDb>(
        "SELECT c.id, c.number, c.label, c.title, c.translator, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                EXISTS(SELECT 1 FROM reading_progress rp
                       WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
         FROM chapters c
         WHERE c.series_id = ? AND c.status = 'published'
         ORDER BY c.number DESC, c.id DESC",
    )
    .bind(viewer_id)
    .bind(series.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let total = chapters_raw.len();
    let read_count = chapters_raw.iter().filter(|c| c.is_read).count();
    let primary_index = if read_count > 0 && read_count < total {
        // Продолжаем с первой непрочитанной главы по возрастанию номера.
        chapters_raw.iter().rposition(|c| !c.is_read)
    } else {
        // Иначе предлагаем начать с первой главы (последняя в списке по убыванию).
        total.checked_sub(1)
    };

    let primary_chapter_id = primary_index.map(|i| chapters_raw[i].id);
    let primary_chapter_cta = match primary_index.map(|i| &chapters_raw[i]) {
        Some(ch) if read_count > 0 && read_count < total => {
            format!("Продолжить · {}", ch.display_label())
        }
        Some(ch) => format!("Читать · {}", ch.display_label()),
        None => String::new(),
    };

    let chapters = chapters_raw
        .into_iter()
        .map(|c| DetailChapterView {
            id: c.id,
            label: c.display_label(),
            title: c.title.clone(),
            translator: c.translator.clone(),
            date: c.short_date().to_string(),
            page_count: c.page_count,
            is_read: c.is_read,
        })
        .collect();

    let (lib_status, user_rating) = match user.as_ref() {
        Some(u) => sqlx::query_as::<_, (String, Option<i64>)>(
            "SELECT status, rating FROM library_entries WHERE user_id = ? AND series_id = ?",
        )
        .bind(u.id)
        .bind(series.id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .map(|(s, r)| (s, r.unwrap_or(0)))
        .unwrap_or_else(|| (String::new(), 0)),
        None => (String::new(), 0),
    };

    let cover_url = thumbs::cover_original_url(&state.media_dir, &series.cover_path);
    let status_label = series.status_label();
    let format_label = series.format_label();
    let genres = series.genres();
    let nav = NavContext::new("catalog", user.as_ref());

    HtmlTemplate(DetailTemplate {
        nav,
        series,
        cover_url,
        status_label,
        format_label,
        genres,
        chapters,
        primary_chapter_id,
        primary_chapter_cta,
        lib_status,
        user_rating,
    })
    .into_response()
}

#[derive(Template)]
#[template(path = "read.html")]
struct ReadTemplate {
    chapter_id: i64,
    chapter_label: String,
    chapter_title: String,
    series_slug: String,
    series_title: String,
    first_page_url: String,
    is_logged_in: bool,
    user_id: i64,
    csrf_token: String,
}

fn safe_media_preload_url(raw_path: &str) -> String {
    let rel = raw_path.trim().trim_start_matches('/');
    if rel.is_empty()
        || rel.contains('\\')
        || rel.contains(':')
        || rel.contains('?')
        || rel.contains('#')
        || rel.bytes().any(|b| b.is_ascii_control())
        || rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return String::new();
    }
    format!("/media/{rel}")
}

pub async fn read_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
) -> Response {
    let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let row = sqlx::query_as::<_, (i64, f64, String, String, String, String, String, String)>(
        "SELECT c.id, c.number, c.label, c.title, s.slug, s.title, c.status,
                COALESCE((SELECT p.file_path FROM chapter_pages p
                          WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '')
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.id = ?",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await;

    match row {
        Ok(Some((
            id,
            number,
            label,
            ch_title,
            series_slug,
            series_title,
            status,
            first_page_path,
        ))) => {
            if status != "published" && !is_admin {
                return (StatusCode::NOT_FOUND, "Глава не найдена").into_response();
            }
            let chapter_label = if !label.trim().is_empty() {
                label
            } else {
                format!("Глава {}", format_chapter_number(number))
            };
            let first_page_url = safe_media_preload_url(&first_page_path);
            let is_logged_in = user.is_some();
            let user_id = user.as_ref().map(|u| u.id).unwrap_or(0);
            let csrf_token = user
                .as_ref()
                .map(|u| u.csrf_token.clone())
                .unwrap_or_default();
            HtmlTemplate(ReadTemplate {
                chapter_id: id,
                chapter_label,
                chapter_title: ch_title,
                series_slug,
                series_title,
                first_page_url,
                is_logged_in,
                user_id,
                csrf_token,
            })
            .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "Глава не найдена").into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка БД: {err}"),
        )
            .into_response(),
    }
}

/* ---------- Библиотека пользователя ---------- */

#[derive(Deserialize, Default)]
pub struct LibraryQuery {
    #[serde(default)]
    pub tab: String,
}

#[derive(Debug, FromRow)]
pub struct LibraryCardRow {
    pub slug: String,
    pub title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub lib_status: String,
    pub total_chapters: i64,
    pub read_chapters: i64,
}

impl LibraryCardRow {
    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn unread(&self) -> i64 {
        (self.total_chapters - self.read_chapters).max(0)
    }

    pub fn initial(&self) -> String {
        self.title
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_string())
    }

    pub fn status_label(&self) -> &'static str {
        match self.lib_status.as_str() {
            "reading" => "Читаю",
            "planned" => "В планах",
            "completed" => "Прочитано",
            _ => "",
        }
    }
}

#[derive(Template)]
#[template(path = "library.html")]
struct LibraryTemplate {
    nav: NavContext,
    tab: &'static str,
    items: Vec<LibraryCardRow>,
}

pub async fn library(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<LibraryQuery>,
) -> Response {
    let Some(user) = user.as_ref() else {
        return Redirect::to("/login?next=/library").into_response();
    };
    let tab = match q.tab.trim() {
        "reading" => "reading",
        "planned" => "planned",
        "completed" => "completed",
        _ => "all",
    };

    let rows = sqlx::query_as::<_, LibraryCardRow>(
        "SELECT s.slug, s.title, s.cover_path, le.status AS lib_status,
                (SELECT COUNT(*) FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published') AS total_chapters,
                (SELECT COUNT(*) FROM chapters c
                 JOIN reading_progress rp ON rp.chapter_id = c.id AND rp.user_id = ?
                 WHERE c.series_id = s.id AND c.status = 'published' AND rp.is_read = 1) AS read_chapters
         FROM library_entries le
         JOIN series s ON s.id = le.series_id
         WHERE le.user_id = ? AND (? = 'all' OR le.status = ?)
         ORDER BY le.updated_at DESC, s.id DESC",
    )
    .bind(user.id)
    .bind(user.id)
    .bind(tab)
    .bind(tab)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(LibraryTemplate {
                nav: NavContext::new("library", Some(user)),
                tab,
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения библиотеки: {err}"),
        )
            .into_response(),
    }
}

/* ---------- Обновления (последние опубликованные главы) ---------- */

#[derive(Debug, FromRow)]
pub struct UpdateRow {
    pub chapter_id: i64,
    pub number: f64,
    pub label: String,
    pub chapter_title: String,
    pub created_at: String,
    pub series_slug: String,
    pub series_title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub is_read: bool,
}

impl UpdateRow {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn short_date(&self) -> &str {
        self.created_at.get(..10).unwrap_or(&self.created_at)
    }

    pub fn read_url(&self) -> String {
        format!("/read/{}", self.chapter_id)
    }
}

#[derive(Template)]
#[template(path = "updates.html")]
struct UpdatesTemplate {
    nav: NavContext,
    items: Vec<UpdateRow>,
}

pub async fn updates(State(state): State<AppState>, OptionalUser(user): OptionalUser) -> Response {
    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let rows = sqlx::query_as::<_, UpdateRow>(
        "SELECT c.id AS chapter_id, c.number, c.label, c.title AS chapter_title, c.created_at,
                s.slug AS series_slug, s.title AS series_title, s.cover_path,
                EXISTS(SELECT 1 FROM reading_progress rp
                       WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.status = 'published'
         ORDER BY c.created_at DESC, c.id DESC
         LIMIT 60",
    )
    .bind(viewer_id)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(UpdatesTemplate {
                nav: NavContext::new("updates", user.as_ref()),
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения обновлений: {err}"),
        )
            .into_response(),
    }
}

/* ---------- История чтения ---------- */

#[derive(Debug, FromRow)]
pub struct HistoryRow {
    pub chapter_id: i64,
    pub number: f64,
    pub label: String,
    pub series_slug: String,
    pub series_title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub page: i64,
    pub total_pages: i64,
    pub is_read: bool,
    pub updated_at: String,
}

impl HistoryRow {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn progress_pct(&self) -> i64 {
        if self.is_read {
            100
        } else if self.total_pages > 0 {
            (self.page * 100 / self.total_pages).clamp(0, 100)
        } else {
            0
        }
    }

    pub fn short_time(&self) -> String {
        let iso = &self.updated_at;
        if iso.len() >= 16 {
            format!("{} {}", &iso[..10], &iso[11..16])
        } else {
            iso.clone()
        }
    }

    pub fn read_url(&self) -> String {
        format!("/read/{}", self.chapter_id)
    }
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryTemplate {
    nav: NavContext,
    items: Vec<HistoryRow>,
}

pub async fn history(State(state): State<AppState>, OptionalUser(user): OptionalUser) -> Response {
    let Some(user) = user.as_ref() else {
        return Redirect::to("/login?next=/history").into_response();
    };
    let rows = sqlx::query_as::<_, HistoryRow>(
        "SELECT c.id AS chapter_id, c.number, c.label,
                s.slug AS series_slug, s.title AS series_title, s.cover_path,
                rp.page, rp.is_read, rp.updated_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS total_pages
         FROM reading_progress rp
         JOIN chapters c ON c.id = rp.chapter_id
         JOIN series s ON s.id = c.series_id
         WHERE rp.user_id = ?
         ORDER BY rp.updated_at DESC
         LIMIT 50",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(HistoryTemplate {
                nav: NavContext::new("history", Some(user)),
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения истории: {err}"),
        )
            .into_response(),
    }
}
