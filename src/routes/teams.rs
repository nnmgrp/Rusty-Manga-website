use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{random_hex, verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::db::get_setting;
use crate::media;
use crate::routes::admin::url_encode;
use crate::routes::{AppState, HtmlTemplate};
use crate::thumbs;

const MAX_TEAM_NAME_CHARS: usize = 64;
const MAX_TEAM_DESC_CHARS: usize = 600;
const MAX_ANN_TITLE_CHARS: usize = 120;
const MAX_ANN_BODY_CHARS: usize = 2000;
const MAX_TEAM_IMAGE_BYTES: usize = 25 * 1024 * 1024;

#[derive(Deserialize, Default)]
pub struct TeamsQuery {
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Deserialize, Default)]
pub struct TeamDetailQuery {
    #[serde(default)]
    pub tab: String,
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[derive(Deserialize)]
pub struct TeamCsrfForm {
    #[serde(default)]
    pub _csrf: String,
}

#[derive(Deserialize)]
pub struct CreateTeamForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Deserialize)]
pub struct TeamSettingsForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website_url: String,
    #[serde(default)]
    pub telegram_url: String,
    #[serde(default)]
    pub banner_opacity: String,
}

#[derive(Deserialize)]
pub struct TeamAnnouncementForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub pinned: Option<String>,
}

#[derive(Deserialize)]
pub struct TeamSeriesForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub series_id: i64,
}

#[derive(Deserialize)]
pub struct TeamMemberForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Deserialize)]
pub struct TeamMemberRoleForm {
    #[serde(default)]
    pub _csrf: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, FromRow)]
struct TeamRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    avatar_url: String,
    banner_url: String,
    banner_opacity: i64,
    website_url: String,
    telegram_url: String,
    banned_at: Option<String>,
}

#[derive(Debug, FromRow)]
struct TeamCardDbRow {
    slug: String,
    name: String,
    description: String,
    avatar_url: String,
    banned_at: Option<String>,
    member_count: i64,
    series_count: i64,
}

pub struct TeamCardView {
    pub slug: String,
    pub name: String,
    pub initial: String,
    pub description: String,
    pub avatar_url: String,
    pub is_banned: bool,
    pub member_count: i64,
    pub series_count: i64,
}

#[derive(Debug, FromRow)]
struct TeamSeriesDbRow {
    id: i64,
    slug: String,
    title: String,
    cover_path: String,
    chapter_count: i64,
}

pub struct TeamSeriesView {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub cover_url: String,
    pub chapter_count: i64,
}

#[derive(Debug, FromRow)]
struct AvailableSeriesOption {
    id: i64,
    title: String,
    slug: String,
}

#[derive(Debug, FromRow)]
struct TeamAnnouncementDbRow {
    id: i64,
    title: String,
    body: String,
    pinned: bool,
    created_at: String,
    author_name: Option<String>,
}

pub struct TeamAnnouncementView {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub body_html: String,
    pub pinned: bool,
    pub created_short: String,
    pub author_name: String,
}

#[derive(Debug, FromRow)]
struct TeamUpdateRow {
    chapter_id: i64,
    series_title: String,
    label: String,
    number: f64,
    created_at: String,
}

pub struct TeamUpdateView {
    pub chapter_id: i64,
    pub series_title: String,
    pub label: String,
    pub created_short: String,
}

#[derive(Debug, FromRow)]
struct TeamMemberDbRow {
    user_id: i64,
    username: String,
    display_name: String,
    avatar_url: String,
    role: String,
    joined_at: String,
}

pub struct TeamMemberView {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub initial: String,
    pub avatar_url: String,
    pub role_label: &'static str,
    pub joined_short: String,
    pub is_owner: bool,
    pub is_editor: bool,
}

#[derive(Template)]
#[template(path = "teams.html")]
struct TeamsTemplate {
    nav: NavContext,
    teams_disabled_banner: bool,
    teams: Vec<TeamCardView>,
    can_create_team: bool,
    notice_ok: String,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "team_new.html")]
struct TeamNewTemplate {
    nav: NavContext,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "team_detail.html")]
struct TeamDetailTemplate {
    nav: NavContext,
    teams_disabled_banner: bool,
    team_slug: String,
    team_name: String,
    team_initial: String,
    team_description: String,
    team_avatar_url: String,
    team_banner_url: String,
    banner_opacity_css: String,
    website_url: String,
    telegram_url: String,
    is_banned: bool,
    active_tab: &'static str,
    member_count: usize,
    series_count: usize,
    can_manage: bool,
    can_edit_content: bool,
    can_create_series: bool,
    series_list: Vec<TeamSeriesView>,
    available_series: Vec<AvailableSeriesOption>,
    announcements: Vec<TeamAnnouncementView>,
    updates: Vec<TeamUpdateView>,
    members: Vec<TeamMemberView>,
    notice_ok: String,
    notice_err: String,
}

#[derive(Template)]
#[template(path = "team_settings.html")]
struct TeamSettingsTemplate {
    nav: NavContext,
    team_slug: String,
    team_name: String,
    team_initial: String,
    team_description: String,
    team_avatar_url: String,
    team_banner_url: String,
    banner_opacity: i64,
    banner_opacity_css: String,
    website_url: String,
    telegram_url: String,
    is_banned: bool,
    is_site_admin: bool,
    notice_ok: String,
    notice_err: String,
}

fn is_teams_accessible(state: &AppState, user: Option<&AuthUser>) -> bool {
    state.is_teams_enabled() || user.is_some_and(AuthUser::is_admin)
}

async fn can_user_create_team(state: &AppState, user: Option<&AuthUser>) -> bool {
    let Some(u) = user else {
        return false;
    };
    if u.is_admin() {
        return true;
    }
    if u.banned_at.is_some() || (u.approved_at.is_none() && !u.can_moderate()) {
        return false;
    }
    get_setting(&state.pool, "allow_user_team_creation", "0").await == "1"
}

fn initial_char(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn short_date(ts: &str) -> String {
    ts.get(0..10).unwrap_or(ts).to_string()
}

fn team_role_label(role: &str) -> &'static str {
    match role {
        "owner" => "Владелец",
        "editor" => "Редактор",
        _ => "Участник",
    }
}

fn opacity_css(val: i64) -> String {
    let clamped = val.clamp(0, 100);
    format!("{:.2}", clamped as f32 / 100.0)
}

fn normalize_website_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Ссылка на сайт должна начинаться с https:// или http://");
    }
    if trimmed.chars().count() > 240 || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("Некорректный адрес сайта");
    }
    Ok(trimmed.to_string())
}

fn normalize_telegram_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Некорректная ссылка на Telegram");
    }
    let url = if let Some(handle) = trimmed.strip_prefix('@') {
        if handle.is_empty()
            || !handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("Некорректный @handle Telegram");
        }
        format!("https://t.me/{handle}")
    } else if trimmed.starts_with("t.me/") {
        format!("https://{trimmed}")
    } else if trimmed.starts_with("https://t.me/") || trimmed.starts_with("http://t.me/") {
        trimmed.replace("http://t.me/", "https://t.me/")
    } else {
        return Err("Telegram: укажите @channel или ссылку https://t.me/channel");
    };
    if url.chars().count() > 160 {
        return Err("Слишком длинная ссылка на Telegram");
    }
    Ok(url)
}

async fn member_role(pool: &sqlx::SqlitePool, team_id: i64, user_id: i64) -> Option<String> {
    sqlx::query_scalar("SELECT role FROM team_members WHERE team_id = ? AND user_id = ?")
        .bind(team_id)
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

async fn load_team_by_slug(pool: &sqlx::SqlitePool, slug: &str) -> Option<TeamRow> {
    sqlx::query_as::<_, TeamRow>(
        "SELECT id, slug, name, description, avatar_url, banner_url, banner_opacity,
                website_url, telegram_url, banned_at
         FROM teams
         WHERE LOWER(slug) = LOWER(?)",
    )
    .bind(slug.trim())
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

fn format_ch_label(label: &str, number: f64) -> String {
    let trimmed = label.trim();
    if !trimmed.is_empty() {
        trimmed.to_string()
    } else if (number.fract()).abs() < 1e-6 {
        format!("Глава {}", number as i64)
    } else {
        format!("Глава {number}")
    }
}

async fn read_single_image_upload(
    mut multipart: Multipart,
) -> Result<(String, Option<Vec<u8>>), &'static str> {
    let mut csrf = String::new();
    let mut bytes_out: Option<Vec<u8>> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let fname = field.file_name().unwrap_or("").to_string();
            if fname.is_empty() {
                continue;
            }
            if media::allowed_image_ext(&fname).is_none() {
                return Err("Поддерживаются только изображения jpg, png, webp, gif");
            }
            let bytes = field
                .bytes()
                .await
                .map_err(|_| "Не удалось прочитать файл изображения")?;
            if bytes.is_empty() {
                return Err("Файл изображения пуст");
            }
            if bytes.len() > MAX_TEAM_IMAGE_BYTES {
                return Err("Изображение слишком большое (максимум 25 МБ)");
            }
            bytes_out = Some(bytes.to_vec());
        } else if name == "_csrf" {
            csrf = field.text().await.unwrap_or_default().trim().to_string();
        }
    }
    Ok((csrf, bytes_out))
}

/// GET /teams
pub async fn teams_index(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<TeamsQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_teams_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }

    let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let rows = sqlx::query_as::<_, TeamCardDbRow>(
        "SELECT t.slug, t.name, t.description, t.avatar_url, t.banned_at,
                (SELECT COUNT(*) FROM team_members tm WHERE tm.team_id = t.id) AS member_count,
                (SELECT COUNT(*) FROM team_series ts WHERE ts.team_id = t.id) AS series_count
         FROM teams t
         WHERE (? = 1 OR t.banned_at IS NULL)
         ORDER BY t.created_at DESC, t.id DESC",
    )
    .bind(is_admin as i64)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let teams = rows
        .into_iter()
        .map(|r| TeamCardView {
            initial: initial_char(&r.name),
            slug: r.slug,
            name: r.name,
            description: r.description,
            avatar_url: r.avatar_url,
            is_banned: r.banned_at.is_some(),
            member_count: r.member_count,
            series_count: r.series_count,
        })
        .collect();

    let can_create_team = can_user_create_team(&state, user.as_ref()).await;
    let notice_ok = match q.ok.as_str() {
        "created" => "Команда создана.".to_string(),
        "deleted" => "Команда удалена.".to_string(),
        _ => String::new(),
    };

    HtmlTemplate(TeamsTemplate {
        nav: NavContext::new("teams", user.as_ref()).with_state(&state),
        teams_disabled_banner: !state.is_teams_enabled(),
        teams,
        can_create_team,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

/// GET /teams/new
pub async fn team_new_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<TeamsQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_teams_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let Some(user) = user else {
        return Redirect::to("/login?next=/teams/new").into_response();
    };
    if !can_user_create_team(&state, Some(&user)).await {
        return (
            StatusCode::FORBIDDEN,
            "Создание команд сейчас доступно только администраторам",
        )
            .into_response();
    }
    HtmlTemplate(TeamNewTemplate {
        nav: NavContext::new("teams", Some(&user)).with_state(&state),
        notice_err: q.err,
    })
    .into_response()
}

/// POST /teams
pub async fn create_team(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Form(form): Form<CreateTeamForm>,
) -> Response {
    if !is_teams_accessible(&state, user.as_ref()) {
        return (StatusCode::NOT_FOUND, "Раздел команд отключён").into_response();
    }
    let Some(user) = user else {
        return Redirect::to("/login?next=/teams/new").into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    if !can_user_create_team(&state, Some(&user)).await {
        return (
            StatusCode::FORBIDDEN,
            "Создание команд сейчас доступно только администраторам",
        )
            .into_response();
    }

    let name = form.name.trim();
    if name.chars().count() < 2 || name.chars().count() > MAX_TEAM_NAME_CHARS {
        return Redirect::to(&format!(
            "/teams/new?err={}",
            url_encode("Название команды: от 2 до 64 символов")
        ))
        .into_response();
    }
    let raw_slug = if form.slug.trim().is_empty() {
        media::slugify(name)
    } else {
        media::slugify(&form.slug)
    };
    let slug = if raw_slug.is_empty() {
        format!("team-{}", random_hex(3))
    } else {
        raw_slug
    };
    let description: String = form
        .description
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .chars()
        .take(MAX_TEAM_DESC_CHARS)
        .collect();

    let insert = sqlx::query(
        "INSERT INTO teams (slug, name, description, owner_id)
         VALUES (?, ?, ?, ?)",
    )
    .bind(&slug)
    .bind(name)
    .bind(&description)
    .bind(user.id)
    .execute(&state.pool)
    .await;
    let team_id = match insert {
        Ok(res) => res.last_insert_rowid(),
        Err(err) => {
            return Redirect::to(&format!(
                "/teams/new?err={}",
                url_encode(&format!("Не удалось создать команду: {err}"))
            ))
            .into_response();
        }
    };
    let _ = sqlx::query(
        "INSERT OR IGNORE INTO team_members (team_id, user_id, role) VALUES (?, ?, 'owner')",
    )
    .bind(team_id)
    .bind(user.id)
    .execute(&state.pool)
    .await;

    Redirect::to(&format!("/team/{slug}?ok=created")).into_response()
}

/// GET /team/{slug}
pub async fn team_detail_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Query(q): Query<TeamDetailQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_teams_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    };

    let active_tab = match q.tab.trim().to_ascii_lowercase().as_str() {
        "announcements" => "announcements",
        "members" => "members",
        _ => "library",
    };

    let my_role = match user.as_ref() {
        Some(u) => member_role(&state.pool, team.id, u.id).await,
        None => None,
    };
    let is_site_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let is_banned = team.banned_at.is_some();
    let can_manage = is_site_admin || (!is_banned && my_role.as_deref() == Some("owner"));
    let can_edit_content = is_site_admin
        || (!is_banned && matches!(my_role.as_deref(), Some("owner") | Some("editor")));
    let teams_can_create_series =
        crate::db::get_setting(&state.pool, "teams_can_create_series", "0").await == "1";
    let can_create_series =
        is_site_admin || (can_edit_content && state.is_teams_enabled() && teams_can_create_series);

    let series_rows = sqlx::query_as::<_, TeamSeriesDbRow>(
        "SELECT s.id, s.slug, s.title, s.cover_path,
                (SELECT COUNT(*) FROM chapters c WHERE c.series_id = s.id AND c.status = 'published') AS chapter_count
         FROM team_series ts
         JOIN series s ON s.id = ts.series_id
         WHERE ts.team_id = ?
         ORDER BY ts.added_at DESC, s.id DESC",
    )
    .bind(team.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let series_list: Vec<TeamSeriesView> = series_rows
        .into_iter()
        .map(|s| TeamSeriesView {
            id: s.id,
            slug: s.slug,
            title: s.title,
            cover_url: thumbs::cover_display_url(&state.media_dir, &s.cover_path),
            chapter_count: s.chapter_count,
        })
        .collect();

    let available_series = if can_edit_content {
        sqlx::query_as::<_, AvailableSeriesOption>(
            "SELECT s.id, s.title, s.slug
             FROM series s
             WHERE NOT EXISTS(SELECT 1 FROM team_series ts WHERE ts.team_id = ? AND ts.series_id = s.id)
             ORDER BY s.title ASC
             LIMIT 100",
        )
        .bind(team.id)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
    } else {
        Vec::new()
    };

    let ann_rows = sqlx::query_as::<_, TeamAnnouncementDbRow>(
        "SELECT a.id, a.title, a.body, a.pinned, a.created_at,
                u.username AS author_name
         FROM team_announcements a
         LEFT JOIN users u ON u.id = a.author_id
         WHERE a.team_id = ?
         ORDER BY a.pinned DESC, a.created_at DESC, a.id DESC
         LIMIT 50",
    )
    .bind(team.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let announcements: Vec<TeamAnnouncementView> = ann_rows
        .into_iter()
        .map(|a| {
            let body_html = crate::markdown::render_markdown(&a.body);
            TeamAnnouncementView {
                id: a.id,
                title: a.title,
                body: a.body,
                body_html,
                pinned: a.pinned,
                created_short: short_date(&a.created_at),
                author_name: a.author_name.unwrap_or_else(|| "Команда".to_string()),
            }
        })
        .collect();

    let update_rows = sqlx::query_as::<_, TeamUpdateRow>(
        "SELECT c.id AS chapter_id, s.title AS series_title, c.label, c.number, c.created_at
         FROM team_series ts
         JOIN series s ON s.id = ts.series_id
         JOIN chapters c ON c.series_id = s.id
         WHERE ts.team_id = ? AND c.status = 'published'
         ORDER BY c.created_at DESC, c.id DESC
         LIMIT 20",
    )
    .bind(team.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let updates: Vec<TeamUpdateView> = update_rows
        .into_iter()
        .map(|u| TeamUpdateView {
            chapter_id: u.chapter_id,
            series_title: u.series_title,
            label: format_ch_label(&u.label, u.number),
            created_short: short_date(&u.created_at),
        })
        .collect();

    let member_rows = sqlx::query_as::<_, TeamMemberDbRow>(
        "SELECT tm.user_id, u.username, u.display_name, u.avatar_url, tm.role, tm.joined_at
         FROM team_members tm
         JOIN users u ON u.id = tm.user_id
         WHERE tm.team_id = ?
         ORDER BY CASE tm.role WHEN 'owner' THEN 0 WHEN 'editor' THEN 1 ELSE 2 END, tm.joined_at ASC",
    )
    .bind(team.id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let members: Vec<TeamMemberView> = member_rows
        .into_iter()
        .map(|m| {
            let display_name = if m.display_name.trim().is_empty() {
                m.username.clone()
            } else {
                m.display_name
            };
            TeamMemberView {
                user_id: m.user_id,
                username: m.username,
                initial: initial_char(&display_name),
                display_name,
                avatar_url: m.avatar_url,
                role_label: team_role_label(&m.role),
                is_owner: m.role == "owner",
                is_editor: m.role == "editor",
                joined_short: short_date(&m.joined_at),
            }
        })
        .collect();

    let notice_ok = match q.ok.as_str() {
        "created" => "Команда создана.".to_string(),
        "saved" => "Настройки команды сохранены.".to_string(),
        "series_added" => "Тайтл добавлен в библиотеку команды.".to_string(),
        "series_created" => "Тайтл создан и добавлен в библиотеку команды.".to_string(),
        "series_removed" => "Тайтл убран из библиотеки команды.".to_string(),
        "ann_added" => "Анонс опубликован.".to_string(),
        "ann_deleted" => "Анонс удалён.".to_string(),
        "member_added" => "Участник добавлен.".to_string(),
        "member_role" => "Роль участника обновлена.".to_string(),
        "member_removed" => "Участник удалён.".to_string(),
        _ => String::new(),
    };

    HtmlTemplate(TeamDetailTemplate {
        nav: NavContext::new("teams", user.as_ref()).with_state(&state),
        teams_disabled_banner: !state.is_teams_enabled(),
        team_slug: team.slug,
        team_initial: initial_char(&team.name),
        team_name: team.name,
        team_description: team.description,
        team_avatar_url: team.avatar_url,
        team_banner_url: team.banner_url,
        banner_opacity_css: opacity_css(team.banner_opacity),
        website_url: team.website_url,
        telegram_url: team.telegram_url,
        is_banned,
        active_tab,
        member_count: members.len(),
        series_count: series_list.len(),
        can_manage,
        can_edit_content,
        can_create_series,
        series_list,
        available_series,
        announcements,
        updates,
        members,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

/// GET /team/{slug}/settings
pub async fn team_settings_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Query(q): Query<TeamsQuery>,
    uri: axum::http::Uri,
) -> Response {
    if !is_teams_accessible(&state, user.as_ref()) {
        return crate::routes::pages::not_found_fallback(OptionalUser(user), uri).await;
    }
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return crate::routes::pages::not_found_fallback(OptionalUser(Some(user)), uri).await;
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    let is_site_admin = user.is_admin();
    let is_banned = team.banned_at.is_some();
    if !is_site_admin && (is_banned || my_role.as_deref() != Some("owner")) {
        return (
            StatusCode::FORBIDDEN,
            "Настройки доступны только лидеру команды или администратору",
        )
            .into_response();
    }

    let notice_ok = match q.ok.as_str() {
        "saved" => "Настройки команды сохранены.".to_string(),
        "avatar" => "Иконка команды обновлена.".to_string(),
        "avatar_deleted" => "Иконка команды удалена.".to_string(),
        "banner" => "Обои шапки обновлены.".to_string(),
        "banner_deleted" => "Обои шапки удалены.".to_string(),
        "banned" => "Команда заблокирована.".to_string(),
        "unbanned" => "Блокировка команды снята.".to_string(),
        _ => String::new(),
    };

    HtmlTemplate(TeamSettingsTemplate {
        nav: NavContext::new("teams", Some(&user)).with_state(&state),
        team_slug: team.slug,
        team_initial: initial_char(&team.name),
        team_name: team.name,
        team_description: team.description,
        team_avatar_url: team.avatar_url,
        team_banner_url: team.banner_url,
        banner_opacity: team.banner_opacity.clamp(0, 100),
        banner_opacity_css: opacity_css(team.banner_opacity),
        website_url: team.website_url,
        telegram_url: team.telegram_url,
        is_banned,
        is_site_admin,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

/// POST /team/{slug}/settings
pub async fn update_team_settings(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamSettingsForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let name = form.name.trim();
    if name.chars().count() < 2 || name.chars().count() > MAX_TEAM_NAME_CHARS {
        return Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode("Название: 2–64 символа")
        ))
        .into_response();
    }
    let website_url = match normalize_website_url(&form.website_url) {
        Ok(u) => u,
        Err(msg) => {
            return Redirect::to(&format!(
                "/team/{}/settings?err={}",
                team.slug,
                url_encode(msg)
            ))
            .into_response();
        }
    };
    let telegram_url = match normalize_telegram_url(&form.telegram_url) {
        Ok(u) => u,
        Err(msg) => {
            return Redirect::to(&format!(
                "/team/{}/settings?err={}",
                team.slug,
                url_encode(msg)
            ))
            .into_response();
        }
    };
    let banner_opacity = form
        .banner_opacity
        .trim()
        .parse::<i64>()
        .unwrap_or(team.banner_opacity)
        .clamp(0, 100);
    let description: String = form
        .description
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .chars()
        .take(MAX_TEAM_DESC_CHARS)
        .collect();
    let _ = sqlx::query(
        "UPDATE teams
         SET name = ?, description = ?, website_url = ?, telegram_url = ?, banner_opacity = ?
         WHERE id = ?",
    )
    .bind(name)
    .bind(&description)
    .bind(&website_url)
    .bind(&telegram_url)
    .bind(banner_opacity)
    .bind(team.id)
    .execute(&state.pool)
    .await;
    Redirect::to(&format!("/team/{}/settings?ok=saved", team.slug)).into_response()
}

/// POST /team/{slug}/avatar
pub async fn upload_team_avatar(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    multipart: Multipart,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let (csrf, bytes_opt) = match read_single_image_upload(multipart).await {
        Ok(v) => v,
        Err(msg) => {
            return Redirect::to(&format!(
                "/team/{}/settings?err={}",
                team.slug,
                url_encode(msg)
            ))
            .into_response();
        }
    };
    if !verify_csrf_token(&user, &csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(bytes) = bytes_opt else {
        return Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode("Выберите файл изображения")
        ))
        .into_response();
    };
    let media_dir = state.media_dir.clone();
    let tid = team.id;
    match tokio::task::spawn_blocking(move || media::save_team_avatar(&media_dir, tid, &bytes))
        .await
    {
        Ok(Ok(url)) => {
            let _ = sqlx::query("UPDATE teams SET avatar_url = ? WHERE id = ?")
                .bind(&url)
                .bind(team.id)
                .execute(&state.pool)
                .await;
            Redirect::to(&format!("/team/{}/settings?ok=avatar", team.slug)).into_response()
        }
        Ok(Err(err)) => Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode(&err)
        ))
        .into_response(),
        Err(_) => Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode("Ошибка обработки изображения")
        ))
        .into_response(),
    }
}

/// POST /team/{slug}/avatar/delete
pub async fn delete_team_avatar(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    media::delete_team_media_file(&state.media_dir, &team.avatar_url);
    let _ = sqlx::query("UPDATE teams SET avatar_url = '' WHERE id = ?")
        .bind(team.id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!("/team/{}/settings?ok=avatar_deleted", team.slug)).into_response()
}

/// POST /team/{slug}/banner
pub async fn upload_team_banner(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    multipart: Multipart,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let (csrf, bytes_opt) = match read_single_image_upload(multipart).await {
        Ok(v) => v,
        Err(msg) => {
            return Redirect::to(&format!(
                "/team/{}/settings?err={}",
                team.slug,
                url_encode(msg)
            ))
            .into_response();
        }
    };
    if !verify_csrf_token(&user, &csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(bytes) = bytes_opt else {
        return Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode("Выберите файл изображения")
        ))
        .into_response();
    };
    let media_dir = state.media_dir.clone();
    let tid = team.id;
    match tokio::task::spawn_blocking(move || media::save_team_banner(&media_dir, tid, &bytes))
        .await
    {
        Ok(Ok(url)) => {
            let _ = sqlx::query("UPDATE teams SET banner_url = ? WHERE id = ?")
                .bind(&url)
                .bind(team.id)
                .execute(&state.pool)
                .await;
            Redirect::to(&format!("/team/{}/settings?ok=banner", team.slug)).into_response()
        }
        Ok(Err(err)) => Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode(&err)
        ))
        .into_response(),
        Err(_) => Redirect::to(&format!(
            "/team/{}/settings?err={}",
            team.slug,
            url_encode("Ошибка обработки изображения")
        ))
        .into_response(),
    }
}

/// POST /team/{slug}/banner/delete
pub async fn delete_team_banner(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    media::delete_team_media_file(&state.media_dir, &team.banner_url);
    let _ = sqlx::query("UPDATE teams SET banner_url = '' WHERE id = ?")
        .bind(team.id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!("/team/{}/settings?ok=banner_deleted", team.slug)).into_response()
}

/// POST /team/{slug}/ban (admin only)
pub async fn toggle_ban_team(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    if !user.is_admin() {
        return (StatusCode::FORBIDDEN, "Только для администратора").into_response();
    }
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let ok = if team.banned_at.is_some() {
        let _ = sqlx::query("UPDATE teams SET banned_at = NULL WHERE id = ?")
            .bind(team.id)
            .execute(&state.pool)
            .await;
        "unbanned"
    } else {
        let _ = sqlx::query(
            "UPDATE teams SET banned_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
        )
        .bind(team.id)
        .execute(&state.pool)
        .await;
        "banned"
    };
    Redirect::to(&format!("/team/{}/settings?ok={ok}", team.slug)).into_response()
}

/// POST /team/{slug}/delete (admin only)
pub async fn delete_team(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}/settings")).into_response();
    };
    if !user.is_admin() {
        return (StatusCode::FORBIDDEN, "Только для администратора").into_response();
    }
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    media::delete_team_media_file(&state.media_dir, &team.avatar_url);
    media::delete_team_media_file(&state.media_dir, &team.banner_url);
    let _ = sqlx::query("DELETE FROM teams WHERE id = ?")
        .bind(team.id)
        .execute(&state.pool)
        .await;
    Redirect::to("/teams?ok=deleted").into_response()
}

/// POST /team/{slug}/series/add
pub async fn add_team_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamSeriesForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin()
        && (team.banned_at.is_some()
            || !matches!(my_role.as_deref(), Some("owner") | Some("editor")))
    {
        return (StatusCode::FORBIDDEN, "Нет прав на управление библиотекой").into_response();
    }
    if form.series_id > 0 {
        if !user.is_admin() {
            let branches_on =
                crate::db::get_setting(&state.pool, "translation_branches_enabled", "0").await
                    == "1";
            if !branches_on {
                let claimed_by_other: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM team_series WHERE series_id = ? AND team_id != ?)",
                )
                .bind(form.series_id)
                .bind(team.id)
                .fetch_one(&state.pool)
                .await
                .unwrap_or(false);
                if claimed_by_other {
                    let msg =
                        url_encode("Ветки переводов выключены — нельзя добавлять чужой тайтл.");
                    return Redirect::to(&format!("/team/{}?tab=library&err={msg}", team.slug))
                        .into_response();
                }
            }
        }
        let _ = sqlx::query("INSERT OR IGNORE INTO team_series (team_id, series_id) VALUES (?, ?)")
            .bind(team.id)
            .bind(form.series_id)
            .execute(&state.pool)
            .await;
    }
    Redirect::to(&format!("/team/{}?tab=library&ok=series_added", team.slug)).into_response()
}

/// POST /team/{slug}/series/create — создание нового тайтла от имени команды (при включённом `teams_can_create_series`).
pub async fn create_team_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    multipart: axum::extract::Multipart,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}")).into_response();
    };
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    let is_team_editor =
        team.banned_at.is_none() && matches!(my_role.as_deref(), Some("owner") | Some("editor"));
    if !user.is_admin() {
        let can_create = state.is_teams_enabled()
            && crate::db::get_setting(&state.pool, "teams_can_create_series", "0").await == "1";
        if !can_create || !is_team_editor {
            return (
                StatusCode::FORBIDDEN,
                "Создание тайтлов от имени команды сейчас запрещено или недостаточно прав",
            )
                .into_response();
        }
        let limit_day = crate::db::get_setting(&state.pool, "team_series_limit_day", "2")
            .await
            .trim()
            .parse::<i64>()
            .unwrap_or(2)
            .clamp(0, 100);
        if limit_day > 0 {
            let today_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)
                 FROM team_series ts
                 JOIN series s ON s.id = ts.series_id
                 WHERE ts.team_id = ?
                   AND s.created_at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 day')",
            )
            .bind(team.id)
            .fetch_one(&state.pool)
            .await
            .unwrap_or(0);
            if today_count >= limit_day {
                let msg = url_encode(&format!(
                    "Достигнут суточный лимит создания тайтлов для команды ({limit_day}/сутки)"
                ));
                return Redirect::to(&format!("/team/{}?tab=library&err={msg}", team.slug))
                    .into_response();
            }
        }
    }

    match crate::routes::admin::insert_series_from_multipart(&state, &user, multipart).await {
        Ok((series_id, _)) => {
            let _ =
                sqlx::query("INSERT OR IGNORE INTO team_series (team_id, series_id) VALUES (?, ?)")
                    .bind(team.id)
                    .bind(series_id)
                    .execute(&state.pool)
                    .await;
            Redirect::to(&format!(
                "/team/{}?tab=library&ok=series_created",
                team.slug
            ))
            .into_response()
        }
        Err((StatusCode::FORBIDDEN, msg)) => (StatusCode::FORBIDDEN, msg).into_response(),
        Err((_, msg)) => Redirect::to(&format!(
            "/team/{}?tab=library&err={}",
            team.slug,
            url_encode(&msg)
        ))
        .into_response(),
    }
}

/// POST /team/{slug}/series/{series_id}/remove
pub async fn remove_team_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path((slug, series_id)): Path<(String, i64)>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin()
        && (team.banned_at.is_some()
            || !matches!(my_role.as_deref(), Some("owner") | Some("editor")))
    {
        return (StatusCode::FORBIDDEN, "Нет прав").into_response();
    }
    let _ = sqlx::query("DELETE FROM team_series WHERE team_id = ? AND series_id = ?")
        .bind(team.id)
        .bind(series_id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!(
        "/team/{}?tab=library&ok=series_removed",
        team.slug
    ))
    .into_response()
}

/// POST /team/{slug}/announcements
pub async fn create_team_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamAnnouncementForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}?tab=announcements"))
            .into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin()
        && (team.banned_at.is_some()
            || !matches!(my_role.as_deref(), Some("owner") | Some("editor")))
    {
        return (StatusCode::FORBIDDEN, "Нет прав").into_response();
    }
    let title = form.title.trim();
    if title.is_empty() || title.chars().count() > MAX_ANN_TITLE_CHARS {
        return Redirect::to(&format!(
            "/team/{}?tab=announcements&err={}",
            team.slug,
            url_encode("Заголовок: 1–120 символов")
        ))
        .into_response();
    }
    let body: String = form
        .body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .chars()
        .take(MAX_ANN_BODY_CHARS)
        .collect();
    let pinned = if form.pinned.is_some() { 1i64 } else { 0i64 };
    let _ = sqlx::query(
        "INSERT INTO team_announcements (team_id, author_id, title, body, pinned)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(team.id)
    .bind(user.id)
    .bind(title)
    .bind(&body)
    .bind(pinned)
    .execute(&state.pool)
    .await;
    Redirect::to(&format!(
        "/team/{}?tab=announcements&ok=ann_added",
        team.slug
    ))
    .into_response()
}

/// POST /team/{slug}/announcements/{id}/delete
pub async fn delete_team_announcement(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path((slug, ann_id)): Path<(String, i64)>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}?tab=announcements"))
            .into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin()
        && (team.banned_at.is_some()
            || !matches!(my_role.as_deref(), Some("owner") | Some("editor")))
    {
        return (StatusCode::FORBIDDEN, "Нет прав").into_response();
    }
    let _ = sqlx::query("DELETE FROM team_announcements WHERE id = ? AND team_id = ?")
        .bind(ann_id)
        .bind(team.id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!(
        "/team/{}?tab=announcements&ok=ann_deleted",
        team.slug
    ))
    .into_response()
}

/// POST /team/{slug}/members/add
pub async fn add_team_member(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamMemberForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}?tab=members")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let target_id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM users WHERE LOWER(username) = LOWER(?)")
            .bind(form.username.trim())
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(target_id) = target_id else {
        return Redirect::to(&format!(
            "/team/{}?tab=members&err={}",
            team.slug,
            url_encode("Пользователь не найден")
        ))
        .into_response();
    };
    let role = match form.role.as_str() {
        "editor" => "editor",
        _ => "member",
    };
    let _ = sqlx::query(
        "INSERT INTO team_members (team_id, user_id, role)
         VALUES (?, ?, ?)
         ON CONFLICT(team_id, user_id) DO UPDATE SET role = excluded.role
         WHERE team_members.role <> 'owner'",
    )
    .bind(team.id)
    .bind(target_id)
    .bind(role)
    .execute(&state.pool)
    .await;
    Redirect::to(&format!("/team/{}?tab=members&ok=member_added", team.slug)).into_response()
}

/// POST /team/{slug}/members/{user_id}/role
pub async fn update_team_member_role(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path((slug, target_id)): Path<(String, i64)>,
    Form(form): Form<TeamMemberRoleForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}?tab=members")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let Some(target_role) = member_role(&state.pool, team.id, target_id).await else {
        return (StatusCode::NOT_FOUND, "Участник не найден").into_response();
    };
    let new_role = match form.role.as_str() {
        "owner" => "owner",
        "editor" => "editor",
        _ => "member",
    };
    if target_role == "owner" && new_role != "owner" {
        return Redirect::to(&format!(
            "/team/{}?tab=members&err={}",
            team.slug,
            url_encode("Сначала передайте лидерство другому участнику")
        ))
        .into_response();
    }
    if new_role == "owner" {
        let mut tx = match state.pool.begin().await {
            Ok(tx) => tx,
            Err(_) => {
                return Redirect::to(&format!(
                    "/team/{}?tab=members&err={}",
                    team.slug,
                    url_encode("Ошибка обновления роли")
                ))
                .into_response();
            }
        };
        let _ = sqlx::query(
            "UPDATE team_members SET role = 'editor' WHERE team_id = ? AND role = 'owner'",
        )
        .bind(team.id)
        .execute(&mut *tx)
        .await;
        let _ =
            sqlx::query("UPDATE team_members SET role = 'owner' WHERE team_id = ? AND user_id = ?")
                .bind(team.id)
                .bind(target_id)
                .execute(&mut *tx)
                .await;
        let _ = sqlx::query("UPDATE teams SET owner_id = ? WHERE id = ?")
            .bind(target_id)
            .bind(team.id)
            .execute(&mut *tx)
            .await;
        let _ = tx.commit().await;
    } else {
        let _ = sqlx::query("UPDATE team_members SET role = ? WHERE team_id = ? AND user_id = ?")
            .bind(new_role)
            .bind(team.id)
            .bind(target_id)
            .execute(&state.pool)
            .await;
    }
    Redirect::to(&format!("/team/{}?tab=members&ok=member_role", team.slug)).into_response()
}

/// POST /team/{slug}/members/{user_id}/remove
pub async fn remove_team_member(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path((slug, target_id)): Path<(String, i64)>,
    Form(form): Form<TeamCsrfForm>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to(&format!("/login?next=/team/{slug}?tab=members")).into_response();
    };
    if !verify_csrf_token(&user, &form._csrf) {
        return (StatusCode::FORBIDDEN, "Неверный CSRF-токен").into_response();
    }
    let Some(team) = load_team_by_slug(&state.pool, &slug).await else {
        return (StatusCode::NOT_FOUND, "Команда не найдена").into_response();
    };
    let my_role = member_role(&state.pool, team.id, user.id).await;
    if !user.is_admin() && (team.banned_at.is_some() || my_role.as_deref() != Some("owner")) {
        return (StatusCode::FORBIDDEN, "Только лидер или администратор").into_response();
    }
    let target_role = member_role(&state.pool, team.id, target_id).await;
    if target_role.as_deref() == Some("owner") {
        return Redirect::to(&format!(
            "/team/{}?tab=members&err={}",
            team.slug,
            url_encode("Нельзя удалить владельца команды")
        ))
        .into_response();
    }
    let _ = sqlx::query("DELETE FROM team_members WHERE team_id = ? AND user_id = ?")
        .bind(team.id)
        .bind(target_id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!(
        "/team/{}?tab=members&ok=member_removed",
        team.slug
    ))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_state(teams_enabled: bool) -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role, approved_at)
             VALUES
               (1, 'admin', 'h', 'admin', strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
               (2, 'reader', 'h', 'user', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'));
             INSERT INTO series (id, slug, title) VALUES (10, 'demo', 'Демо тайтл');",
        )
        .execute(&pool)
        .await
        .unwrap();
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
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(teams_enabled)),
        }
    }

    fn mk_user(id: i64, username: &str, role: &str) -> AuthUser {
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
            csrf_token: "csrf".to_string(),
            unread_notifications: 0,
        }
    }

    #[tokio::test]
    async fn teams_flag_creation_library_and_rbac_work() {
        let state = test_state(false).await;
        let reader = mk_user(2, "reader", "user");
        let admin = mk_user(1, "admin", "admin");

        assert_eq!(
            teams_index(
                State(state.clone()),
                OptionalUser(Some(reader.clone())),
                Query(TeamsQuery::default()),
                "/teams".parse().unwrap(),
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );

        state
            .teams_enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            create_team(
                State(state.clone()),
                OptionalUser(Some(reader.clone())),
                Form(CreateTeamForm {
                    _csrf: "csrf".to_string(),
                    name: "Моя команда".to_string(),
                    slug: "my-team".to_string(),
                    description: "Тест".to_string(),
                }),
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );

        assert_eq!(
            create_team(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Form(CreateTeamForm {
                    _csrf: "csrf".to_string(),
                    name: "Главная команда".to_string(),
                    slug: "main-team".to_string(),
                    description: "Переводы".to_string(),
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );

        assert_eq!(
            update_team_settings(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Path("main-team".to_string()),
                Form(TeamSettingsForm {
                    _csrf: "csrf".to_string(),
                    name: "Главная команда".to_string(),
                    description: "Описание".to_string(),
                    website_url: "https://example.com".to_string(),
                    telegram_url: "@manga_test".to_string(),
                    banner_opacity: "45".to_string(),
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        let team = load_team_by_slug(&state.pool, "main-team").await.unwrap();
        assert_eq!(team.telegram_url, "https://t.me/manga_test");
        assert_eq!(team.banner_opacity, 45);

        assert_eq!(
            add_team_series(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Path("main-team".to_string()),
                Form(TeamSeriesForm {
                    _csrf: "csrf".to_string(),
                    series_id: 10,
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );

        assert_eq!(
            add_team_member(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Path("main-team".to_string()),
                Form(TeamMemberForm {
                    _csrf: "csrf".to_string(),
                    username: "reader".to_string(),
                    role: "member".to_string(),
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );

        // Повышаем до editor, потом передаём owner, затем проверяем бан и удаление админом
        assert_eq!(
            update_team_member_role(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Path(("main-team".to_string(), 2)),
                Form(TeamMemberRoleForm {
                    _csrf: "csrf".to_string(),
                    role: "editor".to_string(),
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        assert_eq!(
            member_role(&state.pool, team.id, 2).await.as_deref(),
            Some("editor")
        );

        assert_eq!(
            toggle_ban_team(
                State(state.clone()),
                OptionalUser(Some(reader.clone())),
                Path("main-team".to_string()),
                Form(TeamCsrfForm {
                    _csrf: "csrf".to_string()
                }),
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            toggle_ban_team(
                State(state.clone()),
                OptionalUser(Some(admin.clone())),
                Path("main-team".to_string()),
                Form(TeamCsrfForm {
                    _csrf: "csrf".to_string()
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        // Забаненная команда скрыта из каталога для обычного пользователя
        let list_res = teams_index(
            State(state.clone()),
            OptionalUser(Some(reader)),
            Query(TeamsQuery::default()),
            "/teams".parse().unwrap(),
        )
        .await;
        let list_html = String::from_utf8(
            axum::body::to_bytes(list_res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(!list_html.contains("Главная команда"));

        assert_eq!(
            delete_team(
                State(state.clone()),
                OptionalUser(Some(admin)),
                Path("main-team".to_string()),
                Form(TeamCsrfForm {
                    _csrf: "csrf".to_string()
                }),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        assert!(load_team_by_slug(&state.pool, "main-team").await.is_none());
    }
}
