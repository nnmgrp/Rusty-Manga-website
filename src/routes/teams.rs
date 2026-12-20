use askama::Template;
use axum::extract::{Path, Query, State};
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

#[derive(Debug, FromRow)]
struct TeamRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    avatar_url: String,
}

#[derive(Debug, FromRow)]
struct TeamCardDbRow {
    slug: String,
    name: String,
    description: String,
    avatar_url: String,
    member_count: i64,
    series_count: i64,
}

pub struct TeamCardView {
    pub slug: String,
    pub name: String,
    pub initial: String,
    pub description: String,
    pub avatar_url: String,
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
    active_tab: &'static str,
    member_count: usize,
    series_count: usize,
    can_manage: bool,
    can_edit_content: bool,
    series_list: Vec<TeamSeriesView>,
    available_series: Vec<AvailableSeriesOption>,
    announcements: Vec<TeamAnnouncementView>,
    updates: Vec<TeamUpdateView>,
    members: Vec<TeamMemberView>,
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
        "SELECT id, slug, name, description, avatar_url FROM teams WHERE LOWER(slug) = LOWER(?)",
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

    let rows = sqlx::query_as::<_, TeamCardDbRow>(
        "SELECT t.slug, t.name, t.description, t.avatar_url,
                (SELECT COUNT(*) FROM team_members tm WHERE tm.team_id = t.id) AS member_count,
                (SELECT COUNT(*) FROM team_series ts WHERE ts.team_id = t.id) AS series_count
         FROM teams t
         ORDER BY t.created_at DESC, t.id DESC",
    )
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
            member_count: r.member_count,
            series_count: r.series_count,
        })
        .collect();

    let can_create_team = can_user_create_team(&state, user.as_ref()).await;
    let notice_ok = match q.ok.as_str() {
        "created" => "Команда создана.".to_string(),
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
    let can_manage = is_site_admin || my_role.as_deref() == Some("owner");
    let can_edit_content = can_manage || my_role.as_deref() == Some("editor");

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
        .map(|a| TeamAnnouncementView {
            id: a.id,
            title: a.title,
            body: a.body,
            pinned: a.pinned,
            created_short: short_date(&a.created_at),
            author_name: a.author_name.unwrap_or_else(|| "Команда".to_string()),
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
                joined_short: short_date(&m.joined_at),
            }
        })
        .collect();

    let notice_ok = match q.ok.as_str() {
        "created" => "Команда создана.".to_string(),
        "saved" => "Настройки команды сохранены.".to_string(),
        "series_added" => "Тайтл добавлен в библиотеку команды.".to_string(),
        "series_removed" => "Тайтл убран из библиотеки команды.".to_string(),
        "ann_added" => "Анонс опубликован.".to_string(),
        "ann_deleted" => "Анонс удалён.".to_string(),
        "member_added" => "Участник добавлен.".to_string(),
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
        active_tab,
        member_count: members.len(),
        series_count: series_list.len(),
        can_manage,
        can_edit_content,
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

/// POST /team/{slug}/settings
pub async fn update_team_settings(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Form(form): Form<TeamSettingsForm>,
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
    if !user.is_admin() && my_role.as_deref() != Some("owner") {
        return (StatusCode::FORBIDDEN, "Только владелец или администратор").into_response();
    }
    let name = form.name.trim();
    if name.chars().count() < 2 || name.chars().count() > MAX_TEAM_NAME_CHARS {
        return Redirect::to(&format!(
            "/team/{}?tab=members&err={}",
            team.slug,
            url_encode("Название: 2–64 символа")
        ))
        .into_response();
    }
    let description: String = form
        .description
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .chars()
        .take(MAX_TEAM_DESC_CHARS)
        .collect();
    let _ = sqlx::query("UPDATE teams SET name = ?, description = ? WHERE id = ?")
        .bind(name)
        .bind(&description)
        .bind(team.id)
        .execute(&state.pool)
        .await;
    Redirect::to(&format!("/team/{}?tab=members&ok=saved", team.slug)).into_response()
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
    if !user.is_admin() && !matches!(my_role.as_deref(), Some("owner") | Some("editor")) {
        return (StatusCode::FORBIDDEN, "Нет прав на управление библиотекой").into_response();
    }
    if form.series_id > 0 {
        let _ = sqlx::query("INSERT OR IGNORE INTO team_series (team_id, series_id) VALUES (?, ?)")
            .bind(team.id)
            .bind(form.series_id)
            .execute(&state.pool)
            .await;
    }
    Redirect::to(&format!("/team/{}?tab=library&ok=series_added", team.slug)).into_response()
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
    if !user.is_admin() && !matches!(my_role.as_deref(), Some("owner") | Some("editor")) {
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
    if !user.is_admin() && !matches!(my_role.as_deref(), Some("owner") | Some("editor")) {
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
    if !user.is_admin() && !matches!(my_role.as_deref(), Some("owner") | Some("editor")) {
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
    if !user.is_admin() && my_role.as_deref() != Some("owner") {
        return (StatusCode::FORBIDDEN, "Только владелец или администратор").into_response();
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
    if !user.is_admin() && my_role.as_deref() != Some("owner") {
        return (StatusCode::FORBIDDEN, "Только владелец или администратор").into_response();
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

        // Выключенные команды скрыты от пользователей (404)
        let res = teams_index(
            State(state.clone()),
            OptionalUser(Some(reader.clone())),
            Query(TeamsQuery::default()),
            "/teams".parse().unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Включаем команды, но создание пользователям ещё выключено -> 403
        state
            .teams_enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let res = create_team(
            State(state.clone()),
            OptionalUser(Some(reader.clone())),
            Form(CreateTeamForm {
                _csrf: "csrf".to_string(),
                name: "Моя команда".to_string(),
                slug: "my-team".to_string(),
                description: "Тест".to_string(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Админ создаёт команду, добавляет тайтл, анонс и участника
        let res = create_team(
            State(state.clone()),
            OptionalUser(Some(admin.clone())),
            Form(CreateTeamForm {
                _csrf: "csrf".to_string(),
                name: "Главная команда".to_string(),
                slug: "main-team".to_string(),
                description: "Переводы".to_string(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let res = add_team_series(
            State(state.clone()),
            OptionalUser(Some(admin.clone())),
            Path("main-team".to_string()),
            Form(TeamSeriesForm {
                _csrf: "csrf".to_string(),
                series_id: 10,
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let res = create_team_announcement(
            State(state.clone()),
            OptionalUser(Some(admin.clone())),
            Path("main-team".to_string()),
            Form(TeamAnnouncementForm {
                _csrf: "csrf".to_string(),
                title: "Анонс 1".to_string(),
                body: "Скоро новая глава".to_string(),
                pinned: Some("1".to_string()),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let res = add_team_member(
            State(state.clone()),
            OptionalUser(Some(admin)),
            Path("main-team".to_string()),
            Form(TeamMemberForm {
                _csrf: "csrf".to_string(),
                username: "reader".to_string(),
                role: "editor".to_string(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let res = team_detail_page(
            State(state),
            OptionalUser(Some(reader)),
            Path("main-team".to_string()),
            Query(TeamDetailQuery::default()),
            "/team/main-team".parse().unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("Главная команда"));
        assert!(html.contains("Демо тайтл"));
    }
}
