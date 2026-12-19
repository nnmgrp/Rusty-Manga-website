use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{verify_csrf_header, verify_csrf_token, OptionalUser};
use crate::routes::AppState;

/// POST /api/progress { chapterId, page, pages?, finished? }
pub async fn save_progress(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(user) = user else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "unauthorized" })),
        )
            .into_response();
    };
    if !verify_csrf_header(&user, &headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "bad_csrf" })),
        )
            .into_response();
    }

    let chapter_id = match body.get("chapterId") {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    let Some(chapter_id) = chapter_id else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "bad_chapter" })),
        )
            .into_response();
    };

    let page = body.get("page").and_then(Value::as_i64).unwrap_or(1).max(1);
    let pages = body.get("pages").and_then(Value::as_i64).unwrap_or(0);
    let finished = body
        .get("finished")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_read = finished || (pages > 0 && page >= pages);

    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    if exists == 0 {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "not_found" })),
        )
            .into_response();
    }

    let _ = sqlx::query(
        "INSERT INTO reading_progress (user_id, chapter_id, page, is_read, updated_at)
         VALUES (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
         ON CONFLICT(user_id, chapter_id) DO UPDATE SET
           page = excluded.page,
           is_read = MAX(reading_progress.is_read, excluded.is_read),
           updated_at = excluded.updated_at",
    )
    .bind(user.id)
    .bind(chapter_id)
    .bind(page)
    .bind(is_read)
    .execute(&state.pool)
    .await;

    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

#[derive(Deserialize)]
pub struct LibraryForm {
    pub _csrf: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub rating: String,
}

/// POST /manga/{slug}/library
pub async fn update_library(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<LibraryForm>,
) -> Response {
    let back = format!("/manga/{slug}");
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next={back}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }

    let series_id: Option<i64> = sqlx::query_scalar("SELECT id FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let Some(series_id) = series_id else {
        return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response();
    };

    let status = form.status.trim();
    if status.is_empty() || status == "remove" {
        let _ = sqlx::query("DELETE FROM library_entries WHERE user_id = ? AND series_id = ?")
            .bind(user.id)
            .bind(series_id)
            .execute(&state.pool)
            .await;
    } else if matches!(status, "reading" | "planned" | "completed") {
        let rating: Option<i64> = form
            .rating
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|&r| (1..=10).contains(&r));
        let _ = sqlx::query(
            "INSERT INTO library_entries (user_id, series_id, status, rating, updated_at)
             VALUES (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             ON CONFLICT(user_id, series_id) DO UPDATE SET
               status = excluded.status,
               rating = excluded.rating,
               updated_at = excluded.updated_at",
        )
        .bind(user.id)
        .bind(series_id)
        .bind(status)
        .bind(rating)
        .execute(&state.pool)
        .await;
    }

    Redirect::to(&back).into_response()
}

#[derive(Deserialize)]
pub struct CsrfOnlyForm {
    pub _csrf: String,
}

/// POST /manga/{slug}/chapters/{id}/toggle-read
pub async fn toggle_chapter_read(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path((slug, chapter_id)): Path<(String, i64)>,
    Form(form): Form<CsrfOnlyForm>,
) -> Response {
    let back = format!("/manga/{slug}");
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next={back}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }

    let current: Option<bool> = sqlx::query_scalar(
        "SELECT is_read FROM reading_progress WHERE user_id = ? AND chapter_id = ?",
    )
    .bind(user.id)
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let next_read = !current.unwrap_or(false);
    let _ = sqlx::query(
        "INSERT INTO reading_progress (user_id, chapter_id, page, is_read, updated_at)
         VALUES (?, ?, 1, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
         ON CONFLICT(user_id, chapter_id) DO UPDATE SET
           is_read = excluded.is_read,
           updated_at = excluded.updated_at",
    )
    .bind(user.id)
    .bind(chapter_id)
    .bind(next_read)
    .execute(&state.pool)
    .await;

    Redirect::to(&back).into_response()
}

/// POST /history/clear
pub async fn clear_history(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CsrfOnlyForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/history").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query("DELETE FROM reading_progress WHERE user_id = ?")
        .bind(user.id)
        .execute(&state.pool)
        .await;
    Redirect::to("/history").into_response()
}
