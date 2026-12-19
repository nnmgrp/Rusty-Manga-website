use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::models::{ChapterRow, SeriesCatalogRow, SeriesRow};
use crate::routes::{AppState, HtmlTemplate};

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
    active_nav: &'static str,
    q: String,
    format: String,
    status: String,
    series: Vec<SeriesCatalogRow>,
}

pub async fn catalog(State(state): State<AppState>, Query(query): Query<CatalogQuery>) -> Response {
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
        Ok(series) => HtmlTemplate(CatalogTemplate {
            active_nav: "catalog",
            q: query.q,
            format: query.format,
            status: query.status,
            series,
        })
        .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения каталога: {err}"),
        )
            .into_response(),
    }
}

pub struct DetailChapterView {
    pub id: i64,
    pub label: String,
    pub title: String,
    pub translator: String,
    pub date: String,
    pub page_count: i64,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
    active_nav: &'static str,
    series: SeriesRow,
    cover_url: String,
    status_label: &'static str,
    format_label: &'static str,
    genres: Vec<String>,
    chapters: Vec<DetailChapterView>,
    first_chapter_id: Option<i64>,
    first_chapter_label: String,
}

pub async fn series_detail(State(state): State<AppState>, Path(slug): Path<String>) -> Response {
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

    let chapters_raw = sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                COALESCE((SELECT p.file_path FROM chapter_pages p
                          WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '') AS first_page_path
         FROM chapters c
         WHERE c.series_id = ? AND c.status = 'published'
         ORDER BY c.number DESC, c.id DESC",
    )
    .bind(series.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let first_ch = chapters_raw.last();
    let first_chapter_id = first_ch.map(|c| c.id);
    let first_chapter_label = first_ch.map(|c| c.display_label()).unwrap_or_default();

    let chapters = chapters_raw
        .into_iter()
        .map(|c| DetailChapterView {
            id: c.id,
            label: c.display_label(),
            title: c.title.clone(),
            translator: c.translator.clone(),
            date: c.short_date().to_string(),
            page_count: c.page_count,
        })
        .collect();

    let cover_url = series.cover_url();
    let status_label = series.status_label();
    let format_label = series.format_label();
    let genres = series.genres();

    HtmlTemplate(DetailTemplate {
        active_nav: "catalog",
        series,
        cover_url,
        status_label,
        format_label,
        genres,
        chapters,
        first_chapter_id,
        first_chapter_label,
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
}

pub async fn read_chapter(State(state): State<AppState>, Path(chapter_id): Path<i64>) -> Response {
    let row = sqlx::query_as::<_, (i64, f64, String, String, String, String)>(
        "SELECT c.id, c.number, c.label, c.title, s.slug, s.title
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.id = ?",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await;

    match row {
        Ok(Some((id, number, label, ch_title, series_slug, series_title))) => {
            let chapter_label = if !label.trim().is_empty() {
                label
            } else {
                format!("Глава {}", crate::models::format_chapter_number(number))
            };
            HtmlTemplate(ReadTemplate {
                chapter_id: id,
                chapter_label,
                chapter_title: ch_title,
                series_slug,
                series_title,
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
