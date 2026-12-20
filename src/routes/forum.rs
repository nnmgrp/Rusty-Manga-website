use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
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

fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_safe_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || (trimmed.starts_with('/') && !trimmed.starts_with("//"))
}

fn render_inline_md(escaped: &str) -> String {
    // 1. Inline code segments first so markers inside `...` stay literal.
    let mut code_parts: Vec<String> = Vec::new();
    let mut s = String::with_capacity(escaped.len());
    let mut rest = escaped;
    while let Some(start) = rest.find('`') {
        s.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('`') {
            let idx = code_parts.len();
            code_parts.push(format!("<code>{}</code>", &after[..end]));
            s.push_str(&format!("\u{0000}C{idx}\u{0000}"));
            rest = &after[end + 1..];
        } else {
            s.push('`');
            rest = after;
        }
    }
    s.push_str(rest);

    // 2. Safe Markdown links [text](url)
    let mut linked = String::with_capacity(s.len());
    let mut r = s.as_str();
    while let Some(lb) = r.find('[') {
        linked.push_str(&r[..lb]);
        let after_lb = &r[lb + 1..];
        if let Some(rb) = after_lb.find("](") {
            let label = &after_lb[..rb];
            let after_lp = &after_lb[rb + 2..];
            if let Some(rp) = after_lp.find(')') {
                let raw_url = &after_lp[..rp];
                let unescaped_check = raw_url.replace("&amp;", "&");
                if is_safe_url(&unescaped_check) && !raw_url.contains('"') {
                    linked.push_str(&format!(
                        "<a href=\"{raw_url}\" target=\"_blank\" rel=\"noopener noreferrer\" class=\"forum-md-link\">{label}</a>"
                    ));
                    r = &after_lp[rp + 1..];
                    continue;
                }
            }
        }
        linked.push('[');
        r = after_lb;
    }
    linked.push_str(r);

    // 3. Bold, strikethrough, italic (non-greedy paired markers)
    let mut formatted = replace_paired(&linked, "**", "<strong>", "</strong>");
    formatted = replace_paired(&formatted, "~~", "<del>", "</del>");
    formatted = replace_paired(&formatted, "*", "<em>", "</em>");

    // 4. Restore inline code blocks
    for (idx, code_html) in code_parts.iter().enumerate() {
        formatted = formatted.replace(&format!("\u{0000}C{idx}\u{0000}"), code_html);
    }
    formatted
}

fn replace_paired(input: &str, delim: &str, open: &str, close: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(delim) {
        out.push_str(&rest[..start]);
        let after = &rest[start + delim.len()..];
        if let Some(end) = after.find(delim) {
            if end > 0 {
                out.push_str(open);
                out.push_str(&after[..end]);
                out.push_str(close);
                rest = &after[end + delim.len()..];
                continue;
            }
        }
        out.push_str(delim);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Безопасный рендер простого Markdown в HTML: исходный текст экранируется ДО разметки.
pub fn render_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut html = String::with_capacity(normalized.len() + 32);
    let mut in_list = false;
    let mut in_para = false;

    for raw_line in normalized.split('\n') {
        let trimmed = raw_line.trim_end();
        if trimmed.trim().is_empty() {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            continue;
        }

        if let Some(h) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            html.push_str("<h4>");
            html.push_str(&render_inline_md(&html_escape(h.trim())));
            html.push_str("</h4>");
            continue;
        }

        if let Some(q) = trimmed.strip_prefix("> ") {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            html.push_str("<blockquote>");
            html.push_str(&render_inline_md(&html_escape(q)));
            html.push_str("</blockquote>");
            continue;
        }

        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            if !in_list {
                html.push_str("<ul>");
                in_list = true;
            }
            html.push_str("<li>");
            html.push_str(&render_inline_md(&html_escape(item)));
            html.push_str("</li>");
            continue;
        }

        if in_list {
            html.push_str("</ul>");
            in_list = false;
        }
        if !in_para {
            html.push_str("<p>");
            in_para = true;
        } else {
            html.push_str("<br>");
        }
        html.push_str(&render_inline_md(&html_escape(trimmed)));
    }
    if in_list {
        html.push_str("</ul>");
    }
    if in_para {
        html.push_str("</p>");
    }
    html
}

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

async fn load_categories(pool: &sqlx::SqlitePool) -> Vec<ForumCategoryItem> {
    sqlx::query_as::<_, ForumCategoryItem>(
        "SELECT c.slug, c.name, c.description, c.locked,
                (SELECT COUNT(*) FROM forum_topics t WHERE t.category_id = c.id AND t.deleted = 0) AS topic_count
         FROM forum_categories c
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

    let can_create_topic = match user.as_ref() {
        None => false,
        Some(u) => user_posting_block(&state.pool, u).await.is_none(),
    };

    let notice_ok = match q.ok.as_str() {
        "deleted" => "Тема удалена.".to_string(),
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

    HtmlTemplate(ForumNewTemplate {
        nav: NavContext::new("forum", Some(&user)).with_state(&state),
        categories,
        selected_cat,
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
    if let Some(ref bytes) = image_bytes {
        if media::allowed_image_ext(&image_name).is_none() {
            return Redirect::to(&format!(
                "/forum/new?err={}",
                url_encode("Поддерживаются только изображения jpg, png, webp, gif")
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

    let cat_row: Option<(i64, bool)> =
        sqlx::query_as("SELECT id, locked FROM forum_categories WHERE LOWER(slug) = ?")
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
    if let Some(ref bytes) = image_bytes {
        if media::allowed_image_ext(&image_name).is_none() {
            return fail(
                state,
                user,
                "Поддерживаются только изображения jpg, png, webp, gif".to_string(),
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
        if bytes.len() > media::MAX_FORUM_IMAGE_BYTES {
            return fail(
                state,
                user,
                "Изображение слишком большое (максимум 25 МБ)".to_string(),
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
        match tokio::task::spawn_blocking(move || {
            media::save_forum_image(&media_dir, "post", post_id, &bytes)
        })
        .await
        {
            Ok(Ok(rel)) => {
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
    HtmlTemplate(ForumEditTemplate {
        nav: NavContext::new("forum", Some(&user)).with_state(&state),
        topic_id,
        title,
        body,
        categories,
        selected_cat,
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
    let mut new_cat_id = current_cat_id;
    let cat_slug = form.category.trim().to_ascii_lowercase();
    if !cat_slug.is_empty() {
        let cat_row: Option<(i64, bool)> =
            sqlx::query_as("SELECT id, locked FROM forum_categories WHERE LOWER(slug) = ?")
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
    let _ = sqlx::query(
        "UPDATE forum_posts SET body = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
    )
    .bind(&body)
    .bind(post_id)
    .execute(&state.pool)
    .await;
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

    #[test]
    fn render_markdown_escapes_html_and_blocks_unsafe_links() {
        let md = "### Заголовок\n**Жирный** *курсив* ~~зачёркнутый~~ `код`\n> цитата\n- пункт\n[ok](https://example.com) [bad](javascript:alert(1))\n<script>alert(1)</script>";
        let html = render_markdown(md);
        assert!(html.contains("<h4>Заголовок</h4>"));
        assert!(html.contains("<strong>Жирный</strong>"));
        assert!(html.contains("<em>курсив</em>"));
        assert!(html.contains("<del>зачёркнутый</del>"));
        assert!(html.contains("<code>код</code>"));
        assert!(html.contains("<blockquote>цитата</blockquote>"));
        assert!(html.contains("<ul><li>пункт</li></ul>"));
        assert!(html.contains("href=\"https://example.com\""));
        assert!(!html.contains("href=\"javascript:"));
        assert!(html.contains("[bad](javascript:alert(1))"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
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
}
