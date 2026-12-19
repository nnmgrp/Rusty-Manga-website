use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::auth::{AuthUser, OptionalUser};
use crate::models::{
    ChapterRow, PageRow, ReaderChapterRef, ReaderChaptersIndex, ReaderManifest, ReaderPage,
    SeriesRow,
};
use crate::routes::AppState;

/// GET /api/chapters/{id}/manifest.json
pub async fn chapter_manifest(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
) -> Response {
    let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let chapter = match sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                0 AS page_count, '' AS first_page_path
         FROM chapters c
         WHERE c.id = ?",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await
    {
        Ok(Some(ch)) => ch,
        Ok(None) => return (StatusCode::NOT_FOUND, "Глава не найдена").into_response(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка БД: {err}"),
            )
                .into_response()
        }
    };

    if chapter.status != "published" && !is_admin {
        return (StatusCode::NOT_FOUND, "Глава не найдена").into_response();
    }

    let series = match sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE id = ?")
        .bind(chapter.series_id)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "Серия не найдена").into_response(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка БД: {err}"),
            )
                .into_response()
        }
    };

    let page_rows = sqlx::query_as::<_, PageRow>(
        "SELECT page_index, file_path, width, height
         FROM chapter_pages
         WHERE chapter_id = ?
         ORDER BY page_index ASC",
    )
    .bind(chapter.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let pages = page_rows
        .into_iter()
        .map(|p| ReaderPage {
            url: format!("/media/{}", p.file_path.trim_start_matches('/')),
            width: p.width.and_then(|v| u32::try_from(v).ok()),
            height: p.height.and_then(|v| u32::try_from(v).ok()),
        })
        .collect();

    let chapter_label = chapter.display_label();
    let title = if chapter.title.trim().is_empty() {
        chapter_label.clone()
    } else {
        chapter.title.clone()
    };

    Json(ReaderManifest {
        id: chapter.id.to_string(),
        series_id: series.id.to_string(),
        series: series.title,
        title,
        chapter_label,
        reading_direction: series.reading_direction,
        default_mode: series.default_mode,
        cover_alone: true,
        chapters_url: format!("/api/series/{}/chapters.json", series.slug),
        pages,
    })
    .into_response()
}

/// GET /api/series/{slug}/chapters.json
/// Порядок строго по возрастанию номера (чтобы next_chapter() в <manga-reader> вёл к следующей главе).
pub async fn series_chapters(State(state): State<AppState>, Path(slug): Path<String>) -> Response {
    let series = match sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "Серия не найдена").into_response(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка БД: {err}"),
            )
                .into_response()
        }
    };

    let rows = sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                0 AS page_count,
                COALESCE((SELECT p.file_path FROM chapter_pages p
                          WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '') AS first_page_path
         FROM chapters c
         WHERE c.series_id = ? AND c.status = 'published'
         ORDER BY c.number ASC, c.id ASC",
    )
    .bind(series.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let fallback_cover = series.cover_url();
    let chapters = rows
        .into_iter()
        .map(|c| {
            let label = c.display_label();
            let cover = if !c.first_page_path.is_empty() {
                Some(format!(
                    "/media/{}",
                    c.first_page_path.trim_start_matches('/')
                ))
            } else if !fallback_cover.is_empty() {
                Some(fallback_cover.clone())
            } else {
                None
            };
            ReaderChapterRef {
                label,
                title: c.title,
                url: format!("/api/chapters/{}/manifest.json", c.id),
                cover,
            }
        })
        .collect();

    Json(ReaderChaptersIndex {
        chapters,
        finished: series.finished,
    })
    .into_response()
}
