use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;

use crate::auth::{AuthUser, NavContext, OptionalUser};
use crate::models::{format_chapter_number, SeriesCatalogRow, SeriesRow};
use crate::routes::{AppState, HtmlTemplate};
use crate::thumbs;

const CATALOG_PER_PAGE: i64 = 24;

#[derive(Deserialize, Default)]
pub struct CatalogQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub view: String,
    #[serde(default)]
    pub page: i64,
}

fn normalize_catalog_sort(raw: &str) -> &'static str {
    match raw.trim() {
        "newest" => "newest",
        "chapters" => "chapters",
        "alpha" => "alpha",
        _ => "updated",
    }
}

fn normalize_catalog_view(raw: &str) -> &'static str {
    match raw.trim() {
        "list" => "list",
        "grid" => "grid",
        _ => "",
    }
}

fn encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn build_catalog_page_items(current: i64, total: i64) -> Vec<i64> {
    if total <= 1 {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut last_ellipsis = false;
    for i in 1..=total {
        if i == 1 || i == total || (i - current).abs() <= 1 {
            items.push(i);
            last_ellipsis = false;
        } else if !last_ellipsis {
            items.push(0);
            last_ellipsis = true;
        }
    }
    items
}

struct CatalogPageItem {
    num: i64,
    url: String,
    is_current: bool,
    is_ellipsis: bool,
}

#[derive(Template)]
#[template(path = "catalog.html")]
struct CatalogTemplate {
    nav: NavContext,
    q: String,
    format: String,
    status: String,
    sort: String,
    view_param: String,
    series: Vec<SeriesCatalogRow>,
    total_count: i64,
    total_pages: i64,
    range_from: i64,
    range_to: i64,
    has_prev: bool,
    has_next: bool,
    prev_url: String,
    next_url: String,
    page_items: Vec<CatalogPageItem>,
}

fn build_catalog_page_url(
    q: &str,
    format: &str,
    status: &str,
    sort: &str,
    view_param: &str,
    target_page: i64,
) -> String {
    let mut params = Vec::new();
    let q_trim = q.trim();
    if !q_trim.is_empty() {
        params.push(format!("q={}", encode_query_component(q_trim)));
    }
    if !format.is_empty() {
        params.push(format!("format={}", encode_query_component(format)));
    }
    if !status.is_empty() {
        params.push(format!("status={}", encode_query_component(status)));
    }
    if sort != "updated" {
        params.push(format!("sort={sort}"));
    }
    if !view_param.is_empty() {
        params.push(format!("view={view_param}"));
    }
    if target_page > 1 {
        params.push(format!("page={target_page}"));
    }
    if params.is_empty() {
        "/".to_string()
    } else {
        format!("/?{}", params.join("&"))
    }
}

impl CatalogTemplate {
    fn has_active_filters(&self) -> bool {
        !self.q.trim().is_empty() || !self.format.is_empty() || !self.status.is_empty()
    }
}

pub async fn catalog(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let q_trim = query.q.trim();
    let format_trim = query.format.trim();
    let status_trim = query.status.trim();
    let sort_key = normalize_catalog_sort(&query.sort);
    let view_param = normalize_catalog_view(&query.view);
    let pattern = format!("%{q_trim}%");
    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);

    let total_count: i64 = match sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM series s
         WHERE (? = '%%' OR s.title LIKE ? OR s.alt_titles LIKE ? OR s.author LIKE ?)
           AND (? = '' OR s.format = ?)
           AND (? = '' OR s.status = ?)",
    )
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(format_trim)
    .bind(format_trim)
    .bind(status_trim)
    .bind(status_trim)
    .fetch_one(&state.pool)
    .await
    {
        Ok(cnt) => cnt,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка подсчёта каталога: {err}"),
            )
                .into_response();
        }
    };

    let total_pages = ((total_count + CATALOG_PER_PAGE - 1) / CATALOG_PER_PAGE).max(1);
    let page = query.page.max(1).min(total_pages);
    let offset = (page - 1) * CATALOG_PER_PAGE;

    let order_sql = match sort_key {
        "newest" => "COALESCE(s.year, 0) DESC, s.updated_at DESC, s.id DESC",
        "chapters" => "chapter_count DESC, s.updated_at DESC, s.id DESC",
        "alpha" => "s.title COLLATE NOCASE ASC, s.id ASC",
        _ => "s.updated_at DESC, s.id DESC",
    };

    let sql = format!(
        "SELECT s.id, s.slug, s.title, s.year, s.status, s.format, s.reading_direction,
                s.author, s.cover_path,
                (SELECT COUNT(*) FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published') AS chapter_count,
                (SELECT c.number FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published'
                 ORDER BY c.number DESC, c.id DESC LIMIT 1) AS last_chapter_number,
                (SELECT c.label FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published'
                 ORDER BY c.number DESC, c.id DESC LIMIT 1) AS last_chapter_label,
                (SELECT c.id FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published'
                 ORDER BY c.number ASC, c.id ASC LIMIT 1) AS first_chapter_id,
                COALESCE((SELECT le.status FROM library_entries le
                          WHERE le.user_id = ? AND le.series_id = s.id), '') AS lib_status
         FROM series s
         WHERE (? = '%%' OR s.title LIKE ? OR s.alt_titles LIKE ? OR s.author LIKE ?)
           AND (? = '' OR s.format = ?)
           AND (? = '' OR s.status = ?)
         ORDER BY {order_sql}
         LIMIT ? OFFSET ?"
    );

    let rows = sqlx::query_as::<_, SeriesCatalogRow>(&sql)
        .bind(viewer_id)
        .bind(&pattern)
        .bind(&pattern)
        .bind(&pattern)
        .bind(&pattern)
        .bind(format_trim)
        .bind(format_trim)
        .bind(status_trim)
        .bind(status_trim)
        .bind(CATALOG_PER_PAGE)
        .bind(offset)
        .fetch_all(&state.pool)
        .await;

    match rows {
        Ok(mut series) => {
            for item in &mut series {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            let (range_from, range_to) = if total_count == 0 || series.is_empty() {
                (0, 0)
            } else {
                (offset + 1, offset + series.len() as i64)
            };
            let page_nums = build_catalog_page_items(page, total_pages);
            let page_items = page_nums
                .into_iter()
                .map(|n| CatalogPageItem {
                    num: n,
                    url: if n > 0 {
                        build_catalog_page_url(
                            &query.q,
                            format_trim,
                            status_trim,
                            sort_key,
                            view_param,
                            n,
                        )
                    } else {
                        String::new()
                    },
                    is_current: n == page,
                    is_ellipsis: n == 0,
                })
                .collect();
            let prev_url = build_catalog_page_url(
                &query.q,
                format_trim,
                status_trim,
                sort_key,
                view_param,
                (page - 1).max(1),
            );
            let next_url = build_catalog_page_url(
                &query.q,
                format_trim,
                status_trim,
                sort_key,
                view_param,
                (page + 1).min(total_pages),
            );
            HtmlTemplate(CatalogTemplate {
                nav: NavContext::new("catalog", user.as_ref()).with_state(&state),
                q: query.q,
                format: format_trim.to_string(),
                status: status_trim.to_string(),
                sort: sort_key.to_string(),
                view_param: view_param.to_string(),
                series,
                total_count,
                total_pages,
                range_from,
                range_to,
                has_prev: page > 1,
                has_next: page < total_pages,
                prev_url,
                next_url,
                page_items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения каталога: {err}"),
        )
            .into_response(),
    }
}

#[derive(FromRow)]
struct CatalogChapterDb {
    id: i64,
    number: f64,
    label: String,
    title: String,
    created_at: String,
    page_count: i64,
    read_page: i64,
    is_read: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogChapterJson {
    id: i64,
    number: f64,
    label: String,
    title: String,
    date: String,
    page_count: i64,
    read_page: i64,
    is_read: bool,
}

#[derive(Serialize)]
struct CatalogChaptersResp {
    slug: String,
    chapters: Vec<CatalogChapterJson>,
}

/// GET /api/catalog/{slug}/chapters — публичный список опубликованных глав для раскрываемого режима каталога.
pub async fn catalog_series_chapters(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
) -> Response {
    let series_id: Option<i64> =
        match sqlx::query_scalar("SELECT id FROM series WHERE slug = ? LIMIT 1")
            .bind(&slug)
            .fetch_optional(&state.pool)
            .await
        {
            Ok(id) => id,
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": format!("Ошибка БД: {err}") })),
                )
                    .into_response();
            }
        };

    let Some(series_id) = series_id else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Тайтл не найден" })),
        )
            .into_response();
    };

    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let rows = match sqlx::query_as::<_, CatalogChapterDb>(
        "SELECT c.id, c.number, c.label, c.title, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                COALESCE((SELECT rp.page FROM reading_progress rp
                          WHERE rp.chapter_id = c.id AND rp.user_id = ?), 0) AS read_page,
                EXISTS(SELECT 1 FROM reading_progress rp
                       WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
         FROM chapters c
         WHERE c.series_id = ? AND c.status = 'published'
         ORDER BY c.number DESC, c.id DESC",
    )
    .bind(viewer_id)
    .bind(viewer_id)
    .bind(series_id)
    .fetch_all(&state.pool)
    .await
    {
        Ok(list) => list,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": format!("Ошибка чтения глав: {err}") })),
            )
                .into_response();
        }
    };

    let chapters = rows
        .into_iter()
        .map(|c| {
            let label = if !c.label.trim().is_empty() {
                c.label.trim().to_string()
            } else {
                format!("Глава {}", format_chapter_number(c.number))
            };
            let date = c.created_at.get(..10).unwrap_or(&c.created_at).to_string();
            CatalogChapterJson {
                id: c.id,
                number: c.number,
                label,
                title: c.title,
                date,
                page_count: c.page_count,
                read_page: c.read_page,
                is_read: c.is_read,
            }
        })
        .collect();

    (
        StatusCode::OK,
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        )],
        Json(CatalogChaptersResp { slug, chapters }),
    )
        .into_response()
}

#[derive(FromRow)]
struct DetailChapterDb {
    id: i64,
    number: f64,
    label: String,
    title: String,
    translator: String,
    created_at: String,
    page_count: i64,
    is_read: bool,
}

impl DetailChapterDb {
    fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    fn short_date(&self) -> &str {
        self.created_at.get(..10).unwrap_or(&self.created_at)
    }
}

pub struct DetailChapterView {
    pub id: i64,
    pub label: String,
    pub title: String,
    pub translator: String,
    pub date: String,
    pub page_count: i64,
    pub is_read: bool,
}

const OG_DESC_MAX_CHARS: usize = 160;

pub fn public_url(base_url: &str, path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let base = base_url.trim().trim_end_matches('/');
    let rel = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if base.is_empty() {
        rel
    } else {
        format!("{base}{rel}")
    }
}

pub fn clean_og_description(raw: &str, fallback: &str) -> String {
    let mut collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        collapsed = fallback.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    if collapsed.chars().count() > OG_DESC_MAX_CHARS {
        let head: String = collapsed.chars().take(OG_DESC_MAX_CHARS - 1).collect();
        format!("{}…", head.trim_end())
    } else {
        collapsed
    }
}

#[derive(Deserialize, Default)]
pub struct DetailQuery {
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
    #[serde(default)]
    pub team: String,
}

#[derive(FromRow)]
struct ParticipatingTeamDb {
    id: i64,
    slug: String,
    name: String,
}

pub struct ParticipatingTeamView {
    pub id: i64,
    pub name: String,
    pub href: String,
}

#[derive(FromRow)]
struct BranchSummaryDb {
    team_id: Option<i64>,
    team_slug: Option<String>,
    team_name: Option<String>,
    chapter_count: i64,
    last_number: Option<f64>,
    last_label: Option<String>,
}

pub struct TranslationBranchView {
    pub key: String,
    pub name: String,
    pub chapter_count: i64,
    pub last_label: String,
    pub href: String,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
    nav: NavContext,
    series: SeriesRow,
    cover_url: String,
    cover_full_url: String,
    og_description: String,
    og_image: String,
    twitter_card: &'static str,
    status_label: &'static str,
    format_label: &'static str,
    genres: Vec<String>,
    chapters: Vec<DetailChapterView>,
    primary_chapter_id: Option<i64>,
    primary_chapter_cta: String,
    lib_status: String,
    user_rating: i64,
    can_upload_chapter: bool,
    branches_enabled: bool,
    show_branch_picker: bool,
    active_branch_name: String,
    branches: Vec<TranslationBranchView>,
    participating_teams: Vec<ParticipatingTeamView>,
    upload_teams: Vec<ParticipatingTeamView>,
    notice_ok: String,
    notice_err: String,
}

pub async fn series_detail(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(slug): Path<String>,
    Query(q): Query<DetailQuery>,
) -> Response {
    let series = match sqlx::query_as::<_, SeriesRow>("SELECT * FROM series WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "Тайтл не найден").into_response(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка БД: {err}"),
            )
                .into_response()
        }
    };

    let teams_enabled = state.is_teams_enabled();
    let branches_enabled =
        crate::db::get_setting(&state.pool, "translation_branches_enabled", "0").await == "1";

    let participating_teams: Vec<ParticipatingTeamView> = if teams_enabled {
        sqlx::query_as::<_, ParticipatingTeamDb>(
            "SELECT DISTINCT t.id, t.slug, t.name
             FROM teams t
             WHERE t.id IN (
                 SELECT ts.team_id FROM team_series ts WHERE ts.series_id = ?
                 UNION
                 SELECT c.team_id FROM chapters c
                 WHERE c.series_id = ? AND c.status = 'published' AND c.team_id IS NOT NULL
             )
             ORDER BY t.name COLLATE NOCASE ASC, t.id ASC",
        )
        .bind(series.id)
        .bind(series.id)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|t| ParticipatingTeamView {
            href: if branches_enabled {
                format!("/manga/{}?team={}", series.slug, t.slug)
            } else {
                format!("/team/{}", t.slug)
            },
            id: t.id,
            name: t.name,
        })
        .collect()
    } else {
        Vec::new()
    };

    let mut branches: Vec<TranslationBranchView> = Vec::new();
    let mut selected_branch_key: Option<String> = None;
    let mut selected_branch_team_id: Option<Option<i64>> = None;
    let mut active_branch_name = String::new();
    let mut show_branch_picker = false;

    if branches_enabled {
        let summaries = sqlx::query_as::<_, BranchSummaryDb>(
            "SELECT c.team_id, t.slug AS team_slug, t.name AS team_name,
                    COUNT(*) AS chapter_count,
                    (SELECT c2.number FROM chapters c2
                     WHERE c2.series_id = ? AND c2.status = 'published' AND c2.team_id IS c.team_id
                     ORDER BY c2.number DESC, c2.id DESC LIMIT 1) AS last_number,
                    (SELECT c2.label FROM chapters c2
                     WHERE c2.series_id = ? AND c2.status = 'published' AND c2.team_id IS c.team_id
                     ORDER BY c2.number DESC, c2.id DESC LIMIT 1) AS last_label
             FROM chapters c
             LEFT JOIN teams t ON t.id = c.team_id
             WHERE c.series_id = ? AND c.status = 'published'
             GROUP BY c.team_id
             ORDER BY CASE WHEN c.team_id IS NULL THEN 1 ELSE 0 END, t.name COLLATE NOCASE ASC",
        )
        .bind(series.id)
        .bind(series.id)
        .bind(series.id)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();

        for b in &summaries {
            let key = match (b.team_id, b.team_slug.as_deref()) {
                (Some(_), Some(s)) => s.to_string(),
                (Some(id), None) => id.to_string(),
                (None, _) => "site".to_string(),
            };
            let name = match (b.team_id, b.team_name.as_deref()) {
                (Some(_), Some(n)) if !n.trim().is_empty() => n.trim().to_string(),
                (Some(id), _) => format!("Команда #{id}"),
                (None, _) => "Без команды (сайт)".to_string(),
            };
            let last_label = b
                .last_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    b.last_number
                        .map(|n| format!("Глава {}", format_chapter_number(n)))
                })
                .unwrap_or_default();
            branches.push(TranslationBranchView {
                href: format!("/manga/{}?team={}", series.slug, key),
                key,
                name,
                chapter_count: b.chapter_count,
                last_label,
            });
        }

        let team_q = q.team.trim();
        if !team_q.is_empty() {
            if let Some(pos) = branches.iter().position(|b| b.key == team_q) {
                selected_branch_key = Some(branches[pos].key.clone());
                selected_branch_team_id = Some(summaries[pos].team_id);
                active_branch_name = branches[pos].name.clone();
            }
        } else if branches.len() == 1 {
            selected_branch_key = Some(branches[0].key.clone());
            selected_branch_team_id = Some(summaries[0].team_id);
            active_branch_name = branches[0].name.clone();
        } else if branches.len() >= 2 {
            show_branch_picker = true;
        }
    }

    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let chapters_raw = if show_branch_picker {
        Vec::new()
    } else if let Some(filter_team) = selected_branch_team_id {
        match filter_team {
            Some(tid) => sqlx::query_as::<_, DetailChapterDb>(
                "SELECT c.id, c.number, c.label, c.title, c.translator, c.created_at,
                        (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                        EXISTS(SELECT 1 FROM reading_progress rp
                               WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
                 FROM chapters c
                 WHERE c.series_id = ? AND c.status = 'published' AND c.team_id = ?
                 ORDER BY c.number DESC, c.id DESC",
            )
            .bind(viewer_id)
            .bind(series.id)
            .bind(tid)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default(),
            None => sqlx::query_as::<_, DetailChapterDb>(
                "SELECT c.id, c.number, c.label, c.title, c.translator, c.created_at,
                        (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                        EXISTS(SELECT 1 FROM reading_progress rp
                               WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
                 FROM chapters c
                 WHERE c.series_id = ? AND c.status = 'published' AND c.team_id IS NULL
                 ORDER BY c.number DESC, c.id DESC",
            )
            .bind(viewer_id)
            .bind(series.id)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default(),
        }
    } else {
        sqlx::query_as::<_, DetailChapterDb>(
            "SELECT c.id, c.number, c.label, c.title, c.translator, c.created_at,
                    (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                    EXISTS(SELECT 1 FROM reading_progress rp
                           WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
             FROM chapters c
             WHERE c.series_id = ? AND c.status = 'published'
             ORDER BY c.number DESC, c.id DESC",
        )
        .bind(viewer_id)
        .bind(series.id)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
    };

    let _ = selected_branch_key;
    let total = chapters_raw.len();
    let read_count = chapters_raw.iter().filter(|c| c.is_read).count();
    let primary_index = if read_count > 0 && read_count < total {
        // Продолжаем с первой непрочитанной главы по возрастанию номера.
        chapters_raw.iter().rposition(|c| !c.is_read)
    } else {
        // Иначе предлагаем начать с первой главы (последняя в списке по убыванию).
        total.checked_sub(1)
    };

    let primary_chapter_id = primary_index.map(|i| chapters_raw[i].id);
    let primary_chapter_cta = match primary_index.map(|i| &chapters_raw[i]) {
        Some(ch) if read_count > 0 && read_count < total => {
            format!("Продолжить · {}", ch.display_label())
        }
        Some(ch) => format!("Читать · {}", ch.display_label()),
        None => String::new(),
    };

    let chapters = chapters_raw
        .into_iter()
        .map(|c| DetailChapterView {
            id: c.id,
            label: c.display_label(),
            title: c.title.clone(),
            translator: c.translator.clone(),
            date: c.short_date().to_string(),
            page_count: c.page_count,
            is_read: c.is_read,
        })
        .collect();

    let (lib_status, user_rating) = match user.as_ref() {
        Some(u) => sqlx::query_as::<_, (String, Option<i64>)>(
            "SELECT status, rating FROM library_entries WHERE user_id = ? AND series_id = ?",
        )
        .bind(u.id)
        .bind(series.id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .map(|(s, r)| (s, r.unwrap_or(0)))
        .unwrap_or_else(|| (String::new(), 0)),
        None => (String::new(), 0),
    };

    let cover_url = thumbs::cover_display_url(&state.media_dir, &series.cover_path);
    let cover_full_url = thumbs::cover_original_url(&state.media_dir, &series.cover_path);
    let status_label = series.status_label();
    let format_label = series.format_label();
    let og_description = clean_og_description(
        &series.description,
        &format!("{format_label} · {status_label} — читать онлайн"),
    );
    let og_image = public_url(&state.public_base_url, &cover_url);
    let twitter_card = if og_image.is_empty() {
        "summary"
    } else {
        "summary_large_image"
    };
    let genres = series.genres();
    let can_upload_chapter =
        crate::routes::admin::can_upload_to_series(&state, user.as_ref(), series.id).await;
    let upload_teams: Vec<ParticipatingTeamView> = if can_upload_chapter && teams_enabled {
        let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
        if is_admin {
            sqlx::query_as::<_, ParticipatingTeamDb>(
                "SELECT id, slug, name FROM teams WHERE banned_at IS NULL ORDER BY name COLLATE NOCASE ASC",
            )
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default()
        } else {
            sqlx::query_as::<_, ParticipatingTeamDb>(
                "SELECT t.id, t.slug, t.name
                 FROM team_series ts
                 JOIN teams t ON t.id = ts.team_id
                 JOIN team_members tm ON tm.team_id = ts.team_id
                 WHERE ts.series_id = ? AND tm.user_id = ?
                   AND tm.role IN ('owner', 'editor') AND t.banned_at IS NULL
                 ORDER BY t.name COLLATE NOCASE ASC",
            )
            .bind(series.id)
            .bind(viewer_id)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default()
        }
        .into_iter()
        .map(|t| ParticipatingTeamView {
            href: format!("/team/{}", t.slug),
            id: t.id,
            name: t.name,
        })
        .collect()
    } else {
        Vec::new()
    };
    let notice_ok = match q.ok.as_str() {
        "chapter" => "Глава загружена и сжата в WebP.".to_string(),
        _ => String::new(),
    };
    let nav = NavContext::new("catalog", user.as_ref()).with_state(&state);

    HtmlTemplate(DetailTemplate {
        nav,
        series,
        cover_url,
        cover_full_url,
        og_description,
        og_image,
        twitter_card,
        status_label,
        format_label,
        genres,
        chapters,
        primary_chapter_id,
        primary_chapter_cta,
        lib_status,
        user_rating,
        can_upload_chapter,
        branches_enabled,
        show_branch_picker,
        active_branch_name,
        branches,
        participating_teams,
        upload_teams,
        notice_ok,
        notice_err: q.err,
    })
    .into_response()
}

#[derive(Template)]
#[template(path = "read.html")]
struct ReadTemplate {
    chapter_id: i64,
    chapter_label: String,
    chapter_title: String,
    series_slug: String,
    series_title: String,
    og_title: String,
    og_description: String,
    og_image: String,
    twitter_card: &'static str,
    first_page_url: String,
    is_logged_in: bool,
    user_id: i64,
    csrf_token: String,
}

fn safe_media_preload_url(raw_path: &str) -> String {
    let rel = raw_path.trim().trim_start_matches('/');
    if rel.is_empty()
        || rel.contains('\\')
        || rel.contains(':')
        || rel.contains('?')
        || rel.contains('#')
        || rel.bytes().any(|b| b.is_ascii_control())
        || rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return String::new();
    }
    format!("/media/{rel}")
}

pub async fn read_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
) -> Response {
    let is_admin = user.as_ref().is_some_and(AuthUser::is_admin);
    let row = sqlx::query_as::<
        _,
        (
            i64,
            f64,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
        ),
    >(
        "SELECT c.id, c.number, c.label, c.title, s.slug, s.title, c.status,
                s.description, s.cover_path,
                COALESCE((SELECT p.file_path FROM chapter_pages p
                          WHERE p.chapter_id = c.id ORDER BY p.page_index ASC LIMIT 1), '')
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.id = ?",
    )
    .bind(chapter_id)
    .fetch_optional(&state.pool)
    .await;

    match row {
        Ok(Some((
            id,
            number,
            label,
            ch_title,
            series_slug,
            series_title,
            status,
            series_description,
            series_cover_path,
            first_page_path,
        ))) => {
            if status != "published" && !is_admin {
                return (StatusCode::NOT_FOUND, "Глава не найдена").into_response();
            }
            let chapter_label = if !label.trim().is_empty() {
                label
            } else {
                format!("Глава {}", format_chapter_number(number))
            };
            let og_title = format!("{chapter_label} · {series_title}");
            let og_description = clean_og_description(
                &series_description,
                &format!("Читать «{series_title}» — {chapter_label}"),
            );
            let cover_rel_url = thumbs::cover_display_url(&state.media_dir, &series_cover_path);
            let og_image = public_url(&state.public_base_url, &cover_rel_url);
            let twitter_card = if og_image.is_empty() {
                "summary"
            } else {
                "summary_large_image"
            };
            let first_page_url = safe_media_preload_url(&first_page_path);
            let is_logged_in = user.is_some();
            let user_id = user.as_ref().map(|u| u.id).unwrap_or(0);
            let csrf_token = user
                .as_ref()
                .map(|u| u.csrf_token.clone())
                .unwrap_or_default();
            HtmlTemplate(ReadTemplate {
                chapter_id: id,
                chapter_label,
                chapter_title: ch_title,
                series_slug,
                series_title,
                og_title,
                og_description,
                og_image,
                twitter_card,
                first_page_url,
                is_logged_in,
                user_id,
                csrf_token,
            })
            .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "Глава не найдена").into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка БД: {err}"),
        )
            .into_response(),
    }
}

/* ---------- Библиотека пользователя ---------- */

#[derive(Deserialize, Default)]
pub struct LibraryQuery {
    #[serde(default)]
    pub tab: String,
}

#[derive(Debug, FromRow)]
pub struct LibraryCardRow {
    pub slug: String,
    pub title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub lib_status: String,
    pub total_chapters: i64,
    pub read_chapters: i64,
}

impl LibraryCardRow {
    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn unread(&self) -> i64 {
        (self.total_chapters - self.read_chapters).max(0)
    }

    pub fn initial(&self) -> String {
        self.title
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_string())
    }

    pub fn status_label(&self) -> &'static str {
        match self.lib_status.as_str() {
            "reading" => "Читаю",
            "planned" => "В планах",
            "completed" => "Прочитано",
            _ => "",
        }
    }
}

#[derive(Template)]
#[template(path = "library.html")]
struct LibraryTemplate {
    nav: NavContext,
    tab: &'static str,
    items: Vec<LibraryCardRow>,
}

pub async fn library(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<LibraryQuery>,
) -> Response {
    let Some(user) = user.as_ref() else {
        return Redirect::to("/login?next=/library").into_response();
    };
    let tab = match q.tab.trim() {
        "reading" => "reading",
        "planned" => "planned",
        "completed" => "completed",
        _ => "all",
    };

    let rows = sqlx::query_as::<_, LibraryCardRow>(
        "SELECT s.slug, s.title, s.cover_path, le.status AS lib_status,
                (SELECT COUNT(*) FROM chapters c
                 WHERE c.series_id = s.id AND c.status = 'published') AS total_chapters,
                (SELECT COUNT(*) FROM chapters c
                 JOIN reading_progress rp ON rp.chapter_id = c.id AND rp.user_id = ?
                 WHERE c.series_id = s.id AND c.status = 'published' AND rp.is_read = 1) AS read_chapters
         FROM library_entries le
         JOIN series s ON s.id = le.series_id
         WHERE le.user_id = ? AND (? = 'all' OR le.status = ?)
         ORDER BY le.updated_at DESC, s.id DESC",
    )
    .bind(user.id)
    .bind(user.id)
    .bind(tab)
    .bind(tab)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(LibraryTemplate {
                nav: NavContext::new("library", Some(user)).with_state(&state),
                tab,
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения библиотеки: {err}"),
        )
            .into_response(),
    }
}

/* ---------- Обновления (последние опубликованные главы) ---------- */

#[derive(Debug, FromRow)]
pub struct UpdateRow {
    pub chapter_id: i64,
    pub number: f64,
    pub label: String,
    pub chapter_title: String,
    pub created_at: String,
    pub series_slug: String,
    pub series_title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub is_read: bool,
}

impl UpdateRow {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn short_date(&self) -> &str {
        self.created_at.get(..10).unwrap_or(&self.created_at)
    }

    pub fn read_url(&self) -> String {
        format!("/read/{}", self.chapter_id)
    }
}

#[derive(Template)]
#[template(path = "updates.html")]
struct UpdatesTemplate {
    nav: NavContext,
    items: Vec<UpdateRow>,
}

pub async fn updates(State(state): State<AppState>, OptionalUser(user): OptionalUser) -> Response {
    let viewer_id = user.as_ref().map(|u| u.id).unwrap_or(-1);
    let rows = sqlx::query_as::<_, UpdateRow>(
        "SELECT c.id AS chapter_id, c.number, c.label, c.title AS chapter_title, c.created_at,
                s.slug AS series_slug, s.title AS series_title, s.cover_path,
                EXISTS(SELECT 1 FROM reading_progress rp
                       WHERE rp.chapter_id = c.id AND rp.user_id = ? AND rp.is_read = 1) AS is_read
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.status = 'published'
         ORDER BY c.created_at DESC, c.id DESC
         LIMIT 60",
    )
    .bind(viewer_id)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(UpdatesTemplate {
                nav: NavContext::new("updates", user.as_ref()).with_state(&state),
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения обновлений: {err}"),
        )
            .into_response(),
    }
}

/* ---------- История чтения ---------- */

#[derive(Debug, FromRow)]
pub struct HistoryRow {
    pub chapter_id: i64,
    pub number: f64,
    pub label: String,
    pub series_slug: String,
    pub series_title: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub page: i64,
    pub total_pages: i64,
    pub is_read: bool,
    pub updated_at: String,
}

impl HistoryRow {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn progress_pct(&self) -> i64 {
        if self.is_read {
            100
        } else if self.total_pages > 0 {
            (self.page * 100 / self.total_pages).clamp(0, 100)
        } else {
            0
        }
    }

    pub fn short_time(&self) -> String {
        let iso = &self.updated_at;
        if iso.len() >= 16 {
            format!("{} {}", &iso[..10], &iso[11..16])
        } else {
            iso.clone()
        }
    }

    pub fn read_url(&self) -> String {
        format!("/read/{}", self.chapter_id)
    }
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryTemplate {
    nav: NavContext,
    items: Vec<HistoryRow>,
}

pub async fn history(State(state): State<AppState>, OptionalUser(user): OptionalUser) -> Response {
    let Some(user) = user.as_ref() else {
        return Redirect::to("/login?next=/history").into_response();
    };
    let rows = sqlx::query_as::<_, HistoryRow>(
        "SELECT c.id AS chapter_id, c.number, c.label,
                s.slug AS series_slug, s.title AS series_title, s.cover_path,
                rp.page, rp.is_read, rp.updated_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS total_pages
         FROM reading_progress rp
         JOIN chapters c ON c.id = rp.chapter_id
         JOIN series s ON s.id = c.series_id
         WHERE rp.user_id = ?
         ORDER BY rp.updated_at DESC
         LIMIT 50",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await;

    match rows {
        Ok(mut items) => {
            for item in &mut items {
                item.thumb_url = thumbs::cover_display_url(&state.media_dir, &item.cover_path);
            }
            HtmlTemplate(HistoryTemplate {
                nav: NavContext::new("history", Some(user)).with_state(&state),
                items,
            })
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Ошибка чтения истории: {err}"),
        )
            .into_response(),
    }
}

/* ---------- robots.txt, Atom feed и 404 fallback ---------- */

const ROBOTS_TXT: &str = "\
User-agent: *
Allow: /
Disallow: /admin
Disallow: /mod
Disallow: /account
Disallow: /api/
Disallow: /login
Disallow: /register
";

pub async fn robots_txt() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )],
        ROBOTS_TXT,
    )
        .into_response()
}

pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn normalize_atom_ts(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return "1970-01-01T00:00:00Z".to_string();
    }
    let mut iso = if t.len() >= 19 && t.as_bytes().get(10) == Some(&b' ') {
        format!("{}T{}", &t[..10], &t[11..])
    } else {
        t.to_string()
    };
    if !iso.ends_with('Z') && !iso.contains('+') && iso.len() == 19 {
        iso.push('Z');
    }
    iso
}

#[derive(FromRow)]
struct FeedChapterRow {
    id: i64,
    number: f64,
    label: String,
    chapter_title: String,
    created_at: String,
    series_title: String,
}

pub async fn atom_feed(State(state): State<AppState>) -> Response {
    let rows = match sqlx::query_as::<_, FeedChapterRow>(
        "SELECT c.id, c.number, c.label, c.title AS chapter_title, c.created_at,
                s.title AS series_title
         FROM chapters c
         JOIN series s ON s.id = c.series_id
         WHERE c.status = 'published'
         ORDER BY c.created_at DESC, c.id DESC
         LIMIT 30",
    )
    .fetch_all(&state.pool)
    .await
    {
        Ok(r) => r,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Ошибка формирования ленты: {err}"),
            )
                .into_response();
        }
    };

    let base = state.public_base_url.trim().trim_end_matches('/');
    let feed_id = if base.is_empty() {
        "urn:mrv:feed".to_string()
    } else {
        format!("{base}/feed.xml")
    };
    let self_href = public_url(base, "/feed.xml");
    let alt_href = public_url(base, "/");

    let feed_updated = match rows.first() {
        Some(first) => normalize_atom_ts(&first.created_at),
        None => sqlx::query_scalar::<_, String>("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
            .fetch_one(&state.pool)
            .await
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string()),
    };

    let mut xml = String::with_capacity(512 + rows.len() * 320);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str("<feed xmlns=\"http://www.w3.org/2005/Atom\">\n");
    xml.push_str("  <title>Читалка — обновления</title>\n");
    xml.push_str(&format!("  <id>{}</id>\n", xml_escape(&feed_id)));
    xml.push_str(&format!(
        "  <link rel=\"self\" type=\"application/atom+xml\" href=\"{}\"/>\n",
        xml_escape(&self_href)
    ));
    xml.push_str(&format!(
        "  <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n",
        xml_escape(&alt_href)
    ));
    xml.push_str(&format!(
        "  <updated>{}</updated>\n",
        xml_escape(&feed_updated)
    ));

    for row in rows {
        let chapter_label = if !row.label.trim().is_empty() {
            row.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(row.number))
        };
        let entry_title = if row.chapter_title.trim().is_empty() {
            format!("{} — {chapter_label}", row.series_title)
        } else {
            format!(
                "{} — {chapter_label}: {}",
                row.series_title,
                row.chapter_title.trim()
            )
        };
        let read_path = format!("/read/{}", row.id);
        let entry_href = public_url(base, &read_path);
        let entry_id = if base.is_empty() {
            format!("urn:mrv:chapter:{}", row.id)
        } else {
            format!("{base}{read_path}")
        };
        let updated = normalize_atom_ts(&row.created_at);

        xml.push_str("  <entry>\n");
        xml.push_str(&format!("    <id>{}</id>\n", xml_escape(&entry_id)));
        xml.push_str(&format!(
            "    <title>{}</title>\n",
            xml_escape(&entry_title)
        ));
        xml.push_str(&format!(
            "    <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n",
            xml_escape(&entry_href)
        ));
        xml.push_str(&format!(
            "    <updated>{}</updated>\n",
            xml_escape(&updated)
        ));
        xml.push_str("  </entry>\n");
    }
    xml.push_str("</feed>\n");

    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/atom+xml; charset=utf-8"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            ),
        ],
        xml,
    )
        .into_response()
}

#[derive(Template)]
#[template(path = "not_found.html")]
struct NotFoundTemplate {
    nav: NavContext,
}

pub async fn not_found_fallback(OptionalUser(user): OptionalUser, uri: Uri) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "ok": false,
                "error": {
                    "code": "not_found",
                    "message": "Эндпоинт не найден"
                }
            })),
        )
            .into_response();
    }
    (
        StatusCode::NOT_FOUND,
        HtmlTemplate(NotFoundTemplate {
            nav: NavContext::new("", user.as_ref()),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_state(public_base_url: &str) -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        AppState {
            pool,
            media_dir: std::path::PathBuf::from("."),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: public_base_url.to_string(),
            rate_limiter: crate::auth::AuthRateLimiter::default(),
            banner: std::sync::Arc::default(),
            forum_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            forum_threaded_replies: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            teams_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    async fn body_string(res: Response) -> String {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .expect("read body");
        String::from_utf8(bytes.to_vec()).expect("utf-8 body")
    }

    #[tokio::test]
    async fn xml_escape_and_atom_feed_escape_special_chars_and_respect_base_url() {
        assert_eq!(
            xml_escape(r#"A & B <C> "D" 'E'"#),
            "A &amp; B &lt;C&gt; &quot;D&quot; &apos;E&apos;"
        );

        let mut state = test_state("").await;
        sqlx::query(
            "INSERT INTO series (id, slug, title) VALUES (1, 'sp', 'Том & Джерри <Special>')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chapters (id, series_id, number, title, status, created_at)
             VALUES (10, 1, 1, 'Глава \"1\" & финал', 'published', '2026-12-20T05:00:00Z'),
                    (11, 1, 2, 'Секрет <draft>', 'draft', '2026-12-20T06:00:00Z')",
        )
        .execute(&state.pool)
        .await
        .unwrap();

        let res = atom_feed(State(state.clone())).await;
        assert_eq!(res.status(), StatusCode::OK);
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("application/atom+xml"));
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=300")
        );

        let body = body_string(res).await;
        assert!(body.contains(
            "Том &amp; Джерри &lt;Special&gt; — Глава 1: Глава &quot;1&quot; &amp; финал"
        ));
        assert!(body.contains("<id>urn:mrv:chapter:10</id>"));
        assert!(body.contains("href=\"/read/10\""));
        assert!(!body.contains("Секрет"));

        state.public_base_url = "https://manga.example.com".to_string();
        let abs_body = body_string(atom_feed(State(state)).await).await;
        assert!(abs_body.contains("<id>https://manga.example.com/read/10</id>"));
        assert!(abs_body.contains("href=\"https://manga.example.com/read/10\""));
    }

    #[tokio::test]
    async fn robots_txt_returns_200_and_disallows_service_paths() {
        let res = robots_txt().await;
        assert_eq!(res.status(), StatusCode::OK);
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("text/plain"));
        let body = body_string(res).await;
        assert!(body.contains("Allow: /"));
        assert!(body.contains("Disallow: /admin"));
        assert!(body.contains("Disallow: /mod"));
        assert!(body.contains("Disallow: /account"));
        assert!(body.contains("Disallow: /api/"));
    }

    #[tokio::test]
    async fn fallback_404_returns_html_for_pages_and_json_for_api() {
        let html_res =
            not_found_fallback(OptionalUser(None), Uri::from_static("/no-such-page")).await;
        assert_eq!(html_res.status(), StatusCode::NOT_FOUND);
        let html_ct = html_res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(html_ct.starts_with("text/html"));
        let html_body = body_string(html_res).await;
        assert!(html_body.contains("Страница не найдена"));
        assert!(html_body.contains("В каталог"));

        let api_res = not_found_fallback(
            OptionalUser(None),
            Uri::from_static("/api/no-such-endpoint"),
        )
        .await;
        assert_eq!(api_res.status(), StatusCode::NOT_FOUND);
        let api_ct = api_res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(api_ct.starts_with("application/json"));
        let api_json: serde_json::Value =
            serde_json::from_str(&body_string(api_res).await).expect("valid json 404");
        assert_eq!(api_json["ok"], false);
        assert_eq!(api_json["error"]["code"], "not_found");
    }

    #[tokio::test]
    async fn catalog_sort_and_library_status_work() {
        let state = test_state("").await;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role) VALUES (1, 'reader', 'x', 'user')",
        )
        .execute(&state.pool)
        .await
        .expect("insert user");
        sqlx::query(
            "INSERT INTO series (id, slug, title, year, status, format, reading_direction, author, updated_at)
             VALUES
               (1, 'beta', 'Бета', 2020, 'ongoing', 'manga', 'rtl', 'Автор Б', '2026-01-01T00:00:00Z'),
               (2, 'alpha', 'Альфа', 2025, 'completed', 'manhwa', 'ltr', 'Автор А', '2026-01-02T00:00:00Z')",
        )
        .execute(&state.pool)
        .await
        .expect("insert series");
        sqlx::query(
            "INSERT INTO chapters (id, series_id, number, label, status)
             VALUES (10, 1, 1.0, '', 'published'), (11, 1, 2.0, 'Экстра', 'published'), (12, 2, 1.0, '', 'published')",
        )
        .execute(&state.pool)
        .await
        .expect("insert chapters");
        sqlx::query(
            "INSERT INTO library_entries (user_id, series_id, status) VALUES (1, 1, 'reading')",
        )
        .execute(&state.pool)
        .await
        .expect("insert library");

        let viewer = AuthUser {
            id: 1,
            username: "reader".to_string(),
            display_name: String::new(),
            bio: String::new(),
            role: "user".to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: "csrf".to_string(),
            unread_notifications: 0,
        };
        let res = catalog(
            State(state.clone()),
            OptionalUser(Some(viewer)),
            Query(CatalogQuery {
                sort: "chapters".to_string(),
                view: "list".to_string(),
                ..CatalogQuery::default()
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_string(res).await;
        let idx_beta = html.find("href=\"/manga/beta\"").expect("beta link");
        let idx_alpha = html.find("href=\"/manga/alpha\"").expect("alpha link");
        assert!(idx_beta < idx_alpha);
        assert!(html.contains("Читаю"));
        assert!(html.contains("Экстра"));
        assert!(html.contains("data-catalog-view=\"list\""));

        let res_newest = catalog(
            State(state),
            OptionalUser(None),
            Query(CatalogQuery {
                sort: "newest".to_string(),
                ..CatalogQuery::default()
            }),
        )
        .await;
        let html_newest = body_string(res_newest).await;
        let idx_alpha_n = html_newest.find("href=\"/manga/alpha\"").expect("alpha");
        let idx_beta_n = html_newest.find("href=\"/manga/beta\"").expect("beta");
        assert!(idx_alpha_n < idx_beta_n);
    }

    #[tokio::test]
    async fn catalog_series_chapters_hides_drafts_and_includes_progress() {
        let state = test_state("").await;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role) VALUES (1, 'reader', 'x', 'user')",
        )
        .execute(&state.pool)
        .await
        .expect("insert user");
        sqlx::query("INSERT INTO series (id, slug, title) VALUES (1, 'test-manga', 'Тест')")
            .execute(&state.pool)
            .await
            .expect("insert series");
        sqlx::query(
            "INSERT INTO chapters (id, series_id, number, label, title, status, created_at)
             VALUES
               (1, 1, 1.0, '', 'Начало', 'published', '2026-01-01T10:00:00Z'),
               (2, 1, 2.0, '', 'Секрет', 'draft', '2026-01-02T10:00:00Z'),
               (3, 1, 3.0, 'Бонус', 'Финал', 'published', '2026-01-03T10:00:00Z')",
        )
        .execute(&state.pool)
        .await
        .expect("insert chapters");
        sqlx::query(
            "INSERT INTO chapter_pages (chapter_id, page_index, file_path)
             VALUES (1, 0, 'a.webp'), (1, 1, 'b.webp'), (3, 0, 'c.webp')",
        )
        .execute(&state.pool)
        .await
        .expect("insert pages");
        sqlx::query(
            "INSERT INTO reading_progress (user_id, chapter_id, page, is_read)
             VALUES (1, 1, 1, 0), (1, 3, 1, 1)",
        )
        .execute(&state.pool)
        .await
        .expect("insert progress");

        let viewer = AuthUser {
            id: 1,
            username: "reader".to_string(),
            display_name: String::new(),
            bio: String::new(),
            role: "user".to_string(),
            avatar_url: String::new(),
            muted_until: None,
            banned_at: None,
            approved_at: Some("2026-01-01T00:00:00Z".to_string()),
            csrf_token: "csrf".to_string(),
            unread_notifications: 0,
        };
        let res = catalog_series_chapters(
            State(state.clone()),
            OptionalUser(Some(viewer)),
            Path("test-manga".to_string()),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let json: serde_json::Value =
            serde_json::from_str(&body_string(res).await).expect("valid json");
        let chs = json["chapters"].as_array().expect("chapters array");
        assert_eq!(chs.len(), 2);
        assert_eq!(chs[0]["label"], "Бонус");
        assert_eq!(chs[0]["isRead"], true);
        assert_eq!(chs[0]["pageCount"], 1);
        assert_eq!(chs[1]["label"], "Глава 1");
        assert_eq!(chs[1]["readPage"], 1);
        assert_eq!(chs[1]["pageCount"], 2);

        let missing =
            catalog_series_chapters(State(state), OptionalUser(None), Path("nope".to_string()))
                .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn series_detail_switches_between_branches_when_enabled() {
        let state = test_state("").await;
        sqlx::query("INSERT INTO series (id, slug, title) VALUES (1, 'branch-s', 'Ветки')")
            .execute(&state.pool)
            .await
            .expect("series");
        sqlx::query(
            "INSERT INTO teams (id, slug, name) VALUES (1, 'alpha-t', 'Альфа'), (2, 'beta-t', 'Бета')",
        )
        .execute(&state.pool)
        .await
        .expect("teams");
        sqlx::query(
            "INSERT INTO chapters (id, series_id, team_id, number, label, status)
             VALUES
               (10, 1, 1, 1.0, 'A-1', 'published'),
               (20, 1, 2, 1.0, 'B-1', 'published'),
               (21, 1, 2, 2.0, 'B-2', 'published')",
        )
        .execute(&state.pool)
        .await
        .expect("chapters");

        // Off by default -> all chapters shown flat.
        let off = series_detail(
            State(state.clone()),
            OptionalUser(None),
            Path("branch-s".to_string()),
            Query(DetailQuery::default()),
        )
        .await;
        let off_html = body_string(off).await;
        assert!(off_html.contains("A-1") && off_html.contains("B-2"));
        assert!(!off_html.contains("Ветки перевода (2)"));

        // Enable branches -> picker shown first, no mixed chapters.
        sqlx::query(
            "INSERT OR REPLACE INTO site_settings (key, value) VALUES ('translation_branches_enabled', '1')",
        )
        .execute(&state.pool)
        .await
        .expect("enable");
        let picker = series_detail(
            State(state.clone()),
            OptionalUser(None),
            Path("branch-s".to_string()),
            Query(DetailQuery::default()),
        )
        .await;
        let picker_html = body_string(picker).await;
        assert!(picker_html.contains("Ветки перевода (2)"));
        assert!(picker_html.contains("href=\"/manga/branch-s?team=alpha-t\""));
        assert!(picker_html.contains("href=\"/manga/branch-s?team=beta-t\""));
        assert!(!picker_html.contains("href=\"/read/10\""));

        // Selecting a branch shows strictly its chapters.
        let branch_a = series_detail(
            State(state),
            OptionalUser(None),
            Path("branch-s".to_string()),
            Query(DetailQuery {
                team: "alpha-t".to_string(),
                ..DetailQuery::default()
            }),
        )
        .await;
        let branch_a_html = body_string(branch_a).await;
        assert!(branch_a_html.contains("Ветка: Альфа (1)"));
        assert!(branch_a_html.contains("href=\"/read/10\""));
        assert!(!branch_a_html.contains("href=\"/read/20\""));
    }
}
