use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use crate::auth::{AuthUser, OptionalUser};
use crate::models::{
    ChapterRow, PageRow, ReaderChapterRef, ReaderChaptersIndex, ReaderManifest, ReaderPage,
    SeriesRow,
};
use crate::routes::AppState;

#[derive(Deserialize, Default)]
pub struct SeriesChaptersQuery {
    #[serde(default)]
    pub team: String,
}

async fn branches_enabled(state: &AppState) -> bool {
    crate::db::get_setting(&state.pool, "translation_branches_enabled", "0").await == "1"
}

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
            tracing::error!("reader_api: ошибка БД: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Внутренняя ошибка сервера")
                .into_response();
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
            tracing::error!("reader_api: ошибка БД: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Внутренняя ошибка сервера",
            )
                .into_response();
        }
    };

    let page_rows = match sqlx::query_as::<_, PageRow>(
        "SELECT page_index, file_path, width, height
         FROM chapter_pages
         WHERE chapter_id = ?
         ORDER BY page_index ASC",
    )
    .bind(chapter.id)
    .fetch_all(&state.pool)
    .await
    {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!(
                "chapter_manifest: ошибка чтения страниц главы {}: {err}",
                chapter.id
            );
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Внутренняя ошибка сервера",
            )
                .into_response();
        }
    };

    let pages = page_rows
        .into_iter()
        .map(|p| ReaderPage {
            url: format!("/media/{}", p.file_path.trim_start_matches('/')),
            width: p.width.and_then(|v| u32::try_from(v).ok()),
            height: p.height.and_then(|v| u32::try_from(v).ok()),
        })
        .collect();

    let chapters_url = if branches_enabled(&state).await {
        let team_id: Option<i64> = sqlx::query_scalar("SELECT team_id FROM chapters WHERE id = ?")
            .bind(chapter.id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
        match team_id {
            Some(tid) => {
                let team_slug: Option<String> =
                    sqlx::query_scalar("SELECT slug FROM teams WHERE id = ?")
                        .bind(tid)
                        .fetch_optional(&state.pool)
                        .await
                        .ok()
                        .flatten();
                match team_slug {
                    Some(slug) => {
                        format!("/api/series/{}/chapters.json?team={slug}", series.slug)
                    }
                    None => format!("/api/series/{}/chapters.json?team={tid}", series.slug),
                }
            }
            None => format!("/api/series/{}/chapters.json?team=site", series.slug),
        }
    } else {
        format!("/api/series/{}/chapters.json", series.slug)
    };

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
        chapters_url,
        pages,
    })
    .into_response()
}

/// GET /api/series/{slug}/chapters.json
/// Порядок строго по возрастанию номера (чтобы next_chapter() в <manga-reader> вёл к следующей главе).
/// При включённом `translation_branches_enabled` параметр `?team={slug|id|site}` изолирует читаемую ветку.
pub async fn series_chapters(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<SeriesChaptersQuery>,
) -> Response {
    let series = match sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "Серия не найдена").into_response(),
        Err(err) => {
            tracing::error!("reader_api: ошибка БД: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Внутренняя ошибка сервера",
            )
                .into_response();
        }
    };

    let team_param = query.team.trim();
    let rows = if branches_enabled(&state).await && !team_param.is_empty() {
        if team_param == "site" {
            sqlx::query_as::<_, ChapterRow>(
                "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                        0 AS page_count,
                        COALESCE((SELECT p.file_path FROM chapter_pages p
                                  WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '') AS first_page_path
                 FROM chapters c
                 WHERE c.series_id = ? AND c.status = 'published' AND c.team_id IS NULL
                 ORDER BY c.number ASC, c.id ASC",
            )
            .bind(series.id)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default()
        } else {
            let team_id: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM teams WHERE slug = ? OR CAST(id AS TEXT) = ? LIMIT 1",
            )
            .bind(team_param)
            .bind(team_param)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
            match team_id {
                Some(tid) => sqlx::query_as::<_, ChapterRow>(
                    "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                            0 AS page_count,
                            COALESCE((SELECT p.file_path FROM chapter_pages p
                                      WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '') AS first_page_path
                     FROM chapters c
                     WHERE c.series_id = ? AND c.status = 'published' AND c.team_id = ?
                     ORDER BY c.number ASC, c.id ASC",
                )
                .bind(series.id)
                .bind(tid)
                .fetch_all(&state.pool)
                .await
                .unwrap_or_default(),
                None => Vec::new(),
            }
        }
    } else {
        sqlx::query_as::<_, ChapterRow>(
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
        .unwrap_or_default()
    };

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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    async fn test_state() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("sqlite memory");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");
        AppState {
            pool,
            media_dir: std::path::PathBuf::from("."),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: String::new(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: Arc::default(),
            forum_enabled: Arc::new(AtomicBool::new(true)),
            forum_threaded_replies: Arc::new(AtomicBool::new(false)),
            teams_enabled: Arc::new(AtomicBool::new(true)),
        }
    }

    #[tokio::test]
    async fn reader_chapters_isolate_branches_when_enabled() {
        let state = test_state().await;
        sqlx::query("INSERT INTO series (id, slug, title) VALUES (1, 'duo', 'Дуо')")
            .execute(&state.pool)
            .await
            .expect("series");
        sqlx::query(
            "INSERT INTO teams (id, slug, name) VALUES (10, 'team-a', 'Команда А'), (20, 'team-b', 'Команда Б')",
        )
        .execute(&state.pool)
        .await
        .expect("teams");
        sqlx::query(
            "INSERT INTO chapters (id, series_id, team_id, number, label, status)
             VALUES
               (101, 1, 10, 1.0, 'A1', 'published'),
               (102, 1, 10, 2.0, 'A2', 'published'),
               (201, 1, 20, 1.0, 'B1', 'published'),
               (301, 1, NULL, 1.0, 'S1', 'published')",
        )
        .execute(&state.pool)
        .await
        .expect("chapters");

        // Branches disabled by default -> all 4 chapters and plain chapters_url.
        let m_off = chapter_manifest(State(state.clone()), OptionalUser(None), Path(101)).await;
        let m_off_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(m_off.into_body(), usize::MAX).await.expect("body"))
                .expect("json");
        assert_eq!(m_off_json["chaptersUrl"], "/api/series/duo/chapters.json");

        let idx_off = series_chapters(
            State(state.clone()),
            Path("duo".to_string()),
            Query(SeriesChaptersQuery {
                team: "team-a".to_string(),
            }),
        )
        .await;
        let idx_off_json: serde_json::Value = serde_json::from_slice(
            &to_bytes(idx_off.into_body(), usize::MAX)
                .await
                .expect("body"),
        )
        .expect("json");
        assert_eq!(idx_off_json["chapters"].as_array().unwrap().len(), 4);

        // Enable branches -> manifest scopes chaptersUrl to team-a and list filters strictly.
        sqlx::query("INSERT OR REPLACE INTO site_settings (key, value) VALUES ('translation_branches_enabled', '1')")
            .execute(&state.pool)
            .await
            .expect("enable");

        let m_on = chapter_manifest(State(state.clone()), OptionalUser(None), Path(101)).await;
        let m_on_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(m_on.into_body(), usize::MAX).await.expect("body"))
                .expect("json");
        assert_eq!(
            m_on_json["chaptersUrl"],
            "/api/series/duo/chapters.json?team=team-a"
        );

        let idx_a = series_chapters(
            State(state.clone()),
            Path("duo".to_string()),
            Query(SeriesChaptersQuery {
                team: "team-a".to_string(),
            }),
        )
        .await;
        let idx_a_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(idx_a.into_body(), usize::MAX).await.expect("body"))
                .expect("json");
        assert_eq!(idx_a_json["chapters"].as_array().unwrap().len(), 2);

        let idx_site = series_chapters(
            State(state),
            Path("duo".to_string()),
            Query(SeriesChaptersQuery {
                team: "site".to_string(),
            }),
        )
        .await;
        let idx_site_json: serde_json::Value = serde_json::from_slice(
            &to_bytes(idx_site.into_body(), usize::MAX)
                .await
                .expect("body"),
        )
        .expect("json");
        assert_eq!(idx_site_json["chapters"].as_array().unwrap().len(), 1);
        assert_eq!(idx_site_json["chapters"][0]["label"], "S1");
    }
}
