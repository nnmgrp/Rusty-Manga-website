use askama::Template;
use axum::extract::{Form, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{safe_next_path, verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::media;
use crate::routes::admin::url_encode;
use crate::routes::{AppState, HtmlTemplate};

const PROFILE_COMMENTS_PER_PAGE: i64 = 20;
const MAX_DISPLAY_NAME_CHARS: usize = 64;
const MAX_BIO_CHARS: usize = 500;
const MAX_FEED_ITEMS: i64 = 50;

#[derive(FromRow)]
struct ProfileUserRow {
    id: i64,
    username: String,
    display_name: String,
    bio: String,
    role: String,
    avatar_url: String,
    created_at: String,
}

#[derive(FromRow)]
struct CommentHistoryRow {
    chapter_id: i64,
    page: Option<i64>,
    text: String,
    hidden: bool,
    deleted: bool,
    created_at: String,
    chapter_label: String,
    chapter_number: f64,
    series_title: String,
    series_slug: String,
}

pub struct CommentHistoryItem {
    pub chapter_id: i64,
    pub has_page: bool,
    pub page_num: i64,
    pub text: String,
    pub hidden: bool,
    pub deleted: bool,
    pub created_at: String,
    pub chapter_label: String,
    pub series_title: String,
    pub series_slug: String,
}

#[derive(Deserialize, Default)]
pub struct ProfileQuery {
    #[serde(default)]
    pub page: i64,
}

#[derive(Template)]
#[template(path = "profile.html")]
struct ProfileTemplate {
    nav: NavContext,
    username: String,
    display_name: String,
    initial: String,
    role_label: &'static str,
    avatar_url: String,
    bio: String,
    joined_date: String,
    is_own: bool,
    comments: Vec<CommentHistoryItem>,
    total_comments: i64,
    page: i64,
    total_pages: i64,
}

#[derive(FromRow)]
struct NotificationRow {
    id: i64,
    kind: String,
    target_url: String,
    preview: String,
    read_at: Option<String>,
    created_at: String,
    actor_username: Option<String>,
    actor_display_name: Option<String>,
    actor_avatar_url: Option<String>,
}

pub struct NotificationItem {
    pub id: i64,
    pub kind_label: &'static str,
    pub target_url: String,
    pub preview: String,
    pub is_unread: bool,
    pub created_at: String,
    pub actor_name: String,
    pub actor_username: String,
    pub actor_avatar_url: String,
    pub actor_initial: String,
}

#[derive(Template)]
#[template(path = "feed.html")]
struct FeedTemplate {
    nav: NavContext,
    items: Vec<NotificationItem>,
    unread_count: i64,
}

#[derive(Deserialize)]
pub struct UpdateProfileForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub bio: String,
}

#[derive(Deserialize)]
pub struct CsrfOnlyForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub next: String,
}

fn role_display_label(role: &str) -> &'static str {
    match role {
        "admin" => "Администратор",
        "mod" => "Модератор",
        _ => "Пользователь",
    }
}

fn short_date(ts: &str) -> String {
    ts.get(0..10).unwrap_or(ts).to_string()
}

fn short_datetime(ts: &str) -> String {
    if ts.len() >= 16 {
        format!("{} {}", &ts[0..10], &ts[11..16])
    } else {
        ts.to_string()
    }
}

fn initial_char(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn format_chapter_label(label: &str, number: f64) -> String {
    let trimmed = label.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if (number.fract()).abs() < 1e-6 {
        format!("Глава {}", number as i64)
    } else {
        format!("Глава {number}")
    }
}

fn notification_kind_label(kind: &str) -> &'static str {
    match kind {
        "comment_reply" => "ответил(а) на ваш комментарий",
        "forum_reply" => "ответил(а) в теме на форуме",
        _ => "новое уведомление",
    }
}

fn normalize_display_name(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Отображаемое имя содержит недопустимые символы");
    }
    if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err("Отображаемое имя не должно быть длиннее 64 символов");
    }
    Ok(trimmed.to_string())
}

fn normalize_bio(raw: &str) -> Result<String, &'static str> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.chars().count() > MAX_BIO_CHARS {
        return Err("Описание профиля не должно быть длиннее 500 символов");
    }
    Ok(trimmed.to_string())
}

/// GET /u/{username}
pub async fn profile_page(
    State(state): State<AppState>,
    OptionalUser(viewer): OptionalUser,
    Path(username): Path<String>,
    Query(q): Query<ProfileQuery>,
    uri: axum::http::Uri,
) -> Response {
    let row = sqlx::query_as::<_, ProfileUserRow>(
        "SELECT id, username, display_name, bio, role, avatar_url, created_at
         FROM users
         WHERE LOWER(username) = LOWER(?)",
    )
    .bind(username.trim())
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some(target) = row else {
        return crate::routes::pages::not_found_fallback(OptionalUser(viewer), uri).await;
    };

    let is_own = viewer.as_ref().is_some_and(|v| v.id == target.id);
    let can_see_moderated = is_own || viewer.as_ref().is_some_and(AuthUser::can_moderate);
    let can_see_drafts = viewer.as_ref().is_some_and(AuthUser::is_admin);
    let page = q.page.max(1);
    let offset = (page - 1) * PROFILE_COMMENTS_PER_PAGE;

    let total_comments: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM comments c
         JOIN chapters ch ON ch.id = c.chapter_id
         WHERE c.author_id = ?
           AND (? = 1 OR (c.deleted = 0 AND c.hidden = 0))
           AND (ch.status = 'published' OR ? = 1)",
    )
    .bind(target.id)
    .bind(if can_see_moderated { 1i64 } else { 0i64 })
    .bind(if can_see_drafts { 1i64 } else { 0i64 })
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);

    let total_pages =
        ((total_comments + PROFILE_COMMENTS_PER_PAGE - 1) / PROFILE_COMMENTS_PER_PAGE).max(1);
    let page = page.min(total_pages);
    let offset = if page > 1 {
        (page - 1) * PROFILE_COMMENTS_PER_PAGE
    } else {
        offset.min(0)
    };

    let rows = sqlx::query_as::<_, CommentHistoryRow>(
        "SELECT c.chapter_id, c.page, c.text, c.hidden, c.deleted, c.created_at,
                ch.label AS chapter_label, ch.number AS chapter_number,
                s.title AS series_title, s.slug AS series_slug
         FROM comments c
         JOIN chapters ch ON ch.id = c.chapter_id
         JOIN series s ON s.id = ch.series_id
         WHERE c.author_id = ?
           AND (? = 1 OR (c.deleted = 0 AND c.hidden = 0))
           AND (ch.status = 'published' OR ? = 1)
         ORDER BY c.created_at DESC, c.id DESC
         LIMIT ? OFFSET ?",
    )
    .bind(target.id)
    .bind(if can_see_moderated { 1i64 } else { 0i64 })
    .bind(if can_see_drafts { 1i64 } else { 0i64 })
    .bind(PROFILE_COMMENTS_PER_PAGE)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let comments = rows
        .into_iter()
        .map(|r| CommentHistoryItem {
            chapter_id: r.chapter_id,
            has_page: r.page.is_some(),
            page_num: r.page.unwrap_or(0),
            text: if r.deleted {
                "Комментарий удалён".to_string()
            } else {
                r.text
            },
            hidden: r.hidden,
            deleted: r.deleted,
            created_at: short_datetime(&r.created_at),
            chapter_label: format_chapter_label(&r.chapter_label, r.chapter_number),
            series_title: r.series_title,
            series_slug: r.series_slug,
        })
        .collect();

    let display_name = if target.display_name.trim().is_empty() {
        target.username.clone()
    } else {
        target.display_name.trim().to_string()
    };

    HtmlTemplate(ProfileTemplate {
        nav: NavContext::new("profile", viewer.as_ref()).with_banner(state.active_banner()),
        username: target.username.clone(),
        initial: initial_char(&display_name),
        display_name,
        role_label: role_display_label(&target.role),
        avatar_url: target.avatar_url,
        bio: target.bio,
        joined_date: short_date(&target.created_at),
        is_own,
        comments,
        total_comments,
        page,
        total_pages,
    })
    .into_response()
}

/// POST /account/profile
pub async fn update_profile_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<UpdateProfileForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let display_name = match normalize_display_name(&form.display_name) {
        Ok(v) => v,
        Err(msg) => {
            return Redirect::to(&format!("/account?err={}", url_encode(msg))).into_response()
        }
    };
    let bio = match normalize_bio(&form.bio) {
        Ok(v) => v,
        Err(msg) => {
            return Redirect::to(&format!("/account?err={}", url_encode(msg))).into_response()
        }
    };

    if let Err(err) = sqlx::query("UPDATE users SET display_name = ?, bio = ? WHERE id = ?")
        .bind(&display_name)
        .bind(&bio)
        .bind(user.id)
        .execute(&state.pool)
        .await
    {
        return Redirect::to(&format!(
            "/account?err={}",
            url_encode(&format!("Не удалось сохранить профиль: {err}"))
        ))
        .into_response();
    }
    Redirect::to("/account?ok=profile").into_response()
}

/// POST /account/avatar (multipart: _csrf, avatar)
pub async fn upload_avatar_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    mut multipart: Multipart,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    let mut csrf = String::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut crop_x: Option<f64> = None;
    let mut crop_y: Option<f64> = None;
    let mut crop_size: Option<f64> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name().unwrap_or("") {
            "_csrf" => {
                if let Ok(text) = field.text().await {
                    csrf = text;
                }
            }
            "crop_x" => {
                if let Ok(text) = field.text().await {
                    crop_x = text.trim().parse::<f64>().ok();
                }
            }
            "crop_y" => {
                if let Ok(text) = field.text().await {
                    crop_y = text.trim().parse::<f64>().ok();
                }
            }
            "crop_size" => {
                if let Ok(text) = field.text().await {
                    crop_size = text.trim().parse::<f64>().ok();
                }
            }
            "avatar" => match field.bytes().await {
                Ok(data) if !data.is_empty() => {
                    if data.len() > media::MAX_AVATAR_BYTES {
                        return Redirect::to(&format!(
                            "/account?err={}",
                            url_encode("Аватар слишком большой (максимум 25 МБ)")
                        ))
                        .into_response();
                    }
                    file_bytes = Some(data.to_vec());
                }
                Ok(_) => {}
                Err(err) => {
                    return Redirect::to(&format!(
                        "/account?err={}",
                        url_encode(&format!("Ошибка чтения файла: {err}"))
                    ))
                    .into_response();
                }
            },
            _ => {}
        }
    }

    if !verify_csrf_token(&user, &csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(bytes) = file_bytes else {
        return Redirect::to(&format!(
            "/account?err={}",
            url_encode("Выберите файл изображения для аватара")
        ))
        .into_response();
    };

    let crop = match (crop_x, crop_y, crop_size) {
        (Some(x), Some(y), Some(size)) => Some(media::AvatarCrop { x, y, size }),
        _ => None,
    };

    let media_dir = state.media_dir.clone();
    let user_id = user.id;
    let bytes_len = bytes.len();
    let saved = tokio::task::spawn_blocking(move || {
        media::save_user_avatar(&media_dir, user_id, &bytes, crop)
    })
    .await
    .map_err(|e| format!("Сбой задачи обработки аватара: {e}"))
    .and_then(|r| r);

    let avatar_url = match saved {
        Ok(url) => url,
        Err(msg) => {
            tracing::warn!("Ошибка загрузки аватара user_id={user_id} ({bytes_len} байт): {msg}");
            return Redirect::to(&format!("/account?err={}", url_encode(&msg))).into_response();
        }
    };

    if let Err(err) = sqlx::query("UPDATE users SET avatar_url = ? WHERE id = ?")
        .bind(&avatar_url)
        .bind(user.id)
        .execute(&state.pool)
        .await
    {
        return Redirect::to(&format!(
            "/account?err={}",
            url_encode(&format!("Не удалось обновить аватар в базе: {err}"))
        ))
        .into_response();
    }
    Redirect::to("/account?ok=avatar").into_response()
}

/// POST /account/avatar/delete
pub async fn delete_avatar_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CsrfOnlyForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/account").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    media::delete_user_avatar_file(&state.media_dir, &user.avatar_url);
    let _ = sqlx::query("UPDATE users SET avatar_url = '' WHERE id = ?")
        .bind(user.id)
        .execute(&state.pool)
        .await;
    Redirect::to("/account?ok=avatar_deleted").into_response()
}

/// GET /feed — лента уведомлений и ответов на комментарии пользователя.
pub async fn feed_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/feed").into_response();
    };

    let rows = sqlx::query_as::<_, NotificationRow>(
        "SELECT n.id, n.kind, n.target_url, n.preview, n.read_at, n.created_at,
                a.username AS actor_username, a.display_name AS actor_display_name, a.avatar_url AS actor_avatar_url
         FROM notifications n
         LEFT JOIN users a ON a.id = n.actor_id
         WHERE n.user_id = ?
         ORDER BY n.created_at DESC, n.id DESC
         LIMIT ?",
    )
    .bind(user.id)
    .bind(MAX_FEED_ITEMS)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let items: Vec<NotificationItem> = rows
        .into_iter()
        .map(|r| {
            let actor_username = r.actor_username.unwrap_or_default();
            let actor_name = match r.actor_display_name {
                Some(ref dn) if !dn.trim().is_empty() => dn.trim().to_string(),
                _ if !actor_username.is_empty() => actor_username.clone(),
                _ => "Пользователь".to_string(),
            };
            let target_url = safe_next_path(&r.target_url).to_string();
            NotificationItem {
                id: r.id,
                kind_label: notification_kind_label(&r.kind),
                target_url,
                preview: r.preview,
                is_unread: r.read_at.is_none(),
                created_at: short_datetime(&r.created_at),
                actor_initial: initial_char(&actor_name),
                actor_name,
                actor_username,
                actor_avatar_url: r.actor_avatar_url.unwrap_or_default(),
            }
        })
        .collect();

    let unread_count = user.unread_notifications;
    HtmlTemplate(FeedTemplate {
        nav: NavContext::new("feed", Some(&user)).with_banner(state.active_banner()),
        items,
        unread_count,
    })
    .into_response()
}

/// POST /feed/read-all
pub async fn mark_all_read(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CsrfOnlyForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/feed").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query(
        "UPDATE notifications
         SET read_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE user_id = ? AND read_at IS NULL",
    )
    .bind(user.id)
    .execute(&state.pool)
    .await;
    Redirect::to("/feed").into_response()
}

/// POST /feed/{id}/read
pub async fn mark_one_read(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<CsrfOnlyForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/feed").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query(
        "UPDATE notifications
         SET read_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ? AND user_id = ? AND read_at IS NULL",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.pool)
    .await;
    let next = if form.next.trim().is_empty() {
        "/feed"
    } else {
        safe_next_path(&form.next)
    };
    Redirect::to(next).into_response()
}
