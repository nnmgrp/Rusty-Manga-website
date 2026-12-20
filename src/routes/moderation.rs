use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;
use sqlx::FromRow;

use crate::auth::{verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::routes::{AppState, HtmlTemplate};

#[derive(Deserialize)]
pub struct CsrfForm {
    #[serde(default)]
    pub _csrf: String,
}

pub fn require_moderator(user: &Option<AuthUser>) -> Result<&AuthUser, Response> {
    match user.as_ref() {
        None => Err(Redirect::to("/login?next=/mod/reports").into_response()),
        Some(u) if u.can_moderate() => Ok(u),
        Some(_) => Err((StatusCode::FORBIDDEN, "Доступ только для модераторов").into_response()),
    }
}

fn forbidden_csrf() -> Response {
    (
        StatusCode::FORBIDDEN,
        "Неверный CSRF-токен — обновите страницу",
    )
        .into_response()
}

fn bad_request(msg: &str) -> Response {
    (StatusCode::BAD_REQUEST, msg.to_string()).into_response()
}

fn not_found(msg: &str) -> Response {
    (StatusCode::NOT_FOUND, msg.to_string()).into_response()
}

async fn log_action(
    state: &AppState,
    actor_id: i64,
    action: &str,
    target_type: &str,
    target_id: &str,
    details: &str,
) {
    let _ = sqlx::query(
        "INSERT INTO moderation_log (actor_id, action, target_type, target_id, details)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(actor_id)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(details)
    .execute(&state.pool)
    .await;
}

/* ---------- Жалобы ---------- */

#[derive(Debug, FromRow)]
struct ReportView {
    id: i64,
    chapter_id: i64,
    reporter_name: String,
    reason: String,
    created_at: String,
    comment_author: String,
    comment_text: String,
    comment_created: String,
    comment_hidden: bool,
    comment_deleted: bool,
}

impl ReportView {
    fn created_short(&self) -> String {
        short_iso(&self.created_at)
    }
    fn comment_created_short(&self) -> String {
        short_iso(&self.comment_created)
    }
}

fn short_iso(iso: &str) -> String {
    if iso.len() >= 16 {
        format!("{} {}", &iso[..10], &iso[11..16])
    } else {
        iso.to_string()
    }
}

#[derive(Debug, FromRow)]
struct ForumReportView {
    id: i64,
    topic_id: i64,
    topic_title: String,
    reporter_name: String,
    reason: String,
    created_at: String,
    post_author: String,
    post_text: String,
    post_created: String,
    post_deleted: bool,
}

impl ForumReportView {
    fn created_short(&self) -> String {
        short_iso(&self.created_at)
    }
    fn post_created_short(&self) -> String {
        short_iso(&self.post_created)
    }
}

#[derive(Debug, FromRow)]
struct ForumCategoryRequestView {
    id: i64,
    slug: String,
    name: String,
    description: String,
    created_at: String,
    author_name: String,
}

impl ForumCategoryRequestView {
    fn created_short(&self) -> String {
        short_iso(&self.created_at)
    }
}

#[derive(Template)]
#[template(path = "reports.html")]
struct ReportsTemplate {
    nav: NavContext,
    items: Vec<ReportView>,
    forum_items: Vec<ForumReportView>,
    category_requests: Vec<ForumCategoryRequestView>,
    notice_ok: String,
}

#[derive(Deserialize, Default)]
pub struct ModQuery {
    #[serde(default)]
    pub ok: String,
}

pub async fn reports_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<ModQuery>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let items = sqlx::query_as::<_, ReportView>(
        "SELECT r.id, c.chapter_id,
                COALESCE(ru.username, '—') AS reporter_name,
                r.reason, r.created_at,
                COALESCE(cu.username, '—') AS comment_author,
                substr(c.text, 1, 300) AS comment_text,
                c.created_at AS comment_created,
                c.hidden AS comment_hidden,
                c.deleted AS comment_deleted
         FROM comment_reports r
         LEFT JOIN users ru ON ru.id = r.reporter_id
         LEFT JOIN comments c ON c.id = r.comment_id
         LEFT JOIN users cu ON cu.id = c.author_id
         WHERE r.status = 'open'
           AND r.comment_id IS NOT NULL
         ORDER BY r.created_at ASC, r.id ASC
         LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let forum_items = sqlx::query_as::<_, ForumReportView>(
        "SELECT r.id, p.topic_id, t.title AS topic_title,
                COALESCE(ru.username, '—') AS reporter_name,
                r.reason, r.created_at,
                COALESCE(pu.username, '—') AS post_author,
                substr(p.body, 1, 300) AS post_text,
                p.created_at AS post_created,
                p.deleted AS post_deleted
         FROM forum_post_reports r
         JOIN forum_posts p ON p.id = r.post_id
         JOIN forum_topics t ON t.id = p.topic_id
         LEFT JOIN users ru ON ru.id = r.reporter_id
         LEFT JOIN users pu ON pu.id = p.author_id
         WHERE r.status = 'open'
         ORDER BY r.created_at ASC, r.id ASC
         LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let category_requests = sqlx::query_as::<_, ForumCategoryRequestView>(
        "SELECT c.id, c.slug, c.name, c.description, c.created_at,
                COALESCE(u.username, '—') AS author_name
         FROM forum_categories c
         LEFT JOIN users u ON u.id = c.created_by
         WHERE c.status = 'pending'
         ORDER BY c.created_at ASC, c.id ASC
         LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let nav = NavContext::new("mod", Some(&moderator)).with_state(&state);
    let notice_ok = match q.ok.as_str() {
        "resolved" => "Жалоба закрыта.",
        "dismissed" => "Жалоба отклонена.",
        "hidden" => "Комментарий скрыт, жалоба закрыта.",
        "deleted" => "Комментарий удалён, жалоба закрыта.",
        "cat_approved" => "Категория форума одобрена.",
        "cat_rejected" => "Заявка на категорию отклонена.",
        _ => "",
    };
    HtmlTemplate(ReportsTemplate {
        nav,
        items,
        forum_items,
        category_requests,
        notice_ok: notice_ok.to_string(),
    })
    .into_response()
}

/// POST /mod/forum-categories/{id}/approve
pub async fn approve_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let res = sqlx::query(
        "UPDATE forum_categories SET status = 'approved' WHERE id = ? AND status = 'pending'",
    )
    .bind(id)
    .execute(&state.pool)
    .await;
    if res.map(|r| r.rows_affected() > 0).unwrap_or(false) {
        log_action(
            &state,
            moderator.id,
            "approve_forum_category",
            "forum_category",
            &id.to_string(),
            "Одобрена заявка на категорию форума",
        )
        .await;
    }
    Redirect::to("/mod/reports?ok=cat_approved").into_response()
}

/// POST /mod/forum-categories/{id}/reject
pub async fn reject_forum_category(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let res = sqlx::query(
        "UPDATE forum_categories SET status = 'rejected' WHERE id = ? AND status = 'pending'",
    )
    .bind(id)
    .execute(&state.pool)
    .await;
    if res.map(|r| r.rows_affected() > 0).unwrap_or(false) {
        log_action(
            &state,
            moderator.id,
            "reject_forum_category",
            "forum_category",
            &id.to_string(),
            "Отклонена заявка на категорию форума",
        )
        .await;
    }
    Redirect::to("/mod/reports?ok=cat_rejected").into_response()
}

async fn close_report(state: &AppState, report_id: i64, moderator_id: i64, status: &str) -> bool {
    let now = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";
    sqlx::query(&format!(
        "UPDATE comment_reports
         SET status = ?, resolved_by = ?, resolved_at = {now}
         WHERE id = ? AND status = 'open'"
    ))
    .bind(status)
    .bind(moderator_id)
    .bind(report_id)
    .execute(&state.pool)
    .await
    .map(|r| r.rows_affected() > 0)
    .unwrap_or(false)
}

/// Закрывает все открытые жалобы на комментарий (после скрытия/удаления).
async fn close_reports_for_comment(
    state: &AppState,
    comment_id: i64,
    moderator_id: i64,
    status: &str,
) {
    let now = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";
    let _ = sqlx::query(&format!(
        "UPDATE comment_reports
         SET status = ?, resolved_by = ?, resolved_at = {now}
         WHERE comment_id = ? AND status = 'open'"
    ))
    .bind(status)
    .bind(moderator_id)
    .bind(comment_id)
    .execute(&state.pool)
    .await;
}

pub async fn resolve_report(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if !close_report(&state, report_id, moderator.id, "resolved").await {
        return not_found("Жалоба не найдена или уже обработана");
    }
    log_action(
        &state,
        moderator.id,
        "report_resolve",
        "report",
        &report_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/reports?ok=resolved").into_response()
}

pub async fn dismiss_report(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if !close_report(&state, report_id, moderator.id, "dismissed").await {
        return not_found("Жалоба не найдена или уже обработана");
    }
    log_action(
        &state,
        moderator.id,
        "report_dismiss",
        "report",
        &report_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/reports?ok=dismissed").into_response()
}

pub async fn resolve_forum_report(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let rows = sqlx::query(
        "UPDATE forum_post_reports SET status = 'resolved' WHERE id = ? AND status = 'open'",
    )
    .bind(report_id)
    .execute(&state.pool)
    .await
    .map(|r| r.rows_affected())
    .unwrap_or(0);
    if rows == 0 {
        return not_found("Жалоба не найдена или уже обработана");
    }
    log_action(
        &state,
        moderator.id,
        "forum_report_resolve",
        "forum_report",
        &report_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/reports?ok=resolved").into_response()
}

pub async fn dismiss_forum_report(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let rows = sqlx::query(
        "UPDATE forum_post_reports SET status = 'dismissed' WHERE id = ? AND status = 'open'",
    )
    .bind(report_id)
    .execute(&state.pool)
    .await
    .map(|r| r.rows_affected())
    .unwrap_or(0);
    if rows == 0 {
        return not_found("Жалоба не найдена или уже обработана");
    }
    log_action(
        &state,
        moderator.id,
        "forum_report_dismiss",
        "forum_report",
        &report_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/reports?ok=dismissed").into_response()
}

pub async fn delete_reported_forum_post(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let post_id: Option<i64> =
        sqlx::query_scalar("SELECT post_id FROM forum_post_reports WHERE id = ?")
            .bind(report_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(post_id) = post_id else {
        return not_found("Жалоба не найдена");
    };
    let _ = sqlx::query("UPDATE forum_posts SET deleted = 1 WHERE id = ?")
        .bind(post_id)
        .execute(&state.pool)
        .await;
    let _ = sqlx::query(
        "UPDATE forum_post_reports SET status = 'resolved' WHERE post_id = ? AND status = 'open'",
    )
    .bind(post_id)
    .execute(&state.pool)
    .await;
    log_action(
        &state,
        moderator.id,
        "forum_post_delete",
        "forum_post",
        &post_id.to_string(),
        "Удалён по жалобе",
    )
    .await;
    Redirect::to("/mod/reports?ok=deleted").into_response()
}

/// Скрыть комментарий и закрыть жалобу.
pub async fn hide_reported_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let comment_id: Option<i64> =
        sqlx::query_scalar("SELECT comment_id FROM comment_reports WHERE id = ?")
            .bind(report_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(comment_id) = comment_id else {
        return not_found("Жалоба не найдена");
    };

    let deleted: bool = sqlx::query_scalar("SELECT deleted FROM comments WHERE id = ?")
        .bind(comment_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(true);
    if deleted {
        return bad_request("Комментарий уже удалён");
    }

    let now: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .fetch_one(&state.pool)
        .await
        .unwrap_or_default();
    let _ = sqlx::query(
        "UPDATE comments
         SET hidden = 1, pinned = 0, hidden_by = ?, moderated_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(moderator.id)
    .bind(&now)
    .bind(&now)
    .bind(comment_id)
    .execute(&state.pool)
    .await;
    log_action(
        &state,
        moderator.id,
        "hide",
        "comment",
        &comment_id.to_string(),
        &format!("from report #{report_id}"),
    )
    .await;
    close_reports_for_comment(&state, comment_id, moderator.id, "resolved").await;
    Redirect::to("/mod/reports?ok=hidden").into_response()
}

/// Удалить комментарий и закрыть жалобу.
pub async fn delete_reported_comment(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(report_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let comment_id: Option<i64> =
        sqlx::query_scalar("SELECT comment_id FROM comment_reports WHERE id = ?")
            .bind(report_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some(comment_id) = comment_id else {
        return not_found("Жалоба не найдена");
    };

    let _ = sqlx::query(
        "UPDATE comments
         SET deleted = 1, pinned = 0, hidden = 0,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(comment_id)
    .execute(&state.pool)
    .await;
    log_action(
        &state,
        moderator.id,
        "delete",
        "comment",
        &comment_id.to_string(),
        &format!("from report #{report_id}"),
    )
    .await;
    close_reports_for_comment(&state, comment_id, moderator.id, "resolved").await;
    Redirect::to("/mod/reports?ok=deleted").into_response()
}

/* ---------- Пользователи: муты и баны ---------- */

#[derive(Debug, FromRow)]
struct UserRow {
    id: i64,
    username: String,
    role: String,
    muted_until: Option<String>,
    banned_at: Option<String>,
    approved_at: Option<String>,
}

impl UserRow {
    fn is_pending(&self) -> bool {
        self.approved_at.is_none()
    }
    fn role_label(&self) -> &'static str {
        match self.role.as_str() {
            "admin" => "Админ",
            "mod" => "Модератор",
            _ => "Пользователь",
        }
    }
    fn muted_label(&self) -> String {
        self.muted_until
            .as_deref()
            .map(short_iso)
            .unwrap_or_default()
    }
}

#[derive(Template)]
#[template(path = "mod_users.html")]
struct ModUsersTemplate {
    nav: NavContext,
    items: Vec<UserRow>,
}

pub async fn users_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let items = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, role,
                CASE WHEN muted_until > strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                     THEN muted_until ELSE NULL END AS muted_until,
                banned_at,
                approved_at
         FROM users
         ORDER BY (approved_at IS NULL) DESC, id ASC
         LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let nav = NavContext::new("mod_users", Some(&moderator)).with_state(&state);
    HtmlTemplate(ModUsersTemplate { nav, items }).into_response()
}

#[derive(Deserialize)]
pub struct MuteForm {
    _csrf: String,
    days: String,
}

/// Проверка, что модератор может применить санкцию к `target_id`:
/// нельзя к самому себе, к админу (никому, кроме админа) и к модератору
/// (только для админа); цель должна существовать.
async fn ensure_can_sanction(
    state: &AppState,
    actor: &AuthUser,
    target_id: i64,
) -> Result<(), Response> {
    if actor.id == target_id {
        return Err(bad_request("Нельзя применить санкцию к самому себе"));
    }
    let Some(target_role) = sqlx::query_scalar::<_, String>("SELECT role FROM users WHERE id = ?")
        .bind(target_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
    else {
        return Err(not_found("Пользователь не найден"));
    };
    if target_role == "admin" || (target_role == "mod" && !actor.is_admin()) {
        return Err((
            StatusCode::FORBIDDEN,
            "Недостаточно прав для этого пользователя",
        )
            .into_response());
    }
    Ok(())
}

pub async fn mute_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<MuteForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if let Err(resp) = ensure_can_sanction(&state, &moderator, user_id).await {
        return resp;
    }
    let days: i64 = match form.days.trim().parse::<i64>() {
        Ok(d) if (1..=3650).contains(&d) => d,
        _ => return bad_request("Укажите число дней от 1 до 3650"),
    };
    let _ = sqlx::query(
        "UPDATE users
         SET muted_until = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', printf('+%d days', ?))
         WHERE id = ?",
    )
    .bind(days)
    .bind(user_id)
    .execute(&state.pool)
    .await;
    log_action(
        &state,
        moderator.id,
        "mute",
        "user",
        &user_id.to_string(),
        &format!("{days} days"),
    )
    .await;
    Redirect::to("/mod/users").into_response()
}

pub async fn unmute_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if let Err(resp) = ensure_can_sanction(&state, &moderator, user_id).await {
        return resp;
    }
    let _ = sqlx::query("UPDATE users SET muted_until = NULL WHERE id = ?")
        .bind(user_id)
        .execute(&state.pool)
        .await;
    log_action(
        &state,
        moderator.id,
        "unmute",
        "user",
        &user_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/users").into_response()
}

pub async fn ban_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if let Err(resp) = ensure_can_sanction(&state, &moderator, user_id).await {
        return resp;
    }
    let _ = sqlx::query(
        "UPDATE users
         SET banned_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(user_id)
    .execute(&state.pool)
    .await;
    let _ = sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user_id)
        .execute(&state.pool)
        .await;
    log_action(
        &state,
        moderator.id,
        "ban",
        "user",
        &user_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/users").into_response()
}

pub async fn unban_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    if let Err(resp) = ensure_can_sanction(&state, &moderator, user_id).await {
        return resp;
    }
    let _ = sqlx::query("UPDATE users SET banned_at = NULL WHERE id = ?")
        .bind(user_id)
        .execute(&state.pool)
        .await;
    log_action(
        &state,
        moderator.id,
        "unban",
        "user",
        &user_id.to_string(),
        "",
    )
    .await;
    Redirect::to("/mod/users").into_response()
}

pub async fn approve_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    let updated = sqlx::query(
        "UPDATE users
         SET approved_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
             approved_by = ?
         WHERE id = ? AND approved_at IS NULL",
    )
    .bind(moderator.id)
    .bind(user_id)
    .execute(&state.pool)
    .await;
    if updated.map(|r| r.rows_affected()).unwrap_or(0) > 0 {
        log_action(
            &state,
            moderator.id,
            "approve_user",
            "user",
            &user_id.to_string(),
            "",
        )
        .await;
    }
    Redirect::to("/mod/users").into_response()
}

pub async fn reject_user(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(user_id): Path<i64>,
    Form(form): Form<CsrfForm>,
) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    if !verify_csrf_token(&moderator, &form._csrf) {
        return forbidden_csrf();
    }
    // Удалять можно только неподтверждённую заявку обычного пользователя.
    let deleted = sqlx::query(
        "DELETE FROM users
         WHERE id = ? AND approved_at IS NULL AND role = 'user'",
    )
    .bind(user_id)
    .execute(&state.pool)
    .await;
    if deleted.map(|r| r.rows_affected()).unwrap_or(0) > 0 {
        log_action(
            &state,
            moderator.id,
            "reject_user",
            "user",
            &user_id.to_string(),
            "",
        )
        .await;
    }
    Redirect::to("/mod/users").into_response()
}

/* ---------- Журнал модерации ---------- */

#[derive(Debug, FromRow)]
struct LogRow {
    actor_name: String,
    action: String,
    target_type: String,
    target_id: String,
    details: String,
    created_at: String,
}

impl LogRow {
    fn action_label(&self) -> &'static str {
        match self.action.as_str() {
            "hide" => "Скрытие",
            "restore" => "Восстановление",
            "delete" => "Удаление",
            "pin" => "Закрепление",
            "unpin" => "Открепление",
            "report_resolve" => "Жалоба решена",
            "report_dismiss" => "Жалоба отклонена",
            "approve_user" => "Одобрение аккаунта",
            "reject_user" => "Отклонение заявки",
            "mute" => "Мут",
            "unmute" => "Снятие мута",
            "ban" => "Бан",
            "unban" => "Разбан",
            _ => "Действие",
        }
    }
    fn target_label(&self) -> String {
        match self.target_type.as_str() {
            "comment" => format!("комментарий #{}", self.target_id),
            "report" => format!("жалоба #{}", self.target_id),
            "user" => format!("пользователь #{}", self.target_id),
            other => format!("{other} #{}", self.target_id),
        }
    }
    fn created_short(&self) -> String {
        short_iso(&self.created_at)
    }
}

#[derive(Template)]
#[template(path = "mod_log.html")]
struct ModLogTemplate {
    nav: NavContext,
    items: Vec<LogRow>,
}

pub async fn log_page(State(state): State<AppState>, OptionalUser(user): OptionalUser) -> Response {
    let moderator = match require_moderator(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let items = sqlx::query_as::<_, LogRow>(
        "SELECT COALESCE(u.username, '—') AS actor_name,
                l.action, l.target_type, l.target_id, l.details, l.created_at
         FROM moderation_log l
         LEFT JOIN users u ON u.id = l.actor_id
         ORDER BY l.id DESC
         LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let nav = NavContext::new("mod_log", Some(&moderator)).with_state(&state);
    HtmlTemplate(ModLogTemplate { nav, items }).into_response()
}
