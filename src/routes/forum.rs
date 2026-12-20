use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::media;
use crate::routes::admin::url_encode;
use crate::routes::{AppState, HtmlTemplate};

const TOPICS_PER_PAGE: i64 = 24;
const MAX_TITLE_CHARS: usize = 140;
const MAX_TOPIC_BODY_CHARS: usize = 8000;
const MAX_REPLY_BODY_CHARS: usize = 4000;
const SNIPPET_CHARS: usize = 180;

#[derive(Deserialize, Default)]
pub struct ForumQuery {
    #[serde(default)]
    pub cat: String,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub page: i64,
    #[serde(default)]
    pub topic: i64,
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Deserialize, Default)]
pub struct ForumNewQuery {
    #[serde(default)]
    pub cat: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Deserialize, Default)]
pub struct ForumTopicQuery {
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Deserialize)]
pub struct ForumCsrfForm {
    #[serde(default)]
    pub _csrf: String,
}

#[derive(Deserialize)]
pub struct EditTopicForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub category: String,
}

#[derive(Deserialize)]
pub struct EditPostForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub body: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct ForumCategoryItem {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub locked: bool,
    pub topic_count: i64,
}

#[derive(Debug, FromRow)]
struct TopicListDbRow {
    id: i64,
    category_name: String,
    author_username: Option<String>,
    author_display_name: Option<String>,
    author_avatar_url: Option<String>,
    author_role: Option<String>,
    title: String,
    body: String,
    image_path: String,
    pinned: bool,
    locked: bool,
    views: i64,
    like_count: i64,
    is_liked: bool,
    is_bookmarked: bool,
    reply_count: i64,
    updated_at: String,
}

#[derive(Debug, Clone)]
pub struct ForumTopicCard {
    pub id: i64,
    pub category_name: String,
    pub author_name: String,
    pub author_avatar_url: String,
    pub author_initial: String,
    pub author_role_label: &'static str,
    pub title: String,
    pub snippet: String,
    pub image_url: String,
    pub has_image: bool,
    pub pinned: bool,
    pub locked: bool,
    pub views: i64,
    pub like_count: i64,
    pub is_liked: bool,
    pub is_bookmarked: bool,
    pub reply_count: i64,
    pub replies_label: String,
    pub updated_short: String,
}

#[derive(Debug, FromRow)]
struct TopicDetailDbRow {
    id: i64,
    category_id: i64,
    category_name: String,
    author_id: Option<i64>,
    author_username: Option<String>,
    author_display_name: Option<String>,
    author_avatar_url: Option<String>,
    author_role: Option<String>,
    title: String,
    body: String,
    image_path: String,
    pinned: bool,
    locked: bool,
    views: i64,
    like_count: i64,
    is_liked: bool,
    is_bookmarked: bool,
    created_at: String,
}

#[derive(Debug, FromRow)]
struct ForumPostDbRow {
    id: i64,
    parent_id: Option<i64>,
    author_id: Option<i64>,
    author_username: Option<String>,
    author_display_name: Option<String>,
    author_avatar_url: Option<String>,
    author_role: Option<String>,
    body: String,
    image_path: String,
    pinned: bool,
    deleted: bool,
    like_count: i64,
    is_liked: bool,
    age_secs: i64,
    created_at: String,
}

#[derive(Debug, Clone)]
pub struct ForumPostView {
    pub id: i64,
    pub parent_id: i64,
    pub has_parent: bool,
    pub parent_author: String,
    pub parent_preview: String,
    pub author_username: String,
    pub author_name: String,
    pub author_avatar_url: String,
    pub author_initial: String,
    pub author_role_label: &'static str,
    pub body_html: String,
    pub body_raw: String,
    pub image_url: String,
    pub has_image: bool,
    pub pinned: bool,
    pub deleted: bool,
    pub like_count: i64,
    pub is_liked: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_report: bool,
    pub time_label: String,
}

#[derive(Debug, Clone)]
pub struct ForumTopicDetail {
    pub id: i64,
    pub category_name: String,
    pub author_username: String,
    pub author_name: String,
    pub author_avatar_url: String,
    pub author_initial: String,
    pub author_role_label: &'static str,
    pub title: String,
    pub body_html: String,
    pub image_url: String,
    pub has_image: bool,
    pub pinned: bool,
    pub locked: bool,
    pub views: i64,
    pub like_count: i64,
    pub is_liked: bool,
    pub is_bookmarked: bool,
    pub can_moderate: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_reply: bool,
    pub threaded_replies: bool,
    pub forum_max_images: i64,
    pub allow_comment_gifs: bool,
    pub reply_blocked_reason: String,
    pub created_ru: String,
    pub posts: Vec<ForumPostView>,
    pub reply_count: usize,
    pub comments_label: String,
    pub notice_ok: String,
    pub notice_err: String,
    pub csrf_token: String,
    pub is_logged_in: bool,
}

#[derive(Template)]
#[template(path = "forum.html")]
struct ForumTemplate {
    nav: NavContext,
    forum_disabled_banner: bool,
    categories: Vec<ForumCategoryItem>,
    active_cat: String,
    active_sort: &'static str,
    search_q: String,
    stats_summary: String,
    topics: Vec<ForumTopicCard>,
    page: i64,
    total_pages: i64,
    can_create_topic: bool,
    can_request_category: bool,
    forum_category_require_approval: bool,
    initial_topic_id: i64,
    initial_topic: Option<ForumTopicDetail>,
    notice_ok: String,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "forum_new.html")]
struct ForumNewTemplate {
    nav: NavContext,
    categories: Vec<ForumCategoryItem>,
    selected_cat: String,
    forum_max_images: i64,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "forum_edit.html")]
struct ForumEditTemplate {
    nav: NavContext,
    topic_id: i64,
    title: String,
    body: String,
    categories: Vec<ForumCategoryItem>,
    selected_cat: String,
    forum_max_images: i64,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "forum_topic.html")]
struct ForumTopicTemplate {
    nav: NavContext,
    topic: ForumTopicDetail,
}

#[derive(Template)]
#[template(path = "forum_topic_partial.html")]
struct ForumTopicPartialTemplate {
    topic: ForumTopicDetail,
}

fn short_datetime(ts: &str) -> String {
    if ts.len() >= 16 {
        format!("{} {}", &ts[0..10], &ts[11..16])
    } else {
        ts.to_string()
    }
}

fn ru_datetime(ts: &str) -> String {
    if ts.len() >= 16 {
        format!(
            "{}.{}.{}, {}",
            &ts[8..10],
            &ts[5..7],
            &ts[0..4],
            &ts[11..16]
        )
    } else {
        ts.to_string()
    }
}

fn relative_time_ru(age_secs: i64, ts: &str) -> String {
    if age_secs < 60 {
        "только что".to_string()
    } else if age_secs < 3600 {
        format!("{} мин. назад", age_secs / 60)
    } else if age_secs < 86_400 {
        format!("{} ч. назад", age_secs / 3600)
    } else if age_secs < 7 * 86_400 {
        format!("{} дн. назад", age_secs / 86_400)
    } else {
        ru_datetime(ts)
    }
}

fn comments_label(count: i64) -> String {
    format!(
        "{count} {}",
        plural_ru(count, "комментарий", "комментария", "комментариев")
    )
}

pub use crate::markdown::render_markdown;

fn author_display(username: &Option<String>, display_name: &Option<String>) -> (String, String) {
    let uname = username.clone().unwrap_or_default();
    let name = match display_name {
        Some(dn) if !dn.trim().is_empty() => dn.trim().to_string(),
        _ if !uname.is_empty() => uname.clone(),
        _ => "Удалённый пользователь".to_string(),
    };
    (uname, name)
}

fn role_badge_label(role: Option<&str>) -> &'static str {
    match role {
        Some("admin") => "Админ",
        Some("mod") => "Модератор",
        _ => "",
    }
}

fn plural_ru(n: i64, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let abs = n.abs() % 100;
    let last = abs % 10;
    if (11..=19).contains(&abs) {
        many
    } else if last == 1 {
        one
    } else if (2..=4).contains(&last) {
        few
    } else {
        many
    }
}

fn replies_label(count: i64) -> String {
    format!("{count} {}", plural_ru(count, "ответ", "ответа", "ответов"))
}

fn initial_char(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut iter = compact.chars();
    let head: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn media_url_for(rel: &str) -> String {
    let clean = rel.trim().trim_start_matches('/');
    if clean.is_empty() {
        String::new()
    } else {
        format!("/media/{clean}")
    }
}

async fn current_utc(pool: &sqlx::SqlitePool) -> String {
    sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .fetch_one(pool)
        .await
        .unwrap_or_default()
}

fn is_forum_accessible(state: &AppState, user: Option<&AuthUser>) -> bool {
    state.is_forum_enabled() || user.is_some_and(AuthUser::is_admin)
}

async fn user_posting_block(pool: &sqlx::SqlitePool, user: &AuthUser) -> Option<String> {
    if user.banned_at.is_some() {
        return Some("Ваш аккаунт заблокирован".to_string());
    }
    if user.approved_at.is_none() && !user.can_moderate() {
        return Some("Аккаунт ожидает подтверждения модератором".to_string());
    }
    if let Some(ref until) = user.muted_until {
        let now = current_utc(pool).await;
        if until.as_str() > now.as_str() {
            return Some(format!(
                "Вы не можете публиковать сообщения до {}",
                short_datetime(until)
            ));
        }
    }
    None
}

#[derive(Clone, Copy)]
struct ForumSettings {
    max_images: i64,
    allow_comment_gifs: bool,
    allow_user_categories: bool,
    category_require_approval: bool,
    category_limit_day: i64,
    category_limit_week: i64,
}

async fn load_forum_settings(pool: &sqlx::SqlitePool) -> ForumSettings {
    let max_images = crate::db::get_setting(pool, "forum_max_images", "5")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(5)
        .clamp(0, 10);
    let allow_comment_gifs =
        crate::db::get_setting(pool, "allow_forum_comment_gifs", "0").await == "1";
    let allow_user_categories =
        crate::db::get_setting(pool, "allow_user_forum_categories", "0").await == "1";
    let category_require_approval =
        crate::db::get_setting(pool, "forum_category_require_approval", "1").await != "0";
    let category_limit_day = crate::db::get_setting(pool, "forum_category_limit_day", "1")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(1)
        .clamp(1, 20);
    let category_limit_week = crate::db::get_setting(pool, "forum_category_limit_week", "3")
        .await
        .trim()
        .parse::<i64>()
        .unwrap_or(3)
        .clamp(1, 50);
    ForumSettings {
        max_images,
        allow_comment_gifs,
        allow_user_categories,
        category_require_approval,
        category_limit_day,
        category_limit_week,
    }
}

/// Проверяет Markdown-ссылки `/media/forum/...` в тексте: лимит фото и запрет GIF в темах (или когда GIF выключены).
fn validate_body_images(
    body: &str,
    extra_attachment_count: usize,
    max_images: i64,
    allow_gif: bool,
) -> Result<Vec<String>, String> {
    let urls = crate::markdown::extract_forum_image_urls(body);
    let total = urls.len() + extra_attachment_count;
    if total > max_images.max(0) as usize {
        return Err(format!(
            "Превышен лимит изображений (максимум {max_images})"
        ));
    }
    if !allow_gif
        && urls
            .iter()
            .any(|u| u.to_ascii_lowercase().ends_with(".gif"))
    {
        return Err(
            "GIF-файлы запрещены в темах и доступны только в комментариях, если опция включена."
                .to_string(),
        );
    }
    Ok(urls)
}

async fn mark_uploads_attached(pool: &sqlx::SqlitePool, urls: &[String]) {
    for url in urls {
        if let Some(rel) = url.strip_prefix("/media/") {
            let _ = sqlx::query("UPDATE forum_uploads SET attached = 1 WHERE rel_path = ?")
                .bind(rel)
                .execute(pool)
                .await;
        }
    }
}

/// Удаляет неприкреплённые загрузки форума старше 24 часов с диска и из БД.
pub async fn cleanup_orphan_forum_uploads(
    pool: &sqlx::SqlitePool,
    media_dir: &std::path::Path,
) -> usize {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, rel_path FROM forum_uploads
         WHERE attached = 0 AND created_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-24 hours')
         LIMIT 200",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut removed = 0usize;
    for (id, rel) in rows {
        if let Some(safe) = crate::thumbs::safe_media_rel(&rel) {
            let abs = media_dir.join(safe);
            if abs.is_file() {
                let _ = std::fs::remove_file(&abs);
            }
        }
        if sqlx::query("DELETE FROM forum_uploads WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await
            .is_ok()
        {
            removed += 1;
        }
    }
    removed
}

async fn load_categories(pool: &sqlx::SqlitePool) -> Vec<ForumCategoryItem> {
    sqlx::query_as::<_, ForumCategoryItem>(
        "SELECT c.slug, c.name, c.description, c.locked,
                (SELECT COUNT(*) FROM forum_topics t WHERE t.category_id = c.id AND t.deleted = 0) AS topic_count
         FROM forum_categories c
         WHERE c.status = 'approved'
         ORDER BY c.sort_order ASC, c.id ASC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

async fn load_topic_detail(
    state: &AppState,
    viewer: Option<&AuthUser>,
    topic_id: i64,
    count_view: bool,
    notice_ok: String,
    notice_err: String,
) -> Option<ForumTopicDetail> {
    if count_view {
        let _ =
            sqlx::query("UPDATE forum_topics SET views = views + 1 WHERE id = ? AND deleted = 0")
                .bind(topic_id)
                .execute(&state.pool)
                .await;
    }

    let viewer_id_sql = viewer.map(|u| u.id).unwrap_or(-1);
    let row = sqlx::query_as::<_, TopicDetailDbRow>(
        "SELECT t.id, t.category_id, c.name AS category_name,
                t.author_id, u.username AS author_username, u.display_name AS author_display_name,
                u.avatar_url AS author_avatar_url, u.role AS author_role,
                t.title, t.body, t.image_path, t.pinned, t.locked, t.views,
                (SELECT COUNT(*) FROM forum_likes fl WHERE fl.topic_id = t.id) AS like_count,
                EXISTS(SELECT 1 FROM forum_likes fl WHERE fl.topic_id = t.id AND fl.user_id = ?) AS is_liked,
                EXISTS(SELECT 1 FROM forum_bookmarks fb WHERE fb.topic_id = t.id AND fb.user_id = ?) AS is_bookmarked,
                t.created_at
         FROM forum_topics t
         JOIN forum_categories c ON c.id = t.category_id
         LEFT JOIN users u ON u.id = t.author_id
         WHERE t.id = ? AND t.deleted = 0",
    )
    .bind(viewer_id_sql)
    .bind(viewer_id_sql)
    .bind(topic_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()?;

    let _ = row.category_id;
    let raw_posts = sqlx::query_as::<_, ForumPostDbRow>(
        "SELECT p.id, p.parent_id, p.author_id, u.username AS author_username,
                u.display_name AS author_display_name, u.avatar_url AS author_avatar_url,
                u.role AS author_role,
                p.body, p.image_path, p.pinned, p.deleted,
                (SELECT COUNT(*) FROM forum_post_likes fpl WHERE fpl.post_id = p.id) AS like_count,
                EXISTS(SELECT 1 FROM forum_post_likes fpl WHERE fpl.post_id = p.id AND fpl.user_id = ?) AS is_liked,
                CAST(ROUND((julianday('now') - julianday(p.created_at)) * 86400) AS INTEGER) AS age_secs,
                p.created_at
         FROM forum_posts p
         LEFT JOIN users u ON u.id = p.author_id
         WHERE p.topic_id = ?
         ORDER BY p.pinned DESC, p.created_at ASC, p.id ASC",
    )
    .bind(viewer_id_sql)
    .bind(topic_id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let mut parent_meta: std::collections::HashMap<i64, (String, String)> =
        std::collections::HashMap::with_capacity(raw_posts.len());
    for p in &raw_posts {
        let (_, name) = author_display(&p.author_username, &p.author_display_name);
        let preview = if p.deleted {
            "[Сообщение удалено]".to_string()
        } else if !p.body.trim().is_empty() {
            truncate_chars(&p.body, 90)
        } else {
            "[Изображение]".to_string()
        };
        parent_meta.insert(p.id, (name, preview));
    }

    let can_moderate = viewer.is_some_and(AuthUser::can_moderate);
    let viewer_id = viewer.map(|u| u.id);
    let threaded_replies = state.is_forum_threaded_replies();
    let mut visible_count = 0usize;
    let posts: Vec<ForumPostView> = raw_posts
        .into_iter()
        .map(|p| {
            if !p.deleted {
                visible_count += 1;
            }
            let (author_username, author_name) =
                author_display(&p.author_username, &p.author_display_name);
            let (has_parent, parent_id, parent_author, parent_preview) = if threaded_replies {
                match p.parent_id {
                    Some(pid) => match parent_meta.get(&pid) {
                        Some((an, pv)) => (true, pid, an.clone(), pv.clone()),
                        None => (false, 0, String::new(), String::new()),
                    },
                    None => (false, 0, String::new(), String::new()),
                }
            } else {
                (false, 0, String::new(), String::new())
            };
            let image_url = if p.deleted {
                String::new()
            } else {
                media_url_for(&p.image_path)
            };
            let has_image = !image_url.is_empty();
            let can_delete =
                !p.deleted && (can_moderate || (viewer_id.is_some() && viewer_id == p.author_id));
            let can_report = !p.deleted && viewer_id.is_some() && viewer_id != p.author_id;
            let body_raw = if p.deleted {
                String::new()
            } else {
                p.body.clone()
            };
            let body_html = if p.deleted {
                String::new()
            } else {
                render_markdown(&p.body)
            };
            ForumPostView {
                id: p.id,
                parent_id,
                has_parent,
                parent_author,
                parent_preview,
                author_initial: initial_char(&author_name),
                author_role_label: role_badge_label(p.author_role.as_deref()),
                author_username,
                author_name,
                author_avatar_url: p.author_avatar_url.unwrap_or_default(),
                body_html,
                body_raw,
                image_url,
                has_image,
                pinned: p.pinned,
                deleted: p.deleted,
                like_count: p.like_count,
                is_liked: p.is_liked,
                can_edit: can_delete,
                can_delete,
                can_report,
                time_label: relative_time_ru(p.age_secs, &p.created_at),
            }
        })
        .collect();

    let (can_reply, reply_blocked_reason) = match viewer {
        None => (false, String::new()),
        Some(u) => {
            if row.locked && !u.can_moderate() {
                (false, "Тема закрыта для новых ответов".to_string())
            } else if let Some(msg) = user_posting_block(&state.pool, u).await {
                (false, msg)
            } else {
                (true, String::new())
            }
        }
    };

    let (author_username, author_name) =
        author_display(&row.author_username, &row.author_display_name);
    let image_url = media_url_for(&row.image_path);
    let has_image = !image_url.is_empty();
    let can_delete = can_moderate || (viewer_id.is_some() && viewer_id == row.author_id);

    let fsettings = load_forum_settings(&state.pool).await;
    Some(ForumTopicDetail {
        id: row.id,
        category_name: row.category_name,
        author_initial: initial_char(&author_name),
        author_role_label: role_badge_label(row.author_role.as_deref()),
        author_username,
        author_name,
        author_avatar_url: row.author_avatar_url.unwrap_or_default(),
        title: row.title,
        body_html: render_markdown(&row.body),
        image_url,
        has_image,
        pinned: row.pinned,
        locked: row.locked,
        views: row.views,
        like_count: row.like_count,
        is_liked: row.is_liked,
        is_bookmarked: row.is_bookmarked,
        can_moderate,
        can_edit: can_delete,
        can_delete,
        can_reply,
        threaded_replies,
        forum_max_images: fsettings.max_images,
        allow_comment_gifs: fsettings.allow_comment_gifs,
        reply_blocked_reason,
        created_ru: ru_datetime(&row.created_at),
        posts,
        reply_count: visible_count,
        comments_label: comments_label(visible_count as i64),
        notice_ok,
        notice_err,
        csrf_token: viewer.map(|u| u.csrf_token.clone()).unwrap_or_default(),
        is_logged_in: viewer.is_some(),
    })
}

fn partial_response(topic: ForumTopicDetail, status: StatusCode) -> Response {
    let mut res = (status, HtmlTemplate(ForumTopicPartialTemplate { topic })).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn wants_partial(headers: &HeaderMap) -> bool {
    headers
        .get("x-forum-partial")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn like_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('%');
    for ch in input.chars() {
        match ch {
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

/// GET /forum
pub async fn forum_index(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<ForumQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }

    let categories = load_categories(&state.pool).await;
    let active_cat = q.cat.trim().to_ascii_lowercase();
    let search_q = q.q.trim().to_string();
    let viewer_id_sql = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let active_sort: &'static str = match q.sort.trim().to_ascii_lowercase().as_str() {
        "replies" => "replies",
        "views" => "views",
        "images" => "images",
        "saved" if user.is_some() => "saved",
        _ => "new",
    };
    let only_images = if active_sort == "images" { 1i64 } else { 0i64 };
    let only_saved = if active_sort == "saved" { 1i64 } else { 0i64 };

    let page = q.page.max(1);
    let offset = (page - 1) * TOPICS_PER_PAGE;
    let has_cat = !active_cat.is_empty();
    let has_q = !search_q.is_empty();
    let pattern = like_escape(&search_q);

    let (total_topics, total_replies): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),
                COALESCE(SUM((SELECT COUNT(*) FROM forum_posts p WHERE p.topic_id = t.id AND p.deleted = 0)), 0)
         FROM forum_topics t
         JOIN forum_categories c ON c.id = t.category_id
         WHERE t.deleted = 0
           AND (? = 0 OR LOWER(c.slug) = ?)
           AND (? = 0 OR t.title LIKE ? ESCAPE '\\' OR t.body LIKE ? ESCAPE '\\')
           AND (? = 0 OR t.image_path <> '')
           AND (? = 0 OR EXISTS(SELECT 1 FROM forum_bookmarks fb WHERE fb.topic_id = t.id AND fb.user_id = ?))",
    )
    .bind(has_cat as i64)
    .bind(&active_cat)
    .bind(has_q as i64)
    .bind(&pattern)
    .bind(&pattern)
    .bind(only_images)
    .bind(only_saved)
    .bind(viewer_id_sql)
    .fetch_one(&state.pool)
    .await
    .unwrap_or((0, 0));

    let stats_summary = format!(
        "{total_topics} {} · {total_replies} {}",
        plural_ru(total_topics, "тема", "темы", "тем"),
        plural_ru(total_replies, "ответ", "ответа", "ответов"),
    );

    let total_pages = ((total_topics + TOPICS_PER_PAGE - 1) / TOPICS_PER_PAGE).max(1);
    let safe_page = page.min(total_pages);
    let safe_offset = if safe_page != page {
        (safe_page - 1) * TOPICS_PER_PAGE
    } else {
        offset
    };

    let order_by = match active_sort {
        "replies" => "t.pinned DESC, reply_count DESC, t.updated_at DESC, t.id DESC",
        "views" => "t.pinned DESC, t.views DESC, t.updated_at DESC, t.id DESC",
        _ => "t.pinned DESC, t.updated_at DESC, t.id DESC",
    };

    let list_sql = format!(
        "SELECT t.id, c.name AS category_name,
                u.username AS author_username, u.display_name AS author_display_name,
                u.avatar_url AS author_avatar_url, u.role AS author_role,
                t.title, t.body, t.image_path, t.pinned, t.locked, t.views,
                (SELECT COUNT(*) FROM forum_likes fl WHERE fl.topic_id = t.id) AS like_count,
                EXISTS(SELECT 1 FROM forum_likes fl WHERE fl.topic_id = t.id AND fl.user_id = ?) AS is_liked,
                EXISTS(SELECT 1 FROM forum_bookmarks fb WHERE fb.topic_id = t.id AND fb.user_id = ?) AS is_bookmarked,
                (SELECT COUNT(*) FROM forum_posts p WHERE p.topic_id = t.id AND p.deleted = 0) AS reply_count,
                t.updated_at
         FROM forum_topics t
         JOIN forum_categories c ON c.id = t.category_id
         LEFT JOIN users u ON u.id = t.author_id
         WHERE t.deleted = 0
           AND (? = 0 OR LOWER(c.slug) = ?)
           AND (? = 0 OR t.title LIKE ? ESCAPE '\\' OR t.body LIKE ? ESCAPE '\\')
           AND (? = 0 OR t.image_path <> '')
           AND (? = 0 OR EXISTS(SELECT 1 FROM forum_bookmarks fb WHERE fb.topic_id = t.id AND fb.user_id = ?))
         ORDER BY {order_by}
         LIMIT ? OFFSET ?"
    );

    let rows = sqlx::query_as::<_, TopicListDbRow>(&list_sql)
        .bind(viewer_id_sql)
        .bind(viewer_id_sql)
        .bind(has_cat as i64)
        .bind(&active_cat)
        .bind(has_q as i64)
        .bind(&pattern)
        .bind(&pattern)
        .bind(only_images)
        .bind(only_saved)
        .bind(viewer_id_sql)
        .bind(TOPICS_PER_PAGE)
        .bind(safe_offset)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();

    let topics = rows
        .into_iter()
        .map(|r| {
            let (_, author_name) = author_display(&r.author_username, &r.author_display_name);
            let image_url = media_url_for(&r.image_path);
            let has_image = !image_url.is_empty();
            ForumTopicCard {
                id: r.id,
                category_name: r.category_name,
                author_initial: initial_char(&author_name),
                author_role_label: role_badge_label(r.author_role.as_deref()),
                author_name,
                author_avatar_url: r.author_avatar_url.unwrap_or_default(),
                title: r.title,
                snippet: truncate_chars(&r.body, SNIPPET_CHARS),
                image_url,
                has_image,
                pinned: r.pinned,
                locked: r.locked,
                views: r.views,
                like_count: r.like_count,
                is_liked: r.is_liked,
                is_bookmarked: r.is_bookmarked,
                replies_label: replies_label(r.reply_count),
                reply_count: r.reply_count,
                updated_short: short_datetime(&r.updated_at),
            }
        })
        .collect();

    let initial_topic = if q.topic > 0 {
        load_topic_detail(
            &state,
            user.as_ref(),
            q.topic,
            true,
            String::new(),
            String::new(),
        )
        .await
    } else {
        None
    };
    let initial_topic_id = initial_topic.as_ref().map(|t| t.id).unwrap_or(0);

    let fsettings = load_forum_settings(&state.pool).await;
    let can_create_topic = match user.as_ref() {
        None => false,
        Some(u) => user_posting_block(&state.pool, u).await.is_none(),
    };
    let can_request_category = can_create_topic && fsettings.allow_user_categories;

    let notice_ok = match q.ok.as_str() {
        "deleted" => "Тема удалена.".to_string(),
        "cat_requested" => "Заявка на категорию отправлена на модерацию.".to_string(),
        "cat_created" => "Категория создана.".to_string(),
        _ => String::new(),
    };

    HtmlTemplate(ForumTemplate {
        nav: NavContext::new("forum", user.as_ref()).with_state(&state),
        forum_disabled_banner: !state.is_forum_enabled(),
        categories,
        active_cat,
        active_sort,
        search_q,
        stats_summary,
        topics,
        page: safe_page,
        total_pages,
        can_create_topic,
        can_request_category,
        forum_category_require_approval: fsettings.category_require_approval,
        initial_topic_id,
        initial_topic,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

/// GET /forum/new
pub async fn forum_new_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<ForumNewQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let Some(user) = user else {
        return Redirect::to("/login?next=/forum/new").into_response();
    };
    if let Some(msg) = user_posting_block(&state.pool, &user).await {
        return Redirect::to(&format!("/forum?err={}", url_encode(&msg))).into_response();
    }
    let can_mod = user.can_moderate();
    let categories: Vec<ForumCategoryItem> = load_categories(&state.pool)
        .await
        .into_iter()
        .filter(|c| can_mod || !c.locked)
        .collect();
    let selected_cat = if categories.iter().any(|c| c.slug == q.cat) {
        q.cat
    } else {
        categories
            .first()
            .map(|c| c.slug.clone())
            .unwrap_or_default()
    };

    let fsettings = load_forum_settings(&state.pool).await;
    HtmlTemplate(ForumNewTemplate {
        nav: NavContext::new("forum", Some(&user)).with_state(&state),
        categories,
        selected_cat,
        forum_max_images: fsettings.max_images,
        notice_err: q.err,
    })
    .into_response()
}

/// POST /forum/topics
pub async fn create_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    mut multipart: Multipart,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(user) = user else {
        return Redirect::to("/login?next=/forum/new").into_response();
    };
    if let Some(msg) = user_posting_block(&state.pool, &user).await {
        return Redirect::to(&format!("/forum?err={}", url_encode(&msg))).into_response();
    }

    let mut csrf_token = String::new();
    let mut category_slug = String::new();
    let mut title = String::new();
    let mut body = String::new();
    let mut image_name = String::new();
    let mut image_bytes: Option<Vec<u8>> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let fname = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() && !fname.is_empty() {
                    image_name = fname;
                    image_bytes = Some(bytes.to_vec());
                }
            }
            continue;
        }
        let val = field.text().await.unwrap_or_default();
        match name.as_str() {
            "_csrf" => csrf_token = val.trim().to_string(),
            "category" => category_slug = val.trim().to_ascii_lowercase(),
            "title" => title = val.trim().to_string(),
            "body" => {
                body = val
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .trim()
                    .to_string()
            }
            _ => {}
        }
    }

    if !verify_csrf_token(&user, &csrf_token) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    if !state.rate_limiter.allow_forum_post(user.id) {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("Слишком частая публикация — подождите немного")
        ))
        .into_response();
    }

    let title_len = title.chars().count();
    if title_len < 3 || title_len > MAX_TITLE_CHARS {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("Заголовок темы должен быть от 3 до 140 символов")
        ))
        .into_response();
    }
    if body.chars().count() > MAX_TOPIC_BODY_CHARS {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("Текст темы не должен быть длиннее 8000 символов")
        ))
        .into_response();
    }
    if body.is_empty() && image_bytes.is_none() {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("Добавьте текст или прикрепите изображение")
        ))
        .into_response();
    }
    let fsettings = load_forum_settings(&state.pool).await;
    let extra_img = usize::from(image_bytes.is_some());
    let md_urls = match validate_body_images(&body, extra_img, fsettings.max_images, false) {
        Ok(u) => u,
        Err(msg) => {
            return Redirect::to(&format!("/forum/new?err={}", url_encode(&msg))).into_response();
        }
    };

    if let Some(ref bytes) = image_bytes {
        if media::allowed_image_ext(&image_name).is_none()
            || image_name.to_ascii_lowercase().ends_with(".gif")
        {
            return Redirect::to(&format!(
                "/forum/new?err={}",
                url_encode("В темах поддерживаются только статичные изображения jpg, png, webp (GIF запрещён)")
            ))
            .into_response();
        }
        if bytes.len() > media::MAX_FORUM_IMAGE_BYTES {
            return Redirect::to(&format!(
                "/forum/new?err={}",
                url_encode("Изображение слишком большое (максимум 25 МБ)")
            ))
            .into_response();
        }
    }

    let cat_row: Option<(i64, bool)> = sqlx::query_as(
        "SELECT id, locked FROM forum_categories WHERE LOWER(slug) = ? AND status = 'approved'",
    )
    .bind(&category_slug)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((cat_id, cat_locked)) = cat_row else {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("Выбранная категория не найдена")
        ))
        .into_response();
    };
    if cat_locked && !user.can_moderate() {
        return Redirect::to(&format!(
            "/forum/new?err={}",
            url_encode("В эту категорию могут писать только модераторы")
        ))
        .into_response();
    }

    let insert = sqlx::query(
        "INSERT INTO forum_topics (category_id, author_id, title, body)
         VALUES (?, ?, ?, ?)",
    )
    .bind(cat_id)
    .bind(user.id)
    .bind(&title)
    .bind(&body)
    .execute(&state.pool)
    .await;
    let topic_id = match insert {
        Ok(res) => res.last_insert_rowid(),
        Err(err) => {
            return Redirect::to(&format!(
                "/forum/new?err={}",
                url_encode(&format!("Не удалось создать тему: {err}"))
            ))
            .into_response();
        }
    };

    if let Some(bytes) = image_bytes {
        let media_dir = state.media_dir.clone();
        match tokio::task::spawn_blocking(move || {
            media::save_forum_image(&media_dir, "topic", topic_id, &bytes)
        })
        .await
        {
            Ok(Ok(rel)) => {
                let _ = sqlx::query("UPDATE forum_topics SET image_path = ? WHERE id = ?")
                    .bind(&rel)
                    .bind(topic_id)
                    .execute(&state.pool)
                    .await;
            }
            Ok(Err(err)) => {
                tracing::warn!("Ошибка загрузки картинки в тему форума {topic_id}: {err}");
                let _ = sqlx::query("DELETE FROM forum_topics WHERE id = ?")
                    .bind(topic_id)
                    .execute(&state.pool)
                    .await;
                return Redirect::to(&format!("/forum/new?err={}", url_encode(&err)))
                    .into_response();
            }
            Err(_) => {
                let _ = sqlx::query("DELETE FROM forum_topics WHERE id = ?")
                    .bind(topic_id)
                    .execute(&state.pool)
                    .await;
                return Redirect::to(&format!(
                    "/forum/new?err={}",
                    url_encode("Не удалось обработать изображение")
                ))
                .into_response();
            }
        }
    }
    mark_uploads_attached(&state.pool, &md_urls).await;

    Redirect::to(&format!("/forum/t/{topic_id}?ok=created")).into_response()
}

/// GET /forum/t/{id}
pub async fn forum_topic_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    Query(q): Query<ForumTopicQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let notice_ok = match q.ok.as_str() {
        "created" => "Тема опубликована.".to_string(),
        "edited" => "Изменения сохранены.".to_string(),
        "replied" => "Ответ добавлен.".to_string(),
        "pinned" => "Статус закрепления обновлён.".to_string(),
        "locked" => "Статус темы обновлён.".to_string(),
        "post_deleted" => "Сообщение удалено.".to_string(),
        _ => String::new(),
    };
    let Some(topic) =
        load_topic_detail(&state, user.as_ref(), topic_id, true, notice_ok, q.err).await
    else {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    };

    HtmlTemplate(ForumTopicTemplate {
        nav: NavContext::new("forum", user.as_ref()).with_state(&state),
        topic,
    })
    .into_response()
}

/// GET /forum/t/{id}/partial
pub async fn forum_topic_partial(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(topic) = load_topic_detail(
        &state,
        user.as_ref(),
        topic_id,
        true,
        String::new(),
        String::new(),
    )
    .await
    else {
        return (StatusCode::NOT_FOUND, "Тема не найдена или удалена").into_response();
    };
    partial_response(topic, StatusCode::OK)
}

/// POST /forum/t/{id}/reply
pub async fn reply_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let as_partial = wants_partial(&headers);
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(user) = user else {
        if as_partial {
            return (
                StatusCode::UNAUTHORIZED,
                "Войдите в аккаунт, чтобы ответить",
            )
                .into_response();
        }
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };

    let topic_meta: Option<(Option<i64>, bool, bool)> =
        sqlx::query_as("SELECT author_id, locked, deleted FROM forum_topics WHERE id = ?")
            .bind(topic_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((topic_author_id, topic_locked, topic_deleted)) = topic_meta else {
        return (StatusCode::NOT_FOUND, "Тема не найдена").into_response();
    };
    if topic_deleted {
        return (StatusCode::NOT_FOUND, "Тема удалена").into_response();
    }

    let fail = |state: AppState, user: AuthUser, msg: String, status: StatusCode| async move {
        if as_partial {
            if let Some(detail) = load_topic_detail(
                &state,
                Some(&user),
                topic_id,
                false,
                String::new(),
                msg.clone(),
            )
            .await
            {
                return partial_response(detail, status);
            }
            return (status, msg).into_response();
        }
        Redirect::to(&format!("/forum/t/{topic_id}?err={}", url_encode(&msg))).into_response()
    };

    if let Some(msg) = user_posting_block(&state.pool, &user).await {
        return fail(state, user, msg, StatusCode::FORBIDDEN).await;
    }
    if topic_locked && !user.can_moderate() {
        return fail(
            state,
            user,
            "Тема закрыта для новых ответов".to_string(),
            StatusCode::FORBIDDEN,
        )
        .await;
    }

    let mut csrf_token = String::new();
    let mut parent_raw = String::new();
    let mut body = String::new();
    let mut image_name = String::new();
    let mut image_bytes: Option<Vec<u8>> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let fname = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() && !fname.is_empty() {
                    image_name = fname;
                    image_bytes = Some(bytes.to_vec());
                }
            }
            continue;
        }
        let val = field.text().await.unwrap_or_default();
        match name.as_str() {
            "_csrf" => csrf_token = val.trim().to_string(),
            "parent_id" => parent_raw = val.trim().to_string(),
            "body" => {
                body = val
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .trim()
                    .to_string()
            }
            _ => {}
        }
    }

    if !verify_csrf_token(&user, &csrf_token) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    if !state.rate_limiter.allow_forum_post(user.id) {
        return fail(
            state,
            user,
            "Слишком частые сообщения — подождите немного".to_string(),
            StatusCode::TOO_MANY_REQUESTS,
        )
        .await;
    }
    if body.chars().count() > MAX_REPLY_BODY_CHARS {
        return fail(
            state,
            user,
            "Ответ не должен быть длиннее 4000 символов".to_string(),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    if body.is_empty() && image_bytes.is_none() {
        return fail(
            state,
            user,
            "Введите текст ответа или прикрепите изображение".to_string(),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    let fsettings = load_forum_settings(&state.pool).await;
    let md_urls = match validate_body_images(
        &body,
        usize::from(image_bytes.is_some()),
        fsettings.max_images,
        fsettings.allow_comment_gifs,
    ) {
        Ok(u) => u,
        Err(msg) => return fail(state, user, msg, StatusCode::BAD_REQUEST).await,
    };
    if let Some(ref bytes) = image_bytes {
        let is_gif = image_name.to_ascii_lowercase().ends_with(".gif");
        if media::allowed_image_ext(&image_name).is_none() {
            return fail(
                state,
                user,
                "Поддерживаются только изображения jpg, png, webp, gif".to_string(),
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
        if is_gif && !fsettings.allow_comment_gifs {
            return fail(
                state,
                user,
                "GIF в комментариях отключены администратором".to_string(),
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
        let max_len = if is_gif {
            media::MAX_FORUM_GIF_BYTES
        } else {
            media::MAX_FORUM_IMAGE_BYTES
        };
        if bytes.len() > max_len {
            return fail(
                state,
                user,
                if is_gif {
                    "GIF слишком большой (максимум 10 МБ)".to_string()
                } else {
                    "Изображение слишком большое (максимум 25 МБ)".to_string()
                },
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
    }

    let mut parent_id: Option<i64> = None;
    let mut parent_author_id: Option<i64> = None;
    if !parent_raw.is_empty() && parent_raw != "0" {
        if let Ok(pid) = parent_raw.parse::<i64>() {
            let parent_row: Option<(i64, Option<i64>)> = sqlx::query_as(
                "SELECT id, author_id FROM forum_posts WHERE id = ? AND topic_id = ? AND deleted = 0",
            )
            .bind(pid)
            .bind(topic_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
            if let Some((valid_id, p_author)) = parent_row {
                parent_id = Some(valid_id);
                parent_author_id = p_author;
            }
        }
    }

    let insert = sqlx::query(
        "INSERT INTO forum_posts (topic_id, parent_id, author_id, body)
         VALUES (?, ?, ?, ?)",
    )
    .bind(topic_id)
    .bind(parent_id)
    .bind(user.id)
    .bind(&body)
    .execute(&state.pool)
    .await;
    let post_id = match insert {
        Ok(res) => res.last_insert_rowid(),
        Err(err) => {
            return fail(
                state,
                user,
                format!("Не удалось сохранить ответ: {err}"),
                StatusCode::INTERNAL_SERVER_ERROR,
            )
            .await;
        }
    };

    if let Some(bytes) = image_bytes {
        let media_dir = state.media_dir.clone();
        let allow_gif = fsettings.allow_comment_gifs;
        let uploader_id = user.id;
        match tokio::task::spawn_blocking(move || {
            media::save_forum_upload(&media_dir, uploader_id, &bytes, allow_gif)
        })
        .await
        {
            Ok(Ok((rel, _kind))) => {
                let _ = sqlx::query("UPDATE forum_posts SET image_path = ? WHERE id = ?")
                    .bind(&rel)
                    .bind(post_id)
                    .execute(&state.pool)
                    .await;
            }
            Ok(Err(err)) => {
                tracing::warn!("Ошибка загрузки картинки в ответ форума {post_id}: {err}");
                let _ = sqlx::query("DELETE FROM forum_posts WHERE id = ?")
                    .bind(post_id)
                    .execute(&state.pool)
                    .await;
                return fail(state, user, err, StatusCode::BAD_REQUEST).await;
            }
            Err(_) => {
                let _ = sqlx::query("DELETE FROM forum_posts WHERE id = ?")
                    .bind(post_id)
                    .execute(&state.pool)
                    .await;
                return fail(
                    state,
                    user,
                    "Не удалось обработать изображение".to_string(),
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
                .await;
            }
        }
    }
    mark_uploads_attached(&state.pool, &md_urls).await;

    let _ = sqlx::query(
        "UPDATE forum_topics SET updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
    )
    .bind(topic_id)
    .execute(&state.pool)
    .await;

    let preview = if body.is_empty() {
        "[Изображение]".to_string()
    } else {
        truncate_chars(&body, 140)
    };
    let target_url = format!("/forum/t/{topic_id}");
    if let Some(pid_author) = parent_author_id {
        if pid_author != user.id {
            let _ = sqlx::query(
                "INSERT INTO notifications (user_id, actor_id, kind, target_url, preview)
                 VALUES (?, ?, 'forum_reply', ?, ?)",
            )
            .bind(pid_author)
            .bind(user.id)
            .bind(&target_url)
            .bind(&preview)
            .execute(&state.pool)
            .await;
        }
    }
    if let Some(t_author) = topic_author_id {
        if t_author != user.id && Some(t_author) != parent_author_id {
            let _ = sqlx::query(
                "INSERT INTO notifications (user_id, actor_id, kind, target_url, preview)
                 VALUES (?, ?, 'forum_reply', ?, ?)",
            )
            .bind(t_author)
            .bind(user.id)
            .bind(&target_url)
            .bind(&preview)
            .execute(&state.pool)
            .await;
        }
    }

    if as_partial {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Ответ добавлен.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }

    Redirect::to(&format!("/forum/t/{topic_id}?ok=replied")).into_response()
}

/// POST /forum/t/{id}/pin
pub async fn toggle_pin_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };
    if !user.can_moderate() {
        return (StatusCode::FORBIDDEN, "Только для модераторов").into_response();
    }
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query("UPDATE forum_topics SET pinned = CASE WHEN pinned = 1 THEN 0 ELSE 1 END WHERE id = ? AND deleted = 0")
        .bind(topic_id)
        .execute(&state.pool)
        .await;
    if wants_partial(&headers) {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Статус закрепления обновлён.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }
    Redirect::to(&format!("/forum/t/{topic_id}?ok=pinned")).into_response()
}

/// POST /forum/t/{id}/lock
pub async fn toggle_lock_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };
    if !user.can_moderate() {
        return (StatusCode::FORBIDDEN, "Только для модераторов").into_response();
    }
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let _ = sqlx::query("UPDATE forum_topics SET locked = CASE WHEN locked = 1 THEN 0 ELSE 1 END WHERE id = ? AND deleted = 0")
        .bind(topic_id)
        .execute(&state.pool)
        .await;
    if wants_partial(&headers) {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Статус темы обновлён.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }
    Redirect::to(&format!("/forum/t/{topic_id}?ok=locked")).into_response()
}

/// POST /forum/t/{id}/like
pub async fn toggle_like_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let as_partial = wants_partial(&headers);
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(user) = user else {
        if as_partial {
            return (StatusCode::UNAUTHORIZED, "Войдите в аккаунт").into_response();
        }
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id FROM forum_topics WHERE id = ? AND deleted = 0")
            .bind(topic_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    if exists.is_none() {
        return (StatusCode::NOT_FOUND, "Тема не найдена").into_response();
    }
    let deleted_rows = sqlx::query("DELETE FROM forum_likes WHERE topic_id = ? AND user_id = ?")
        .bind(topic_id)
        .bind(user.id)
        .execute(&state.pool)
        .await
        .map(|r| r.rows_affected())
        .unwrap_or(0);
    let liked = if deleted_rows > 0 {
        false
    } else {
        let _ = sqlx::query("INSERT OR IGNORE INTO forum_likes (topic_id, user_id) VALUES (?, ?)")
            .bind(topic_id)
            .bind(user.id)
            .execute(&state.pool)
            .await;
        true
    };
    let like_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM forum_likes WHERE topic_id = ?")
        .bind(topic_id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    if as_partial {
        return axum::Json(serde_json::json!({
            "ok": true,
            "liked": liked,
            "likeCount": like_count,
        }))
        .into_response();
    }
    Redirect::to(&format!("/forum/t/{topic_id}")).into_response()
}

/// POST /forum/t/{id}/bookmark
pub async fn toggle_bookmark_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let as_partial = wants_partial(&headers);
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(user) = user else {
        if as_partial {
            return (StatusCode::UNAUTHORIZED, "Войдите в аккаунт").into_response();
        }
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id FROM forum_topics WHERE id = ? AND deleted = 0")
            .bind(topic_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    if exists.is_none() {
        return (StatusCode::NOT_FOUND, "Тема не найдена").into_response();
    }
    let deleted_rows =
        sqlx::query("DELETE FROM forum_bookmarks WHERE topic_id = ? AND user_id = ?")
            .bind(topic_id)
            .bind(user.id)
            .execute(&state.pool)
            .await
            .map(|r| r.rows_affected())
            .unwrap_or(0);
    let bookmarked = if deleted_rows > 0 {
        false
    } else {
        let _ =
            sqlx::query("INSERT OR IGNORE INTO forum_bookmarks (topic_id, user_id) VALUES (?, ?)")
                .bind(topic_id)
                .bind(user.id)
                .execute(&state.pool)
                .await;
        true
    };
    if as_partial {
        return axum::Json(serde_json::json!({
            "ok": true,
            "bookmarked": bookmarked,
        }))
        .into_response();
    }
    Redirect::to(&format!("/forum/t/{topic_id}")).into_response()
}

/// GET /forum/t/{id}/edit
pub async fn edit_topic_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    Query(q): Query<ForumTopicQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}/edit")).into_response();
    };
    let row: Option<(Option<i64>, String, String, String)> = sqlx::query_as(
        "SELECT t.author_id, t.title, t.body, c.slug
         FROM forum_topics t
         JOIN forum_categories c ON c.id = t.category_id
         WHERE t.id = ? AND t.deleted = 0",
    )
    .bind(topic_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((author_id, title, body, selected_cat)) = row else {
        return crate::routes::pages::not_found_fallback(OptionalUser(Some(user)), uri).await;
    };
    if !user.can_moderate() && author_id != Some(user.id) {
        return (StatusCode::FORBIDDEN, "Нет прав на редактирование темы").into_response();
    }
    let can_mod = user.can_moderate();
    let categories: Vec<ForumCategoryItem> = load_categories(&state.pool)
        .await
        .into_iter()
        .filter(|c| can_mod || !c.locked || c.slug == selected_cat)
        .collect();
    let fsettings = load_forum_settings(&state.pool).await;
    HtmlTemplate(ForumEditTemplate {
        nav: NavContext::new("forum", Some(&user)).with_state(&state),
        topic_id,
        title,
        body,
        categories,
        selected_cat,
        forum_max_images: fsettings.max_images,
        notice_err: q.err,
    })
    .into_response()
}

/// POST /forum/t/{id}/edit
pub async fn edit_topic_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    Form(form): Form<EditTopicForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}/edit")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let existing: Option<(Option<i64>, i64, String)> = sqlx::query_as(
        "SELECT author_id, category_id, image_path FROM forum_topics WHERE id = ? AND deleted = 0",
    )
    .bind(topic_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((author_id, current_cat_id, image_path)) = existing else {
        return (StatusCode::NOT_FOUND, "Тема не найдена").into_response();
    };
    if !user.can_moderate() && author_id != Some(user.id) {
        return (StatusCode::FORBIDDEN, "Нет прав на редактирование темы").into_response();
    }
    let title = form.title.trim();
    let title_len = title.chars().count();
    if title_len < 3 || title_len > MAX_TITLE_CHARS {
        return Redirect::to(&format!(
            "/forum/t/{topic_id}/edit?err={}",
            url_encode("Заголовок темы: 3–140 символов")
        ))
        .into_response();
    }
    let body = form
        .body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    if body.chars().count() > MAX_TOPIC_BODY_CHARS {
        return Redirect::to(&format!(
            "/forum/t/{topic_id}/edit?err={}",
            url_encode("Текст темы не должен быть длиннее 8000 символов")
        ))
        .into_response();
    }
    if body.is_empty() && image_path.is_empty() {
        return Redirect::to(&format!(
            "/forum/t/{topic_id}/edit?err={}",
            url_encode("Текст темы не может быть пустым")
        ))
        .into_response();
    }
    let fsettings = load_forum_settings(&state.pool).await;
    let md_urls = match validate_body_images(
        &body,
        usize::from(!image_path.is_empty()),
        fsettings.max_images,
        false,
    ) {
        Ok(u) => u,
        Err(msg) => {
            return Redirect::to(&format!(
                "/forum/t/{topic_id}/edit?err={}",
                url_encode(&msg)
            ))
            .into_response();
        }
    };
    let mut new_cat_id = current_cat_id;
    let cat_slug = form.category.trim().to_ascii_lowercase();
    if !cat_slug.is_empty() {
        let cat_row: Option<(i64, bool)> = sqlx::query_as(
            "SELECT id, locked FROM forum_categories WHERE LOWER(slug) = ? AND status = 'approved'",
        )
        .bind(&cat_slug)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
        if let Some((cid, locked)) = cat_row {
            if !locked || user.can_moderate() || cid == current_cat_id {
                new_cat_id = cid;
            }
        }
    }
    let _ = sqlx::query(
        "UPDATE forum_topics
         SET category_id = ?, title = ?, body = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(new_cat_id)
    .bind(title)
    .bind(&body)
    .bind(topic_id)
    .execute(&state.pool)
    .await;
    mark_uploads_attached(&state.pool, &md_urls).await;
    Redirect::to(&format!("/forum/t/{topic_id}?ok=edited")).into_response()
}

/// POST /forum/p/{id}/edit
pub async fn edit_post_submit(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(post_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<EditPostForm>,
) -> Response {
    let as_partial = wants_partial(&headers);
    let Some(user) = user else {
        if as_partial {
            return (StatusCode::UNAUTHORIZED, "Войдите в аккаунт").into_response();
        }
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let row: Option<(i64, Option<i64>, String)> = sqlx::query_as(
        "SELECT topic_id, author_id, image_path FROM forum_posts WHERE id = ? AND deleted = 0",
    )
    .bind(post_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((topic_id, author_id, image_path)) = row else {
        return (StatusCode::NOT_FOUND, "Комментарий не найден").into_response();
    };
    if !user.can_moderate() && author_id != Some(user.id) {
        return (StatusCode::FORBIDDEN, "Нет прав на редактирование").into_response();
    }
    let body = form
        .body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    if body.chars().count() > MAX_REPLY_BODY_CHARS || (body.is_empty() && image_path.is_empty()) {
        let msg = "Комментарий должен содержать от 1 до 4000 символов";
        if as_partial {
            if let Some(detail) = load_topic_detail(
                &state,
                Some(&user),
                topic_id,
                false,
                String::new(),
                msg.to_string(),
            )
            .await
            {
                return partial_response(detail, StatusCode::BAD_REQUEST);
            }
        }
        return Redirect::to(&format!("/forum/t/{topic_id}?err={}", url_encode(msg)))
            .into_response();
    }
    let fsettings = load_forum_settings(&state.pool).await;
    let md_urls = match validate_body_images(
        &body,
        usize::from(!image_path.is_empty()),
        fsettings.max_images,
        fsettings.allow_comment_gifs,
    ) {
        Ok(u) => u,
        Err(msg) => {
            if as_partial {
                if let Some(detail) = load_topic_detail(
                    &state,
                    Some(&user),
                    topic_id,
                    false,
                    String::new(),
                    msg.clone(),
                )
                .await
                {
                    return partial_response(detail, StatusCode::BAD_REQUEST);
                }
            }
            return Redirect::to(&format!("/forum/t/{topic_id}?err={}", url_encode(&msg)))
                .into_response();
        }
    };
    let _ = sqlx::query(
        "UPDATE forum_posts SET body = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
    )
    .bind(&body)
    .bind(post_id)
    .execute(&state.pool)
    .await;
    mark_uploads_attached(&state.pool, &md_urls).await;
    if as_partial {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Комментарий обновлён.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }
    Redirect::to(&format!("/forum/t/{topic_id}?ok=edited")).into_response()
}

/// POST /forum/uploads — асинхронная загрузка фото для вставки `![alt](/media/forum/...)` (с XHR-прогрессом).
pub async fn upload_forum_image(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Форум выключен" })),
        )
            .into_response();
    }
    let Some(user) = user else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Требуется вход" })),
        )
            .into_response();
    };
    if let Some(msg) = user_posting_block(&state.pool, &user).await {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response();
    }

    let mut csrf_field = String::new();
    let mut scope = "topic".to_string();
    let mut file_bytes: Option<Vec<u8>> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "_csrf" => csrf_field = field.text().await.unwrap_or_default(),
            "scope" => {
                scope = field
                    .text()
                    .await
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
            }
            "file" | "image" => {
                if let Ok(bytes) = field.bytes().await {
                    if !bytes.is_empty() {
                        file_bytes = Some(bytes.to_vec());
                    }
                }
            }
            _ => {}
        }
    }
    let csrf_hdr = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !verify_csrf_token(&user, csrf_field.trim()) && !verify_csrf_token(&user, csrf_hdr) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Неверный CSRF-токен" })),
        )
            .into_response();
    }

    let fsettings = load_forum_settings(&state.pool).await;
    if fsettings.max_images <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Загрузка изображений на форуме отключена администратором" })),
        )
            .into_response();
    }
    let Some(bytes) = file_bytes else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Файл не выбран" })),
        )
            .into_response();
    };
    let clean_scope = if scope == "post" { "post" } else { "topic" };
    let allow_gif = clean_scope == "post" && fsettings.allow_comment_gifs;
    let media_dir = state.media_dir.clone();
    let uid = user.id;
    let saved = tokio::task::spawn_blocking(move || {
        media::save_forum_upload(&media_dir, uid, &bytes, allow_gif)
    })
    .await;

    let (rel, kind) = match saved {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err })),
            )
                .into_response()
        }
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Не удалось обработать изображение" })),
            )
                .into_response()
        }
    };

    let _ = sqlx::query(
        "INSERT INTO forum_uploads (rel_path, uploader_id, kind, scope, attached)
         VALUES (?, ?, ?, ?, 0)",
    )
    .bind(&rel)
    .bind(user.id)
    .bind(kind)
    .bind(clean_scope)
    .execute(&state.pool)
    .await;

    Json(serde_json::json!({
        "url": format!("/media/{rel}"),
        "kind": kind,
        "maxImages": fsettings.max_images,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct CategoryRequestForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub description: String,
}

/// POST /forum/categories/request — предложение новой категории пользователем с БД-лимитами и премодерацией.
pub async fn request_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CategoryRequestForm>,
) -> Response {
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум выключен").into_response();
    }
    let Some(user) = user else {
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    if let Some(msg) = user_posting_block(&state.pool, &user).await {
        return Redirect::to(&format!("/forum?err={}", url_encode(&msg))).into_response();
    }
    let fsettings = load_forum_settings(&state.pool).await;
    if !fsettings.allow_user_categories {
        return (
            StatusCode::FORBIDDEN,
            "Создание категорий пользователями отключено администратором",
        )
            .into_response();
    }

    let name = form.name.trim();
    if name.chars().count() < 2 || name.chars().count() > 64 {
        return Redirect::to(&format!(
            "/forum?err={}",
            url_encode("Название категории должно быть от 2 до 64 символов")
        ))
        .into_response();
    }
    let raw_slug = if form.slug.trim().is_empty() {
        media::slugify(name)
    } else {
        media::slugify(&form.slug)
    };
    let slug = if raw_slug.is_empty() {
        format!("cat-{}", crate::auth::random_hex(3))
    } else {
        raw_slug
    };
    let description: String = form.description.trim().chars().take(240).collect();

    if !user.can_moderate() {
        let count_day: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM forum_categories
             WHERE created_by = ? AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 day')",
        )
        .bind(user.id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
        if count_day >= fsettings.category_limit_day {
            return Redirect::to(&format!(
                "/forum?err={}",
                url_encode(&format!(
                    "Лимит создания категорий: не более {} в сутки",
                    fsettings.category_limit_day
                ))
            ))
            .into_response();
        }
        let count_week: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM forum_categories
             WHERE created_by = ? AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-7 days')",
        )
        .bind(user.id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
        if count_week >= fsettings.category_limit_week {
            return Redirect::to(&format!(
                "/forum?err={}",
                url_encode(&format!(
                    "Лимит создания категорий: не более {} в неделю",
                    fsettings.category_limit_week
                ))
            ))
            .into_response();
        }
    }

    let status = if fsettings.category_require_approval && !user.can_moderate() {
        "pending"
    } else {
        "approved"
    };
    if let Err(err) = sqlx::query(
        "INSERT INTO forum_categories (slug, name, description, sort_order, locked, status, created_by)
         VALUES (?, ?, ?, 100, 0, ?, ?)",
    )
    .bind(&slug)
    .bind(name)
    .bind(&description)
    .bind(status)
    .bind(user.id)
    .execute(&state.pool)
    .await
    {
        return Redirect::to(&format!(
            "/forum?err={}",
            url_encode(&format!("Не удалось создать категорию (возможно, slug уже занят): {err}"))
        ))
        .into_response();
    }
    if status == "pending" {
        Redirect::to("/forum?ok=cat_requested").into_response()
    } else {
        Redirect::to(&format!("/forum?cat={}&ok=cat_created", url_encode(&slug))).into_response()
    }
}

/// POST /forum/t/{id}/delete
pub async fn delete_topic(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(topic_id): Path<i64>,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/forum/t/{topic_id}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let author_id: Option<Option<i64>> =
        sqlx::query_scalar("SELECT author_id FROM forum_topics WHERE id = ? AND deleted = 0")
            .bind(topic_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(author_id) = author_id else {
        return (StatusCode::NOT_FOUND, "Тема не найдена").into_response();
    };
    if !user.can_moderate() && author_id != Some(user.id) {
        return (StatusCode::FORBIDDEN, "Нет прав на удаление темы").into_response();
    }
    let _ = sqlx::query("UPDATE forum_topics SET deleted = 1 WHERE id = ?")
        .bind(topic_id)
        .execute(&state.pool)
        .await;
    Redirect::to("/forum?ok=deleted").into_response()
}

/// POST /forum/p/{id}/like
pub async fn toggle_like_post(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(post_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let as_partial = wants_partial(&headers);
    if !is_forum_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Форум недоступен").into_response();
    }
    let Some(user) = user else {
        if as_partial {
            return (StatusCode::UNAUTHORIZED, "Войдите в аккаунт").into_response();
        }
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let topic_id: Option<i64> =
        sqlx::query_scalar("SELECT topic_id FROM forum_posts WHERE id = ? AND deleted = 0")
            .bind(post_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(topic_id) = topic_id else {
        return (StatusCode::NOT_FOUND, "Комментарий не найден").into_response();
    };
    let removed = sqlx::query("DELETE FROM forum_post_likes WHERE post_id = ? AND user_id = ?")
        .bind(post_id)
        .bind(user.id)
        .execute(&state.pool)
        .await
        .map(|r| r.rows_affected())
        .unwrap_or(0);
    let liked = if removed > 0 {
        false
    } else {
        let _ =
            sqlx::query("INSERT OR IGNORE INTO forum_post_likes (post_id, user_id) VALUES (?, ?)")
                .bind(post_id)
                .bind(user.id)
                .execute(&state.pool)
                .await;
        true
    };
    let like_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM forum_post_likes WHERE post_id = ?")
            .bind(post_id)
            .fetch_one(&state.pool)
            .await
            .unwrap_or(0);
    if as_partial {
        return axum::Json(serde_json::json!({
            "ok": true,
            "liked": liked,
            "likeCount": like_count,
        }))
        .into_response();
    }
    Redirect::to(&format!("/forum/t/{topic_id}")).into_response()
}

/// POST /forum/p/{id}/pin
pub async fn toggle_pin_post(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(post_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !user.can_moderate() {
        return (StatusCode::FORBIDDEN, "Только для модераторов").into_response();
    }
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let topic_id: Option<i64> =
        sqlx::query_scalar("SELECT topic_id FROM forum_posts WHERE id = ? AND deleted = 0")
            .bind(post_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(topic_id) = topic_id else {
        return (StatusCode::NOT_FOUND, "Комментарий не найден").into_response();
    };
    let _ = sqlx::query(
        "UPDATE forum_posts SET pinned = CASE WHEN pinned = 1 THEN 0 ELSE 1 END WHERE id = ?",
    )
    .bind(post_id)
    .execute(&state.pool)
    .await;
    if wants_partial(&headers) {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Закрепление комментария обновлено.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }
    Redirect::to(&format!("/forum/t/{topic_id}")).into_response()
}

/// POST /forum/p/{id}/report
pub async fn report_post(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(post_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let as_partial = wants_partial(&headers);
    let Some(user) = user else {
        if as_partial {
            return (StatusCode::UNAUTHORIZED, "Войдите в аккаунт").into_response();
        }
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let topic_id: Option<i64> =
        sqlx::query_scalar("SELECT topic_id FROM forum_posts WHERE id = ? AND deleted = 0")
            .bind(post_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(topic_id) = topic_id else {
        return (StatusCode::NOT_FOUND, "Комментарий не найден").into_response();
    };
    let _ = sqlx::query(
        "INSERT OR IGNORE INTO forum_post_reports (post_id, reporter_id, reason)
         VALUES (?, ?, 'Жалоба пользователя')",
    )
    .bind(post_id)
    .bind(user.id)
    .execute(&state.pool)
    .await;
    if as_partial {
        return axum::Json(serde_json::json!({
            "ok": true,
            "message": "Жалоба отправлена модераторам.",
        }))
        .into_response();
    }
    Redirect::to(&format!("/forum/t/{topic_id}?ok=replied")).into_response()
}

/// POST /forum/p/{id}/delete
pub async fn delete_post(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(post_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ForumCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login?next=/forum").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let row: Option<(i64, Option<i64>)> =
        sqlx::query_as("SELECT topic_id, author_id FROM forum_posts WHERE id = ? AND deleted = 0")
            .bind(post_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((topic_id, author_id)) = row else {
        return (StatusCode::NOT_FOUND, "Сообщение не найдено").into_response();
    };
    if !user.can_moderate() && author_id != Some(user.id) {
        return (StatusCode::FORBIDDEN, "Нет прав на удаление сообщения").into_response();
    }
    let _ = sqlx::query("UPDATE forum_posts SET deleted = 1 WHERE id = ?")
        .bind(post_id)
        .execute(&state.pool)
        .await;
    if wants_partial(&headers) {
        if let Some(detail) = load_topic_detail(
            &state,
            Some(&user),
            topic_id,
            false,
            "Сообщение удалено.".to_string(),
            String::new(),
        )
        .await
        {
            return partial_response(detail, StatusCode::OK);
        }
    }
    Redirect::to(&format!("/forum/t/{topic_id}?ok=post_deleted")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::Request;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_state() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrate");
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role, approved_at)
             VALUES
               (1, 'alice', 'hash', 'user', strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
               (2, 'bob', 'hash', 'user', strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
               (3, 'moduser', 'hash', 'mod', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
        )
        .execute(&pool)
        .await
        .expect("seed users");
        AppState {
            pool,
            media_dir: std::env::temp_dir()
                .join(format!("mrv-forum-test-{}", crate::auth::random_hex(4))),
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

    async fn test_user(state: &AppState, user_id: i64) -> AuthUser {
        let (_, csrf) = crate::auth::create_session(&state.pool, user_id, 3600)
            .await
            .expect("create session");
        let (username, role): (String, String) =
            sqlx::query_as("SELECT username, role FROM users WHERE id = ?")
                .bind(user_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        AuthUser {
            id: user_id,
            username,
            display_name: String::new(),
            bio: String::new(),
            role,
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: csrf,
            unread_notifications: 0,
        }
    }

    async fn make_multipart(state: &AppState, fields: &[(&str, &str)]) -> Multipart {
        let boundary = "----mrvtestbound";
        let mut out = Vec::new();
        for (k, v) in fields {
            out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
            );
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let req = Request::builder()
            .method("POST")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(out))
            .unwrap();
        Multipart::from_request(req, state).await.unwrap()
    }

    async fn body_string(res: Response) -> String {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn forum_topic_reply_notifications_and_permissions() {
        let state = test_state().await;
        let alice = test_user(&state, 1).await;
        let bob = test_user(&state, 2).await;
        let moduser = test_user(&state, 3).await;

        let mp = make_multipart(
            &state,
            &[
                ("_csrf", &alice.csrf_token),
                ("category", "general"),
                ("title", "Первая тема <script>alert(1)</script>"),
                ("body", "Привет, форум!"),
            ],
        )
        .await;
        let res = create_topic(State(state.clone()), OptionalUser(Some(alice.clone())), mp).await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get(header::LOCATION).unwrap(),
            "/forum/t/1?ok=created"
        );

        // Индекс и partial экранируют HTML
        let res = forum_index(
            State(state.clone()),
            OptionalUser(None),
            Query(ForumQuery::default()),
            "/forum".parse().unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_string(res).await;
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));

        let res = forum_topic_partial(State(state.clone()), OptionalUser(None), Path(1)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let partial_html = body_string(res).await;
        assert!(!partial_html.contains("<!doctype html>"));
        assert!(partial_html.contains("Привет, форум!"));

        // Bob отвечает в тему -> создаётся notification с kind='forum_reply' для Alice
        let mp = make_multipart(
            &state,
            &[("_csrf", &bob.csrf_token), ("body", "Отличный пост!")],
        )
        .await;
        let mut pheaders = HeaderMap::new();
        pheaders.insert("x-forum-partial", HeaderValue::from_static("1"));
        let res = reply_topic(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
            pheaders,
            mp,
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let notifs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications WHERE user_id = 1 AND actor_id = 2 AND kind = 'forum_reply' AND target_url = '/forum/t/1'",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(notifs, 1);

        // Обычный пользователь не может закреплять тему, модератор — может
        let res = toggle_pin_topic(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
            HeaderMap::new(),
            Form(ForumCsrfForm {
                _csrf: bob.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = toggle_pin_topic(
            State(state.clone()),
            OptionalUser(Some(moduser.clone())),
            Path(1),
            HeaderMap::new(),
            Form(ForumCsrfForm {
                _csrf: moduser.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let pinned: bool = sqlx::query_scalar("SELECT pinned FROM forum_topics WHERE id = 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert!(pinned);

        // Закрытие форума скрывает его от гостей
        state
            .forum_enabled
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let res = forum_index(
            State(state.clone()),
            OptionalUser(None),
            Query(ForumQuery::default()),
            "/forum".parse().unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Soft-delete автором
        state
            .forum_enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let res = delete_topic(
            State(state.clone()),
            OptionalUser(Some(alice.clone())),
            Path(1),
            Form(ForumCsrfForm {
                _csrf: alice.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let deleted: bool = sqlx::query_scalar("SELECT deleted FROM forum_topics WHERE id = 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert!(deleted);

        let _ = std::fs::remove_dir_all(&state.media_dir);
    }

    #[tokio::test]
    async fn forum_views_likes_bookmarks_and_sort_work() {
        let state = test_state().await;
        let alice = test_user(&state, 1).await;
        let bob = test_user(&state, 2).await;

        let mp = make_multipart(
            &state,
            &[
                ("_csrf", &alice.csrf_token),
                ("category", "general"),
                ("title", "Тема с просмотрами"),
                ("body", "Проверяем реакции и закладки."),
            ],
        )
        .await;
        assert_eq!(
            create_topic(State(state.clone()), OptionalUser(Some(alice.clone())), mp)
                .await
                .status(),
            StatusCode::SEE_OTHER
        );

        // Открытие partial увеличивает views, а повторный лайк/закладка переключаются
        let _ = forum_topic_partial(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
        )
        .await;
        let views: i64 = sqlx::query_scalar("SELECT views FROM forum_topics WHERE id = 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(views, 1);

        let mut pheaders = HeaderMap::new();
        pheaders.insert("x-forum-partial", HeaderValue::from_static("1"));
        let res = toggle_like_topic(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
            pheaders.clone(),
            Form(ForumCsrfForm {
                _csrf: bob.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let like_json: serde_json::Value = serde_json::from_str(&body_string(res).await).unwrap();
        assert_eq!(like_json["liked"], true);
        assert_eq!(like_json["likeCount"], 1);

        let res = toggle_bookmark_topic(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
            pheaders,
            Form(ForumCsrfForm {
                _csrf: bob.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let bm_json: serde_json::Value = serde_json::from_str(&body_string(res).await).unwrap();
        assert_eq!(bm_json["bookmarked"], true);

        // Фильтр Закладки возвращает тему для Bob, но не для Alice
        let res_bob = forum_index(
            State(state.clone()),
            OptionalUser(Some(bob)),
            Query(ForumQuery {
                sort: "saved".to_string(),
                ..Default::default()
            }),
            "/forum?sort=saved".parse().unwrap(),
        )
        .await;
        assert!(body_string(res_bob).await.contains("Тема с просмотрами"));

        let res_alice = forum_index(
            State(state.clone()),
            OptionalUser(Some(alice)),
            Query(ForumQuery {
                sort: "saved".to_string(),
                ..Default::default()
            }),
            "/forum?sort=saved".parse().unwrap(),
        )
        .await;
        assert!(!body_string(res_alice).await.contains("Тема с просмотрами"));

        let _ = std::fs::remove_dir_all(&state.media_dir);
    }

    #[test]
    fn encode_forum_image_downscales_and_keeps_small_dimensions() {
        use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
        use std::io::Cursor;

        let small = DynamicImage::ImageRgb8(RgbImage::from_pixel(400, 300, Rgb([40, 120, 220])));
        let mut buf = Vec::new();
        small
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        let webp = media::encode_forum_image_to_webp(&buf).expect("encode small");
        let dec = image::load_from_memory(&webp).expect("decode small webp");
        assert_eq!((dec.width(), dec.height()), (400, 300));

        let large = DynamicImage::ImageRgb8(RgbImage::from_pixel(2400, 1200, Rgb([200, 80, 60])));
        let mut buf2 = Vec::new();
        large
            .write_to(&mut Cursor::new(&mut buf2), ImageFormat::Png)
            .unwrap();
        let webp2 = media::encode_forum_image_to_webp(&buf2).expect("encode large");
        let dec2 = image::load_from_memory(&webp2).expect("decode large webp");
        assert_eq!((dec2.width(), dec2.height()), (1600, 800));
    }

    #[tokio::test]
    async fn forum_post_like_pin_and_report_work() {
        let state = test_state().await;
        let alice = test_user(&state, 1).await;
        let bob = test_user(&state, 2).await;
        let moduser = test_user(&state, 3).await;

        let mp = make_multipart(
            &state,
            &[
                ("_csrf", &alice.csrf_token),
                ("category", "general"),
                ("title", "Тема для комментариев"),
                ("body", "Текст"),
            ],
        )
        .await;
        assert_eq!(
            create_topic(State(state.clone()), OptionalUser(Some(alice)), mp)
                .await
                .status(),
            StatusCode::SEE_OTHER
        );

        let mp2 = make_multipart(
            &state,
            &[("_csrf", &bob.csrf_token), ("body", "Шикарная глава!")],
        )
        .await;
        assert_eq!(
            reply_topic(
                State(state.clone()),
                OptionalUser(Some(bob.clone())),
                Path(1),
                HeaderMap::new(),
                mp2,
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );

        let mut ph = HeaderMap::new();
        ph.insert("x-forum-partial", HeaderValue::from_static("1"));
        let res = toggle_like_post(
            State(state.clone()),
            OptionalUser(Some(bob.clone())),
            Path(1),
            ph.clone(),
            Form(ForumCsrfForm {
                _csrf: bob.csrf_token.clone(),
            }),
        )
        .await;
        let j: serde_json::Value = serde_json::from_str(&body_string(res).await).unwrap();
        assert_eq!(j["liked"], true);
        assert_eq!(j["likeCount"], 1);

        let res = toggle_pin_post(
            State(state.clone()),
            OptionalUser(Some(moduser.clone())),
            Path(1),
            ph.clone(),
            Form(ForumCsrfForm {
                _csrf: moduser.csrf_token.clone(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let pinned: bool = sqlx::query_scalar("SELECT pinned FROM forum_posts WHERE id = 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert!(pinned);

        let res = report_post(
            State(state.clone()),
            OptionalUser(Some(moduser.clone())),
            Path(1),
            ph,
            Form(ForumCsrfForm {
                _csrf: moduser.csrf_token.clone(),
            }),
        )
        .await;
        let rj: serde_json::Value = serde_json::from_str(&body_string(res).await).unwrap();
        assert_eq!(rj["ok"], true);
        let rcnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM forum_post_reports")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(rcnt, 1);

        let _ = std::fs::remove_dir_all(&state.media_dir);
    }

    #[test]
    fn validate_body_images_enforces_limit_and_gif_policy() {
        let two_webp = "![a](/media/forum/u-1-a.webp) ![b](/media/forum/u-1-b.webp)";
        assert!(validate_body_images(two_webp, 0, 2, false).is_ok());
        assert!(validate_body_images(two_webp, 1, 2, false).is_err());

        let with_gif = "![g](/media/forum/u-1-g.gif)";
        assert!(validate_body_images(with_gif, 0, 5, false).is_err());
        assert!(validate_body_images(with_gif, 0, 5, true).is_ok());
    }

    #[tokio::test]
    async fn user_category_request_respects_approval_and_db_limits() {
        let state = test_state().await;
        let alice = test_user(&state, 1).await;

        // Disabled by default -> 403
        let r0 = request_forum_category(
            State(state.clone()),
            OptionalUser(Some(alice.clone())),
            Form(CategoryRequestForm {
                _csrf: alice.csrf_token.clone(),
                name: "Артбуки".to_string(),
                slug: String::new(),
                description: "Тест".to_string(),
            }),
        )
        .await;
        assert_eq!(r0.status(), StatusCode::FORBIDDEN);

        // Enable with pre-moderation + 1/day limit
        let _ = crate::db::set_setting(&state.pool, "allow_user_forum_categories", "1").await;
        let _ = crate::db::set_setting(&state.pool, "forum_category_require_approval", "1").await;
        let _ = crate::db::set_setting(&state.pool, "forum_category_limit_day", "1").await;

        let r1 = request_forum_category(
            State(state.clone()),
            OptionalUser(Some(alice.clone())),
            Form(CategoryRequestForm {
                _csrf: alice.csrf_token.clone(),
                name: "Артбуки".to_string(),
                slug: "artbooks".to_string(),
                description: "Обсуждение".to_string(),
            }),
        )
        .await;
        assert_eq!(r1.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            r1.headers().get("location").and_then(|v| v.to_str().ok()),
            Some("/forum?ok=cat_requested")
        );
        let status: String =
            sqlx::query_scalar("SELECT status FROM forum_categories WHERE slug = 'artbooks'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(status, "pending");

        // Second request within 24h hits daily limit
        let r2 = request_forum_category(
            State(state.clone()),
            OptionalUser(Some(alice.clone())),
            Form(CategoryRequestForm {
                _csrf: alice.csrf_token.clone(),
                name: "Вторая".to_string(),
                slug: "second".to_string(),
                description: String::new(),
            }),
        )
        .await;
        let loc2 = r2
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(loc2.contains("err="));

        // Hidden from approved categories until approved
        let cats = load_categories(&state.pool).await;
        assert!(!cats.iter().any(|c| c.slug == "artbooks"));

        let _ = std::fs::remove_dir_all(&state.media_dir);
    }
}
