use std::fs;

use askama::Template;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;

use crate::auth::{verify_csrf_token, AuthUser, NavContext, OptionalUser};
use crate::media::{self, RawUploadFile};
use crate::models::{ChapterRow, SeriesRow};
use crate::routes::{AppState, HtmlTemplate};

#[derive(Deserialize)]
pub struct AdminCsrfForm {
    #[serde(default)]
    pub _csrf: String,
}

fn require_admin(user: &Option<AuthUser>) -> Result<&AuthUser, Response> {
    match user.as_ref() {
        None => Err(Redirect::to("/login?next=/admin").into_response()),
        Some(u) if u.is_admin() => Ok(u),
        Some(_) => Err((StatusCode::FORBIDDEN, "Доступ только для администратора").into_response()),
    }
}

fn forbidden_csrf() -> Response {
    (
        StatusCode::FORBIDDEN,
        "Неверный CSRF-токен — обновите страницу",
    )
        .into_response()
}

#[derive(Deserialize, Default)]
pub struct AdminQuery {
    #[serde(default)]
    pub ok: String,
    #[serde(default)]
    pub err: String,
}

#[allow(dead_code)]
pub struct AdminChapterView {
    pub id: i64,
    pub label: String,
    pub title: String,
    pub status: String,
    pub is_draft: bool,
    pub page_count: i64,
}

#[allow(dead_code)]
pub struct AdminSeriesView {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub format_label: &'static str,
    pub reading_direction: String,
    pub finished: bool,
    pub chapters: Vec<AdminChapterView>,
}

#[derive(Template)]
#[template(path = "admin.html")]
struct AdminTemplate {
    nav: NavContext,
    notice_ok: String,
    notice_err: String,
    series: Vec<AdminSeriesView>,
}

pub async fn admin_page(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Query(q): Query<AdminQuery>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let series_rows =
        sqlx::query_as::<_, SeriesRow>("SELECT * FROM series ORDER BY updated_at DESC, id DESC")
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();

    let chapter_rows = sqlx::query_as::<_, ChapterRow>(
        "SELECT c.id, c.series_id, c.number, c.label, c.title, c.translator, c.status, c.created_at,
                (SELECT COUNT(*) FROM chapter_pages p WHERE p.chapter_id = c.id) AS page_count,
                '' AS first_page_path
         FROM chapters c
         ORDER BY c.number DESC, c.id DESC",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let mut series_views = Vec::with_capacity(series_rows.len());
    for s in series_rows {
        let chs = chapter_rows
            .iter()
            .filter(|c| c.series_id == s.id)
            .map(|c| AdminChapterView {
                id: c.id,
                label: c.display_label(),
                title: c.title.clone(),
                status: c.status.clone(),
                is_draft: c.is_draft(),
                page_count: c.page_count,
            })
            .collect();
        let format_label = s.format_label();
        series_views.push(AdminSeriesView {
            id: s.id,
            slug: s.slug,
            title: s.title,
            format_label,
            reading_direction: s.reading_direction,
            finished: s.finished,
            chapters: chs,
        });
    }

    let notice_ok = match q.ok.as_str() {
        "series" => "Тайтл создан.".to_string(),
        "chapter" => "Глава загружена и сохранена.".to_string(),
        "status" => "Статус обновлён.".to_string(),
        "deleted" => "Удалено.".to_string(),
        _ => String::new(),
    };

    HtmlTemplate(AdminTemplate {
        nav: NavContext::new("admin", Some(&admin)),
        notice_ok,
        notice_err: q.err,
        series: series_views,
    })
    .into_response()
}

pub async fn create_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    mut multipart: Multipart,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let mut csrf_token = String::new();
    let mut title = String::new();
    let mut slug_input = String::new();
    let mut alt_titles = String::new();
    let mut description = String::new();
    let mut year_str = String::new();
    let mut country = "Япония".to_string();
    let mut status = "ongoing".to_string();
    let mut format = "manga".to_string();
    let mut reading_direction = String::new();
    let mut default_mode = String::new();
    let mut age_rating = String::new();
    let mut author = String::new();
    let mut genres_raw = String::new();
    let mut cover_file: Option<RawUploadFile> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "cover" {
            let filename = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() && !filename.is_empty() {
                    cover_file = Some(RawUploadFile {
                        name: filename,
                        bytes: bytes.to_vec(),
                    });
                }
            }
            continue;
        }
        let val = field.text().await.unwrap_or_default();
        match name.as_str() {
            "title" => title = val.trim().to_string(),
            "slug" => slug_input = val.trim().to_string(),
            "alt_titles" => alt_titles = val.trim().to_string(),
            "description" => description = val.trim().to_string(),
            "year" => year_str = val.trim().to_string(),
            "country" if !val.trim().is_empty() => country = val.trim().to_string(),
            "status" => status = val.trim().to_string(),
            "format" => format = val.trim().to_string(),
            "reading_direction" => reading_direction = val.trim().to_string(),
            "default_mode" => default_mode = val.trim().to_string(),
            "age_rating" => age_rating = val.trim().to_string(),
            "author" => author = val.trim().to_string(),
            "genres" => genres_raw = val,
            "_csrf" => csrf_token = val.trim().to_string(),
            _ => {}
        }
    }

    if !verify_csrf_token(&admin, &csrf_token) {
        return forbidden_csrf();
    }

    if title.is_empty() {
        return redirect_err("Укажите название тайтла");
    }

    let clean_status = match status.as_str() {
        "completed" | "hiatus" => status,
        _ => "ongoing".to_string(),
    };
    let clean_format = match format.as_str() {
        "manhwa" | "comic" => format,
        _ => "manga".to_string(),
    };
    let clean_dir = match reading_direction.as_str() {
        "ltr" => "ltr",
        "rtl" => "rtl",
        _ => {
            if clean_format == "manga" {
                "rtl"
            } else {
                "ltr"
            }
        }
    };
    let clean_mode = match default_mode.as_str() {
        "single" | "feed" | "double" => default_mode.as_str(),
        _ => {
            if clean_format == "manhwa" {
                "feed"
            } else {
                "single"
            }
        }
    };

    let base_slug = if slug_input.is_empty() {
        media::slugify(&title)
    } else {
        media::slugify(&slug_input)
    };
    let slug = unique_slug(&state.pool, &base_slug).await;
    let year: Option<i64> = year_str.parse().ok();
    let genres: Vec<String> = genres_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let genres_json = serde_json::to_string(&genres).unwrap_or_else(|_| "[]".to_string());

    let cover_path = match cover_file {
        Some(f) => match media::save_series_cover(&state.media_dir, &slug, &f.name, &f.bytes) {
            Ok(rel) => rel,
            Err(err) => return redirect_err(&err),
        },
        None => String::new(),
    };

    let finished = clean_status == "completed";
    let res = sqlx::query(
        "INSERT INTO series
            (slug, title, alt_titles, description, year, country, status, format,
             reading_direction, default_mode, age_rating, author, genres_json, cover_path, finished)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&slug)
    .bind(&title)
    .bind(&alt_titles)
    .bind(&description)
    .bind(year)
    .bind(&country)
    .bind(&clean_status)
    .bind(&clean_format)
    .bind(clean_dir)
    .bind(clean_mode)
    .bind(&age_rating)
    .bind(&author)
    .bind(&genres_json)
    .bind(&cover_path)
    .bind(finished)
    .execute(&state.pool)
    .await;

    match res {
        Ok(_) => Redirect::to("/admin?ok=series").into_response(),
        Err(err) => redirect_err(&format!("Ошибка сохранения тайтла: {err}")),
    }
}

pub async fn upload_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    mut multipart: Multipart,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u.clone(),
        Err(resp) => return resp,
    };
    let mut csrf_token = String::new();
    let mut series_id_str = String::new();
    let mut number_str = String::new();
    let mut label = String::new();
    let mut title = String::new();
    let mut translator = String::new();
    let mut status = "published".to_string();
    let mut archive_bytes: Option<Vec<u8>> = None;
    let mut raw_images: Vec<RawUploadFile> = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "archive" => {
                if let Ok(bytes) = field.bytes().await {
                    if !bytes.is_empty() {
                        archive_bytes = Some(bytes.to_vec());
                    }
                }
            }
            "images" => {
                let filename = field.file_name().unwrap_or("").to_string();
                if let Ok(bytes) = field.bytes().await {
                    if !bytes.is_empty() && !filename.is_empty() {
                        raw_images.push(RawUploadFile {
                            name: filename,
                            bytes: bytes.to_vec(),
                        });
                    }
                }
            }
            "series_id" => series_id_str = field.text().await.unwrap_or_default(),
            "number" => number_str = field.text().await.unwrap_or_default(),
            "label" => label = field.text().await.unwrap_or_default(),
            "title" => title = field.text().await.unwrap_or_default(),
            "translator" => translator = field.text().await.unwrap_or_default(),
            "status" => status = field.text().await.unwrap_or_default(),
            "_csrf" => csrf_token = field.text().await.unwrap_or_default().trim().to_string(),
            _ => {}
        }
    }

    if !verify_csrf_token(&admin, &csrf_token) {
        return forbidden_csrf();
    }

    let Ok(series_id) = series_id_str.trim().parse::<i64>() else {
        return redirect_err("Выберите тайтл");
    };
    let Ok(number) = number_str.trim().replace(',', ".").parse::<f64>() else {
        return redirect_err("Укажите корректный номер главы (например, 1 или 12.5)");
    };

    let pages = if let Some(zip_bytes) = archive_bytes {
        match media::extract_archive_images(&zip_bytes) {
            Ok(list) => list,
            Err(err) => return redirect_err(&err),
        }
    } else {
        match media::prepare_uploaded_images(raw_images) {
            Ok(list) => list,
            Err(err) => return redirect_err(&err),
        }
    };

    match media::create_chapter_with_pages(
        &state.pool,
        &state.media_dir,
        series_id,
        number,
        &label,
        &title,
        &translator,
        &status,
        pages,
    )
    .await
    {
        Ok(_) => Redirect::to("/admin?ok=chapter").into_response(),
        Err(err) => redirect_err(&err),
    }
}

pub async fn toggle_chapter_status(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let res = sqlx::query(
        "UPDATE chapters
         SET status = CASE WHEN status = 'published' THEN 'draft' ELSE 'published' END,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(chapter_id)
    .execute(&state.pool)
    .await;

    match res {
        Ok(_) => Redirect::to("/admin?ok=status").into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

pub async fn delete_chapter(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(chapter_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let series_id: Option<i64> = sqlx::query_scalar("SELECT series_id FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();

    let _ = sqlx::query("DELETE FROM chapters WHERE id = ?")
        .bind(chapter_id)
        .execute(&state.pool)
        .await;

    if let Some(sid) = series_id {
        let dir = state
            .media_dir
            .join(format!("series/{sid}/ch-{chapter_id}"));
        let _ = fs::remove_dir_all(dir);
    }

    Redirect::to("/admin?ok=deleted").into_response()
}

pub async fn delete_series(
    State(state): State<AppState>,
    OptionalUser(user): OptionalUser,
    Path(series_id): Path<i64>,
    Form(form): Form<AdminCsrfForm>,
) -> Response {
    let admin = match require_admin(&user) {
        Ok(u) => u,
        Err(resp) => return resp,
    };
    if !verify_csrf_token(admin, &form._csrf) {
        return forbidden_csrf();
    }
    let cover: Option<String> = sqlx::query_scalar("SELECT cover_path FROM series WHERE id = ?")
        .bind(series_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();

    let _ = sqlx::query("DELETE FROM series WHERE id = ?")
        .bind(series_id)
        .execute(&state.pool)
        .await;

    let _ = fs::remove_dir_all(state.media_dir.join(format!("series/{series_id}")));
    if let Some(rel) = cover.filter(|s| !s.is_empty()) {
        let _ = fs::remove_file(state.media_dir.join(rel));
    }

    Redirect::to("/admin?ok=deleted").into_response()
}

async fn unique_slug(pool: &sqlx::SqlitePool, base: &str) -> String {
    let mut candidate = base.to_string();
    let mut suffix = 2u32;
    loop {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM series WHERE slug = ?")
            .bind(&candidate)
            .fetch_one(pool)
            .await
            .unwrap_or(0);
        if exists == 0 {
            return candidate;
        }
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
}

fn redirect_err(msg: &str) -> Response {
    let mut encoded = String::with_capacity(msg.len() * 2);
    for b in msg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    Redirect::to(&format!("/admin?err={encoded}")).into_response()
}
