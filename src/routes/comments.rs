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
    page: Option<i64>,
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
    page: Option<i64>,
}

#[derive(Debug, FromRow)]
struct CommentCountRow {
    page: Option<i64>,
    count: i64,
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
            page: self.page,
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

/// Строго парсит номер страницы: только целое >= 1 (без знака, пробелов и дробной части).
fn parse_page_param(raw: &str) -> Option<i64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<i64>().ok().filter(|&page| page >= 1)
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
    #[serde(default)]
    pub page: Option<String>,
}

/// GET /api/comments?chapter={id}&page={n}&cursor={pin:id}&limit=20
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
    let page_filter = match q.page.as_deref() {
        None => None,
        Some(raw) => match parse_page_param(raw) {
            Some(page) => Some(page),
            None => {
                return api_err(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Некорректный номер страницы",
                );
            }
        },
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
                        CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END AS pin_rank,
                        c.page
                 FROM comments c
                 LEFT JOIN users u ON u.id = c.author_id
                 LEFT JOIN users hb ON hb.id = c.hidden_by
                 WHERE c.chapter_id = ?
                   AND c.page IS ?
                 ORDER BY pin_rank DESC, c.id DESC
                 LIMIT ?",
            )
            .bind(viewer_id)
            .bind(chapter_id)
            .bind(page_filter)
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
                        CASE WHEN c.pinned = 1 AND c.deleted = 0 AND c.hidden = 0 THEN 1 ELSE 0 END AS pin_rank,
                        c.page
                 FROM comments c
                 LEFT JOIN users u ON u.id = c.author_id
                 LEFT JOIN users hb ON hb.id = c.hidden_by
                 WHERE c.chapter_id = ?
                   AND c.page IS ?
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
            .bind(page_filter)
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

    // Счётчики по страницам и главе — как в списке: удалённые не учитываем,
    // скрытые отдаются обычным пользователям (заглушкой), поэтому учитываются.
    let count_rows: Result<Vec<CommentCountRow>, _> = sqlx::query_as(
        "SELECT page, COUNT(*) AS count
         FROM comments
         WHERE chapter_id = ? AND deleted = 0
         GROUP BY page",
    )
    .bind(chapter_id)
    .fetch_all(&state.pool)
    .await;
    let count_rows = match count_rows {
        Ok(r) => r,
        Err(err) => {
            return api_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &format!("Ошибка подсчёта комментариев: {err}"),
            );
        }
    };

    let mut page_counts = serde_json::Map::new();
    let mut chapter_count: i64 = 0;
    for row in count_rows {
        match row.page {
            Some(page) => {
                page_counts.insert(page.to_string(), Value::from(row.count));
            }
            None => chapter_count = row.count,
        }
    }

    api_ok(json!({
        "items": items,
        "nextCursor": next_cursor,
        "canModerate": can_moderate,
        "supportsPages": true,
        "pageCounts": page_counts,
        "chapterCount": chapter_count
    }))
}

/// POST /api/comments { chapter, parentId?, text, page? }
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
    let page = match body.get("page") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => match n.as_i64() {
            Some(page) if page >= 1 => Some(page),
            _ => {
                return api_err(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Некорректный номер страницы",
                );
            }
        },
        Some(_) => {
            return api_err(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Некорректный номер страницы",
            );
        }
    };
    let parent_id = match body.get("parentId").or_else(|| body.get("parent_id")) {
        None | Some(Value::Null) => None,
        Some(v) => match parse_json_i64(Some(v)) {
            Some(pid) if pid >= 1 => Some(pid),
            _ => {
                return api_err(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Некорректный ID родительского комментария",
                );
            }
        },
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

    if let Some(page_num) = page {
        let page_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM chapter_pages WHERE chapter_id = ?")
                .bind(chapter_id)
                .fetch_one(&state.pool)
                .await
                .unwrap_or(0);
        if page_num > page_count {
            return api_err(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Некорректный номер страницы",
            );
        }
    }

    let mut parent_author_id: Option<i64> = None;
    if let Some(pid) = parent_id {
        let parent_row: Option<(i64, Option<i64>, bool)> =
            sqlx::query_as("SELECT chapter_id, author_id, deleted FROM comments WHERE id = ?")
                .bind(pid)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        let Some((p_chapter_id, p_author, p_deleted)) = parent_row else {
            return api_err(
                StatusCode::NOT_FOUND,
                "not_found",
                "Родительский комментарий не найден",
            );
        };
        if p_chapter_id != chapter_id || p_deleted {
            return api_err(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Нельзя ответить на этот комментарий",
            );
        }
        parent_author_id = p_author;
    }

    if !state.rate_limiter.allow_comment(user.id) {
        return api_err(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Слишком много комментариев подряд. Подождите немного.",
        );
    }

    let inserted: Result<(i64, String, String), _> = sqlx::query_as(
        "INSERT INTO comments (chapter_id, parent_id, author_id, text, page)
         VALUES (?, ?, ?, ?, ?)
         RETURNING id, created_at, updated_at",
    )
    .bind(chapter_id)
    .bind(parent_id)
    .bind(user.id)
    .bind(&text)
    .bind(page)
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

    if let Some(recipient_id) = parent_author_id {
        if recipient_id != user.id {
            let preview: String = text.chars().take(140).collect();
            let target_url = format!("/read/{chapter_id}");
            let _ = sqlx::query(
                "INSERT INTO notifications (user_id, kind, actor_id, target_url, preview)
                 VALUES (?, 'comment_reply', ?, ?, ?)",
            )
            .bind(recipient_id)
            .bind(user.id)
            .bind(&target_url)
            .bind(&preview)
            .execute(&state.pool)
            .await;
        }
    }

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
        page,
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::HeaderValue;
    use serde_json::json;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_state() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role)
             VALUES (1, 'alice', 'x', 'user'), (2, 'moder', 'x', 'mod')",
        )
        .execute(&pool)
        .await
        .expect("seed users");
        sqlx::query("INSERT INTO series (id, slug, title) VALUES (1, 'test', 'Test')")
            .execute(&pool)
            .await
            .expect("seed series");
        sqlx::query(
            "INSERT INTO chapters (id, series_id, number, status)
             VALUES (1, 1, 1, 'published')",
        )
        .execute(&pool)
        .await
        .expect("seed chapter");
        sqlx::query(
            "INSERT INTO chapter_pages (chapter_id, page_index, file_path)
             VALUES (1, 1, 'p1.jpg'), (1, 2, 'p2.jpg'), (1, 3, 'p3.jpg')",
        )
        .execute(&pool)
        .await
        .expect("seed pages");
        AppState {
            pool,
            media_dir: std::path::PathBuf::from("."),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: String::new(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: std::sync::Arc::default(),
            forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    fn test_user(id: i64, username: &str, role: &str) -> AuthUser {
        AuthUser {
            id,
            username: username.to_string(),
            display_name: String::new(),
            bio: String::new(),
            role: role.to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: "test-csrf".to_string(),
            unread_notifications: 0,
        }
    }

    fn csrf_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-csrf-token", HeaderValue::from_static("test-csrf"));
        headers
    }

    async fn response_json(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response body");
        let body: Value = serde_json::from_slice(&bytes).expect("parse response json");
        (status, body)
    }

    async fn post_comment(
        state: &AppState,
        user: Option<&AuthUser>,
        body: Value,
    ) -> (StatusCode, Value) {
        let headers = if user.is_some() {
            csrf_headers()
        } else {
            HeaderMap::new()
        };
        let response = create_comment(
            State(state.clone()),
            OptionalUser(user.cloned()),
            headers,
            Json(body),
        )
        .await;
        response_json(response).await
    }

    async fn get_comments(
        state: &AppState,
        chapter: &str,
        page: Option<&str>,
        cursor: &str,
        limit: Option<i64>,
    ) -> (StatusCode, Value) {
        let response = list_comments(
            State(state.clone()),
            OptionalUser(None),
            Query(ListCommentsQuery {
                chapter: chapter.to_string(),
                cursor: cursor.to_string(),
                limit,
                page: page.map(str::to_string),
            }),
        )
        .await;
        response_json(response).await
    }

    async fn insert_comment(
        state: &AppState,
        chapter_id: i64,
        page: Option<i64>,
        text: &str,
        hidden: bool,
        deleted: bool,
    ) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO comments (chapter_id, author_id, text, page, hidden, deleted)
             VALUES (?, 1, ?, ?, ?, ?)
             RETURNING id",
        )
        .bind(chapter_id)
        .bind(text)
        .bind(page)
        .bind(hidden)
        .bind(deleted)
        .fetch_one(&state.pool)
        .await
        .expect("insert comment")
    }

    #[tokio::test]
    async fn post_comment_saves_page_and_validates() {
        let state = test_state().await;
        let user = test_user(1, "alice", "user");

        let (status, body) = post_comment(
            &state,
            Some(&user),
            json!({ "chapter": "1", "text": "к странице 2", "page": 2 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true);
        assert_eq!(body["data"]["comment"]["page"], 2);
        let id: i64 = body["data"]["comment"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let stored: Option<i64> = sqlx::query_scalar("SELECT page FROM comments WHERE id = ?")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(stored, Some(2));

        let (status, body) = post_comment(
            &state,
            Some(&user),
            json!({ "chapter": "1", "text": "к главе" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["data"]["comment"]["page"].is_null());
        let id: i64 = body["data"]["comment"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let stored: Option<i64> = sqlx::query_scalar("SELECT page FROM comments WHERE id = ?")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(stored, None);

        let (status, body) = post_comment(
            &state,
            Some(&user),
            json!({ "chapter": "1", "text": "явно к главе", "page": null }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["data"]["comment"]["page"].is_null());

        let (status, body) = post_comment(
            &state,
            Some(&user),
            json!({ "chapter": "1", "text": "последняя страница", "page": 3 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["comment"]["page"], 3);

        for invalid in [json!(0), json!(-1), json!(1.5), json!("2"), json!(4)] {
            let (status, body) = post_comment(
                &state,
                Some(&user),
                json!({ "chapter": "1", "text": "плохая страница", "page": invalid }),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "page={invalid}");
            assert_eq!(body["ok"], false);
            assert_eq!(body["error"]["code"], "bad_request");
            assert_eq!(body["error"]["message"], "Некорректный номер страницы");
        }
    }

    #[tokio::test]
    async fn get_comments_filters_by_page_and_returns_counts() {
        let state = test_state().await;
        let chapter_visible = insert_comment(&state, 1, None, "к главе", false, false).await;
        let chapter_deleted = insert_comment(&state, 1, None, "удалён", false, true).await;
        let page1_a = insert_comment(&state, 1, Some(1), "стр 1 a", false, false).await;
        let page1_b = insert_comment(&state, 1, Some(1), "стр 1 b", false, false).await;
        let page1_hidden = insert_comment(&state, 1, Some(1), "скрыт", true, false).await;
        let page1_deleted = insert_comment(&state, 1, Some(1), "удалён", false, true).await;
        let page2 = insert_comment(&state, 1, Some(2), "стр 2", false, false).await;

        let (status, body) = get_comments(&state, "1", None, "", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true);
        assert_eq!(body["data"]["supportsPages"], true);
        assert_eq!(body["data"]["chapterCount"], 1);
        assert_eq!(body["data"]["pageCounts"], json!({ "1": 3, "2": 1 }));
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let ids: Vec<&str> = items
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&chapter_visible.to_string().as_str()));
        assert!(ids.contains(&chapter_deleted.to_string().as_str()));
        for item in items {
            assert!(item["page"].is_null());
        }
        let deleted_item = items
            .iter()
            .find(|item| item["id"] == chapter_deleted.to_string())
            .unwrap();
        assert_eq!(deleted_item["deleted"], true);
        assert_eq!(deleted_item["text"], "");

        let (status, body) = get_comments(&state, "1", Some("1"), "", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["chapterCount"], 1);
        assert_eq!(body["data"]["pageCounts"], json!({ "1": 3, "2": 1 }));
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        for item in items {
            assert_eq!(item["page"], 1);
        }
        let ids: Vec<i64> = items
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        assert!(!ids.contains(&chapter_visible));
        assert!(!ids.contains(&chapter_deleted));
        assert!(!ids.contains(&page2));
        assert!(ids.contains(&page1_a));
        assert!(ids.contains(&page1_b));
        assert!(ids.contains(&page1_hidden));
        assert!(ids.contains(&page1_deleted));
        let hidden_item = items
            .iter()
            .find(|item| item["id"] == page1_hidden.to_string())
            .unwrap();
        assert_eq!(hidden_item["hidden"], true);
        assert_eq!(hidden_item["text"], "");
        let deleted_item = items
            .iter()
            .find(|item| item["id"] == page1_deleted.to_string())
            .unwrap();
        assert_eq!(deleted_item["deleted"], true);
        assert_eq!(deleted_item["text"], "");

        let (status, body) = get_comments(&state, "1", Some("2"), "", None).await;
        assert_eq!(status, StatusCode::OK);
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], page2.to_string());
        assert_eq!(items[0]["page"], 2);
    }

    #[tokio::test]
    async fn get_comments_cursor_paginates_within_page() {
        let state = test_state().await;
        let c1 = insert_comment(&state, 1, Some(1), "p1-1", false, false).await;
        let c2 = insert_comment(&state, 1, Some(1), "p1-2", false, false).await;
        let c3 = insert_comment(&state, 1, Some(1), "p1-3", false, false).await;
        let _other = insert_comment(&state, 1, Some(2), "p2", false, false).await;

        let (status, body) = get_comments(&state, "1", Some("1"), "", Some(2)).await;
        assert_eq!(status, StatusCode::OK);
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let cursor = body["data"]["nextCursor"]
            .as_str()
            .expect("next cursor for page")
            .to_string();
        let mut seen: Vec<i64> = items
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();

        let (status, body) = get_comments(&state, "1", Some("1"), &cursor, Some(2)).await;
        assert_eq!(status, StatusCode::OK);
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert!(body["data"]["nextCursor"].is_null());
        seen.extend(
            items
                .iter()
                .map(|item| item["id"].as_str().unwrap().parse::<i64>().unwrap()),
        );
        seen.sort();
        let mut expected = vec![c1, c2, c3];
        expected.sort();
        assert_eq!(seen, expected);
    }

    #[tokio::test]
    async fn get_comments_rejects_invalid_page() {
        let state = test_state().await;
        for invalid in ["0", "-1", "abc", "1.5", "", " 1", "+1"] {
            let (status, body) = get_comments(&state, "1", Some(invalid), "", None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "page={invalid:?}");
            assert_eq!(body["ok"], false);
            assert_eq!(body["error"]["code"], "bad_request");
            assert_eq!(body["error"]["message"], "Некорректный номер страницы");
        }
    }

    #[tokio::test]
    async fn page_comment_mutations_work_by_id() {
        let state = test_state().await;
        let user = test_user(1, "alice", "user");
        let moderator = test_user(2, "moder", "mod");

        let (status, body) = post_comment(
            &state,
            Some(&user),
            json!({ "chapter": "1", "text": "к странице", "page": 1 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let id: i64 = body["data"]["comment"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();

        let response = toggle_like(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["likes"], 1);
        assert_eq!(body["data"]["likedByMe"], true);

        let response = toggle_pin(
            State(state.clone()),
            OptionalUser(Some(moderator.clone())),
            HeaderMap::new(),
            Path(id),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let response = toggle_pin(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let response = toggle_pin(
            State(state.clone()),
            OptionalUser(Some(moderator.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["pinned"], true);

        let response = report_comment(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            csrf_headers(),
            Path(id),
            Bytes::from_static(br#"{"reason":"spam"}"#),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["reported"], true);

        let response = hide_comment(
            State(state.clone()),
            OptionalUser(Some(moderator.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["hidden"], true);

        let response = restore_comment(
            State(state.clone()),
            OptionalUser(Some(moderator.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["hidden"], false);

        let response = delete_comment(
            State(state.clone()),
            OptionalUser(Some(user.clone())),
            csrf_headers(),
            Path(id),
        )
        .await;
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true);

        let (status, body) = get_comments(&state, "1", Some("1"), "", None).await;
        assert_eq!(status, StatusCode::OK);
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["deleted"], true);
        assert_eq!(items[0]["page"], 1);
        assert_eq!(body["data"]["pageCounts"], json!({}));
        assert_eq!(body["data"]["chapterCount"], 0);
    }

    #[tokio::test]
    async fn migration_adds_page_column_keeping_existing_rows_null() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::raw_sql(include_str!("../../migrations/0001_init.sql"))
            .execute(&pool)
            .await
            .expect("apply 0001");
        sqlx::query("INSERT INTO series (id, slug, title) VALUES (1, 's', 'S')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chapters (id, series_id, number) VALUES (1, 1, 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO comments (chapter_id, text) VALUES (1, 'старый')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../../migrations/0002_comment_page.sql"))
            .execute(&pool)
            .await
            .expect("apply 0002");

        let page: Option<i64> =
            sqlx::query_scalar("SELECT page FROM comments WHERE text = 'старый'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(page, None);
        let rejected =
            sqlx::query("INSERT INTO comments (chapter_id, text, page) VALUES (1, 'ноль', 0)")
                .execute(&pool)
                .await;
        assert!(rejected.is_err());
        let accepted =
            sqlx::query("INSERT INTO comments (chapter_id, text, page) VALUES (1, 'первая', 1)")
                .execute(&pool)
                .await;
        assert!(accepted.is_ok());
        let indexes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index' AND name = 'idx_comments_chapter_page'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(indexes, 1);
    }
}
