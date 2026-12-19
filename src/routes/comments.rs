use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};

use crate::auth::{verify_csrf_header, AuthUser, OptionalUser};
use crate::routes::AppState;

const MAX_COMMENT_CHARS: usize = 2000;
const DEFAULT_PAGE_LIMIT: i64 = 20;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiComment {
    id: String,
    author: String,
    author_id: String,
    avatar: String,
    text: String,
    time: String,
    likes: u32,
    liked_by_me: bool,
    replies: u32,
    pinned: bool,
    deleted: bool,
    hidden: bool,
    hidden_by: String,
    moderated_at: String,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, FromRow)]
struct CommentDbRow {
    id: i64,
    author_id: Option<i64>,
    author: String,
    avatar: String,
    text: String,
    pinned: bool,
    deleted: bool,
    hidden: bool,
    hidden_by: String,
    moderated_at: String,
    created_at: String,
    updated_at: String,
    likes: i64,
    liked_by_me: bool,
    pin_rank: i64,
}

impl CommentDbRow {
    fn into_api(self, can_moderate: bool) -> ApiComment {
        let text = if self.deleted {
            String::new()
        } else if self.hidden && !can_moderate {
            String::new()
        } else {
            self.text
        };
        let time = format_short_time(&self.created_at);
        ApiComment {
            id: self.id.to_string(),
            author: self.author,
            author_id: self.author_id.map(|v| v.to_string()).unwrap_or_default(),
            avatar: self.avatar,
            text,
            time,
            likes: self.likes.max(0) as u32,
            liked_by_me: self.liked_by_me && !self.deleted && !self.hidden,
            replies: 0,
            pinned: self.pinned,
            deleted: self.deleted,
            hidden: self.hidden,
            hidden_by: self.hidden_by,
            moderated_at: self.moderated_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

fn api_ok(data: Value) -> Response {
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

fn api_err(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({ "ok": false, "error": { "code": code, "message": message } })),
    )
        .into_response()
}

fn format_short_time(iso: &str) -> String {
    if iso.len() >= 16 {
        format!("{} {}", &iso[..10], &iso[11..16])
    } else {
        iso.to_string()
    }
}

fn parse_cursor(raw: &str) -> Option<(i64, i64)> {
    let (pin_s, id_s) = raw.trim().split_once(':')?;
    let pin = pin_s.parse::<i64>().ok()?;
    let id = id_s.parse::<i64>().ok()?;
    ((pin == 0 || pin == 1) && id > 0).then_some((pin, id))
}

fn parse_json_i64(val: Option<&Value>) -> Option<i64> {
    match val? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Нормализует переносы строк (не более двух подряд) и проверяет длину.
fn normalize_comment_text(raw: &str) -> Result<String, &'static str> {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = unified.trim();
    if trimmed.is_empty() {
        return Err("Комментарий не может быть пустым");
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut consecutive_nl = 0usize;
    for ch in trimmed.chars() {
        if ch == '\n' {
            consecutive_nl += 1;
            if consecutive_nl <= 2 {
                out.push('\n');
            }
        } else {
            consecutive_nl = 0;
            out.push(ch);
        }
    }
    if out.chars().count() > MAX_COMMENT_CHARS {
        return Err("Комментарий слишком длинный (максимум 2000 символов)");
    }
    Ok(out)
}

fn require_user_csrf<'a>(
    user: &'a Option<AuthUser>,
    headers: &HeaderMap,
    action_msg: &str,
) -> Result<&'a AuthUser, Response> {
    let Some(u) = user.as_ref() else {
        return Err(api_err(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            action_msg,
        ));
    };
    if !verify_csrf_header(u, headers) {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "bad_csrf",
            "Неверный CSRF-токен — обновите страницу",
        ));
    }
    Ok(u)
}

async fn current_utc(pool: &SqlitePool) -> String {
    sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .fetch_one(pool)
        .await
        .unwrap_or_default()
}

async fn log_mod_action(
    pool: &SqlitePool,
    actor_id: i64,
    action: &str,
    target_id: i64,
    details: &str,
) {
    let _ = sqlx::query(
        "INSERT INTO moderation_log (actor_id, action, target_type, target_id, details)
         VALUES (?, ?, 'comment', ?, ?)",
    )
    .bind(actor_id)
    .bind(action)
    .bind(target_id.to_string())
    .bind(details)
    .execute(pool)
    .await;
}

#[derive(Deserialize, Default)]
pub struct ListCommentsQuery {
    #[serde(default)]
    pub chapter: String,
    #[serde(default)]
    pub cursor: String,
    pub limit: Option<i64>,
}

/// GET /api/comments?chapter={id}&cursor={pin:id}&limit=20
pub async fn list_comments(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<ListCommentsQuery>,
) -> Response {
    let Ok(chapter_id) = q.chapter.trim().parse::<i64>() else {
        return api_err(
            StatusCode::BAD_REQUEST,
            "bad_chapter",
            "Некорректный ID главы",
        );
    };
    let limit = q.limit.unwrap_or(DEFAULT_PAGE_LIMIT).clamp(1, 50);
    let fetch_limit = limit + 1;
    let cursor = if q.cursor.trim().is_empty() {
        None
    } else {
        match parse_cursor(&q.cursor) {
            Some(c) => Some(c),
            None => {
                return api_err(
                    StatusCode::BAD_REQUEST,
                    "bad_cursor",
                    "Некорректный курсор пагинации",
                );
            }
        }
    };

    // Черновики доступны только администратору — комментарии к ним не отдаются.
    let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let ch_status: Option<String> = sqlx::query_scalar("SELECT status FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    if ch_status.as_deref() != Some("published") && !is_admin {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Глава не найдена");
    }

    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let can_moderate = user.as_ref().map(AuthUser::can_moderate).unwrap_or(false);

    let rows: Result<Vec<CommentDbRow>, _> = match cursor {
        None => {
            sqlx::query_as::<_, CommentDbRow>(
                "SELECT c.id,
                        c.author_id,
                        COALESCE(u.username, 'Пользователь') AS author,
                        COALESCE(u.avatar_url, '') AS avatar,
                        c.text,
                        c.pinned,
                        c.deleted,
                        c.hidden,
                        COALESCE(hb.username, '') AS hidden_by,
                        COALESCE(c.moderated_at, '') AS moderated_at,
                        c.created_at,
                        c.updated_at,
                        (SELECT COUNT(*) FROM comment_likes cl WHERE cl.comment_id = c.id) AS likes,
                        EXISTS(SELECT 1 FROM comment_likes cl WHERE cl.comment_id = c.id AND cl.user_id = ?) AS liked_by_me,
                        CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END AS pin_rank
                 FROM comments c
                 LEFT JOIN users u ON u.id = c.author_id
                 LEFT JOIN users hb ON hb.id = c.hidden_by
                 WHERE c.chapter_id = ?
                 ORDER BY pin_rank DESC, c.id DESC
                 LIMIT ?",
            )
            .bind(viewer_id)
            .bind(chapter_id)
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await
        }
        Some((c_pin, c_id)) => {
            sqlx::query_as::<_, CommentDbRow>(
                "SELECT c.id,
                        c.author_id,
                        COALESCE(u.username, 'Пользователь') AS author,
                        COALESCE(u.avatar_url, '') AS avatar,
                        c.text,
                        c.pinned,
                        c.deleted,
                        c.hidden,
                        COALESCE(hb.username, '') AS hidden_by,
                        COALESCE(c.moderated_at, '') AS moderated_at,
                        c.created_at,
                        c.updated_at,
                        (SELECT COUNT(*) FROM comment_likes cl WHERE cl.comment_id = c.id) AS likes,
                        EXISTS(SELECT 1 FROM comment_likes cl WHERE cl.comment_id = c.id AND cl.user_id = ?) AS liked_by_me,
                        CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END AS pin_rank
                 FROM comments c
                 LEFT JOIN users u ON u.id = c.author_id
                 LEFT JOIN users hb ON hb.id = c.hidden_by
                 WHERE c.chapter_id = ?
                   AND (
                     (CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END) < ?
                     OR (
                       (CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END) = ?
                       AND c.id < ?
                     )
                   )
                 ORDER BY pin_rank DESC, c.id DESC
                 LIMIT ?",
            )
            .bind(viewer_id)
            .bind(chapter_id)
            .bind(c_pin)
            .bind(c_pin)
            .bind(c_id)
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await
        }
    };

    let mut rows = match rows {
        Ok(r) => r,
        Err(err) => {
            return api_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &format!("Ошибка чтения комментариев: {err}"),
            );
        }
    };

    let has_more = rows.len() as i64 > limit;
    if has_more {
        rows.truncate(limit as usize);
    }
    let next_cursor = if has_more {
        rows.last()
            .map(|last| format!("{}:{}", last.pin_rank, last.id))
    } else {
        None
    };

    let items: Vec<ApiComment> = rows.into_iter().map(|r| r.into_api(can_moderate)).collect();

    api_ok(json!({
        "items": items,
        "nextCursor": next_cursor,
        "canModerate": can_moderate
    }))
}

/// POST /api/comments { chapter, parentId?, text }
pub async fn create_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт, чтобы комментировать")
    {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    if let Some(ref until) = user.muted_until {
        let now = current_utc(&state.pool).await;
        if until.as_str() > now.as_str() {
            return api_err(
                StatusCode::FORBIDDEN,
                "muted",
                &format!(
                    "Вы не можете комментировать до {}",
                    format_short_time(until)
                ),
            );
        }
    }

    let Some(chapter_id) = parse_json_i64(body.get("chapter")) else {
        return api_err(
            StatusCode::BAD_REQUEST,
            "bad_chapter",
            "Не указан корректный ID главы",
        );
    };
    let text = match normalize_comment_text(body.get("text").and_then(Value::as_str).unwrap_or(""))
    {
        Ok(t) => t,
        Err(msg) => return api_err(StatusCode::BAD_REQUEST, "invalid_text", msg),
    };

    let ch_status: Option<String> = sqlx::query_scalar("SELECT status FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    if ch_status.as_deref() != Some("published") && !user.is_admin() {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Глава не найдена");
    }

    let inserted: Result<(i64, String, String), _> = sqlx::query_as(
        "INSERT INTO comments (chapter_id, author_id, text)
         VALUES (?, ?, ?)
         RETURNING id, created_at, updated_at",
    )
    .bind(chapter_id)
    .bind(user.id)
    .bind(&text)
    .fetch_one(&state.pool)
    .await;

    let (id, created_at, updated_at) = match inserted {
        Ok(v) => v,
        Err(err) => {
            return api_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &format!("Не удалось сохранить комментарий: {err}"),
            );
        }
    };

    let comment = ApiComment {
        id: id.to_string(),
        author: user.username.clone(),
        author_id: user.id.to_string(),
        avatar: user.avatar_url.clone(),
        text,
        time: "только что".to_string(),
        likes: 0,
        liked_by_me: false,
        replies: 0,
        pinned: false,
        deleted: false,
        hidden: false,
        hidden_by: String::new(),
        moderated_at: String::new(),
        created_at,
        updated_at,
    };

    api_ok(json!({
        "comment": comment,
        "canModerate": user.can_moderate()
    }))
}

/// DELETE /api/comments/{id}
pub async fn delete_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт") {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let row: Option<(Option<i64>, bool)> =
        sqlx::query_as("SELECT author_id, deleted FROM comments WHERE id = ?")
            .bind(comment_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();

    let Some((author_id, _deleted)) = row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    let is_owner = author_id == Some(user.id);
    if !is_owner && !user.can_moderate() {
        return api_err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Нет прав на удаление этого комментария",
        );
    }

    let _ = sqlx::query(
        "UPDATE comments
         SET deleted = 1, pinned = 0, hidden = 0,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(comment_id)
    .execute(&state.pool)
    .await;

    if !is_owner {
        log_mod_action(&state.pool, user.id, "delete", comment_id, "").await;
    }

    api_ok(json!({}))
}

/// PUT /api/comments/{id}/like
pub async fn toggle_like(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт, чтобы ставить лайки")
    {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let state_row: Option<(bool, bool)> =
        sqlx::query_as("SELECT deleted, hidden FROM comments WHERE id = ?")
            .bind(comment_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((deleted, hidden)) = state_row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    if deleted || hidden {
        return api_err(
            StatusCode::BAD_REQUEST,
            "invalid_state",
            "Нельзя оценить удалённый или скрытый комментарий",
        );
    }

    let deleted_like =
        sqlx::query("DELETE FROM comment_likes WHERE comment_id = ? AND user_id = ?")
            .bind(comment_id)
            .bind(user.id)
            .execute(&state.pool)
            .await
            .map(|r| r.rows_affected())
            .unwrap_or(0);

    let liked_by_me = if deleted_like > 0 {
        false
    } else {
        let _ =
            sqlx::query("INSERT OR IGNORE INTO comment_likes (comment_id, user_id) VALUES (?, ?)")
                .bind(comment_id)
                .bind(user.id)
                .execute(&state.pool)
                .await;
        true
    };

    let likes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comment_likes WHERE comment_id = ?")
        .bind(comment_id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);

    api_ok(json!({
        "likes": likes.max(0) as u32,
        "likedByMe": liked_by_me
    }))
}

/// PUT /api/comments/{id}/pin
pub async fn toggle_pin(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт") {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !user.can_moderate() {
        return api_err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Закреплять комментарии может только модератор",
        );
    }

    let row: Option<(bool, bool, bool)> =
        sqlx::query_as("SELECT pinned, deleted, hidden FROM comments WHERE id = ?")
            .bind(comment_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((pinned, deleted, hidden)) = row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    if deleted || hidden {
        return api_err(
            StatusCode::BAD_REQUEST,
            "invalid_state",
            "Нельзя закрепить удалённый или скрытый комментарий",
        );
    }

    let next_pinned = !pinned;
    let _ = sqlx::query(
        "UPDATE comments SET pinned = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
    )
    .bind(next_pinned)
    .bind(comment_id)
    .execute(&state.pool)
    .await;

    log_mod_action(
        &state.pool,
        user.id,
        if next_pinned { "pin" } else { "unpin" },
        comment_id,
        "",
    )
    .await;

    api_ok(json!({ "pinned": next_pinned }))
}

/// PUT /api/comments/{id}/hide
pub async fn hide_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт") {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !user.can_moderate() {
        return api_err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Скрывать комментарии может только модератор",
        );
    }

    let row: Option<bool> = sqlx::query_scalar("SELECT deleted FROM comments WHERE id = ?")
        .bind(comment_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let Some(deleted) = row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    if deleted {
        return api_err(
            StatusCode::BAD_REQUEST,
            "invalid_state",
            "Комментарий уже удалён",
        );
    }

    let now = current_utc(&state.pool).await;
    let _ = sqlx::query(
        "UPDATE comments
         SET hidden = 1, pinned = 0, hidden_by = ?, moderated_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(user.id)
    .bind(&now)
    .bind(&now)
    .bind(comment_id)
    .execute(&state.pool)
    .await;

    log_mod_action(&state.pool, user.id, "hide", comment_id, "").await;

    api_ok(json!({
        "hidden": true,
        "hiddenBy": user.username,
        "moderatedAt": now
    }))
}

/// PUT /api/comments/{id}/restore
pub async fn restore_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт") {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !user.can_moderate() {
        return api_err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Восстанавливать комментарии может только модератор",
        );
    }

    let row: Option<bool> = sqlx::query_scalar("SELECT deleted FROM comments WHERE id = ?")
        .bind(comment_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let Some(deleted) = row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    if deleted {
        return api_err(
            StatusCode::BAD_REQUEST,
            "invalid_state",
            "Удалённый комментарий нельзя восстановить",
        );
    }

    let now = current_utc(&state.pool).await;
    let _ = sqlx::query(
        "UPDATE comments
         SET hidden = 0, hidden_by = NULL, moderated_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&now)
    .bind(&now)
    .bind(comment_id)
    .execute(&state.pool)
    .await;

    log_mod_action(&state.pool, user.id, "restore", comment_id, "").await;

    api_ok(json!({
        "hidden": false,
        "moderatedAt": now
    }))
}

/// POST /api/comments/{id}/report { reason? }
pub async fn report_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    Path(comment_id): Path<i64>,
    body: Bytes,
) -> Response {
    let user = match require_user_csrf(&user, &headers, "Войдите в аккаунт, чтобы отправить жалобу")
    {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let row: Option<(bool, bool)> =
        sqlx::query_as("SELECT deleted, hidden FROM comments WHERE id = ?")
            .bind(comment_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((deleted, hidden)) = row else {
        return api_err(StatusCode::NOT_FOUND, "not_found", "Комментарий не найден");
    };
    if deleted || hidden {
        return api_err(
            StatusCode::BAD_REQUEST,
            "invalid_state",
            "Нельзя пожаловаться на удалённый или скрытый комментарий",
        );
    }

    let reason = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
        .trim()
        .chars()
        .take(300)
        .collect::<String>();

    let already_open: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM comment_reports
         WHERE comment_id = ? AND reporter_id = ? AND status = 'open'",
    )
    .bind(comment_id)
    .bind(user.id)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);

    if already_open == 0 {
        let _ = sqlx::query(
            "INSERT INTO comment_reports (comment_id, reporter_id, reason) VALUES (?, ?, ?)",
        )
        .bind(comment_id)
        .bind(user.id)
        .bind(&reason)
        .execute(&state.pool)
        .await;
    }

    api_ok(json!({ "reported": true }))
}
