use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sqlx::SqlitePool;

use crate::media::{self, RawUploadFile};
use crate::thumbs;

pub async fn run_import(
    pool: &SqlitePool,
    media_dir: &Path,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 3 {
        eprintln!(
            "Использование:\n  cargo run -- import <series-slug> <номер-главы> <папка-со-страницами> [название]"
        );
        std::process::exit(2);
    }
    let slug = &args[0];
    let number: f64 = args[1]
        .replace(',', ".")
        .parse()
        .map_err(|_| format!("Некорректный номер главы: {}", args[1]))?;
    let folder = Path::new(&args[2]);
    let title = args.get(3).map(String::as_str).unwrap_or("");

    let series_id: Option<i64> = sqlx::query_scalar("SELECT id FROM series WHERE slug = ?")
        .bind(slug)
        .fetch_optional(pool)
        .await?;
    let Some(series_id) = series_id else {
        return Err(
            format!("Серия со slug '{slug}' не найдена. Сначала создайте её в /admin.").into(),
        );
    };

    let mut raw_files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if media::allowed_image_ext(&name).is_none() {
            continue;
        }
        let bytes = fs::read(&path)?;
        raw_files.push(RawUploadFile { name, bytes });
    }
    let pages = media::prepare_uploaded_images(raw_files)?;
    let count = pages.len();
    let chapter_id = media::create_chapter_with_pages(
        pool,
        media_dir,
        series_id,
        number,
        "",
        title,
        "",
        "published",
        pages,
        media::CompressionPreset::Standard,
    )
    .await?;

    println!(
        "Импортирована глава #{chapter_id} (номер {number}, страниц: {count}) → /read/{chapter_id}"
    );
    Ok(())
}

pub async fn run_set_role(
    pool: &SqlitePool,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 2 {
        eprintln!("Использование:\n  cargo run -- set-role <username> <user|mod|admin>");
        std::process::exit(2);
    }
    let username = args[0].trim();
    let role = args[1].trim();
    if !matches!(role, "user" | "mod" | "admin") {
        return Err(format!("Неизвестная роль '{role}'. Допустимо: user, mod, admin").into());
    }
    let res = sqlx::query("UPDATE users SET role = ? WHERE LOWER(username) = LOWER(?)")
        .bind(role)
        .bind(username)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(format!("Пользователь '{username}' не найден").into());
    }
    println!("Пользователю '{username}' назначена роль '{role}'.");
    Ok(())
}

pub async fn run_reset_password(
    pool: &SqlitePool,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    if args.is_empty() {
        eprintln!("Использование:\n  cargo run -- reset-password <username> [new_password]");
        std::process::exit(2);
    }
    let username = args[0].trim();
    let generated = args.len() < 2;
    let new_password = if generated {
        crate::auth::random_hex(8)
    } else {
        args[1].clone()
    };
    let pw_len = new_password.chars().count();
    if !(6..=128).contains(&pw_len) {
        return Err("Пароль должен быть от 6 до 128 символов".into());
    }
    let user_id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM users WHERE LOWER(username) = LOWER(?)")
            .bind(username)
            .fetch_optional(pool)
            .await?;
    let Some(user_id) = user_id else {
        return Err(format!("Пользователь '{username}' не найден").into());
    };
    let hash = crate::auth::hash_password(&new_password)?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(&hash)
        .bind(user_id)
        .execute(pool)
        .await?;
    let revoked = sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?
        .rows_affected();
    println!("Пароль пользователя '{username}' обновлён. Сброшено сессий: {revoked}.");
    if generated {
        println!("Временный пароль: {new_password}");
    }
    Ok(())
}

pub async fn run_rebuild_thumbs(
    pool: &SqlitePool,
    media_dir: &Path,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut force = false;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            other => {
                eprintln!(
                    "Неизвестный аргумент '{other}'. Использование:\n  cargo run -- rebuild-thumbs [--force]"
                );
                std::process::exit(2);
            }
        }
    }

    let covers: Vec<String> = sqlx::query_scalar(
        "SELECT cover_path FROM series WHERE TRIM(cover_path) != '' ORDER BY id ASC",
    )
    .fetch_all(pool)
    .await?;

    let media_dir = media_dir.to_path_buf();
    let summary = tokio::task::spawn_blocking(move || {
        thumbs::rebuild_thumbs_for_covers(&media_dir, &covers, force)
    })
    .await?;

    println!(
        "Миниатюры обложек: пересобрано {}, пропущено {}, ошибок {}.",
        summary.rebuilt, summary.skipped, summary.errors
    );
    println!(
        "Размер: оригиналы {} → миниатюры {} (экономия {}).",
        thumbs::format_bytes_human(i128::from(summary.orig_bytes)),
        thumbs::format_bytes_human(i128::from(summary.thumb_bytes)),
        thumbs::format_bytes_human(summary.saved_bytes()),
    );
    Ok(())
}

/// Выполняет консистентный горячий бэкап SQLite (в т.ч. поверх живой WAL-БД) через `VACUUM INTO`.
pub async fn backup_database(
    pool: &SqlitePool,
    output_path: &Path,
) -> Result<u64, Box<dyn std::error::Error>> {
    if output_path.exists() {
        return Err(format!(
            "Файл бэкапа '{}' уже существует — перезапись запрещена",
            output_path.display()
        )
        .into());
    }
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let dest = output_path
        .to_str()
        .ok_or("Путь бэкапа должен быть валидной UTF-8 строкой")?;
    sqlx::query("VACUUM INTO ?")
        .bind(dest)
        .execute(pool)
        .await?;
    Ok(fs::metadata(output_path)?.len())
}

pub async fn run_backup(
    pool: &SqlitePool,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() > 1 {
        eprintln!("Использование:\n  cargo run -- backup [output_path]");
        std::process::exit(2);
    }
    let output_path = match args.first() {
        Some(raw) => PathBuf::from(raw),
        None => {
            let stamp: String = sqlx::query_scalar("SELECT strftime('%Y%m%d-%H%M%S', 'now')")
                .fetch_one(pool)
                .await?;
            PathBuf::from(format!("data/backups/site-{stamp}.db"))
        }
    };
    let size = backup_database(pool, &output_path).await?;
    println!(
        "Бэкап создан: {} ({})",
        output_path.display(),
        thumbs::format_bytes_human(i128::from(size))
    );
    Ok(())
}

const ACTIVE_TMP_MAX_AGE: Duration = Duration::from_secs(3600);
const CHECK_MEDIA_PRINT_LIMIT: usize = 50;

#[derive(Debug, Default)]
pub struct MediaCheckReport {
    pub missing: Vec<String>,
    pub orphans: Vec<(String, u64)>,
    pub orphan_bytes: u64,
    pub pruned_files: usize,
    pub pruned_bytes: u64,
    pub pruned_dirs: usize,
}

pub async fn check_media(
    pool: &SqlitePool,
    media_dir: &Path,
    prune: bool,
) -> Result<MediaCheckReport, Box<dyn std::error::Error>> {
    let covers: Vec<String> =
        sqlx::query_scalar("SELECT cover_path FROM series WHERE TRIM(cover_path) != ''")
            .fetch_all(pool)
            .await?;
    let pages: Vec<String> =
        sqlx::query_scalar("SELECT file_path FROM chapter_pages WHERE TRIM(file_path) != ''")
            .fetch_all(pool)
            .await?;
    let avatars: Vec<String> =
        sqlx::query_scalar("SELECT avatar_url FROM users WHERE TRIM(avatar_url) != ''")
            .fetch_all(pool)
            .await?;
    let forum_topic_imgs: Vec<String> =
        sqlx::query_scalar("SELECT image_path FROM forum_topics WHERE TRIM(image_path) != ''")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
    let forum_post_imgs: Vec<String> =
        sqlx::query_scalar("SELECT image_path FROM forum_posts WHERE TRIM(image_path) != ''")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
    let forum_bodies: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM forum_topics WHERE deleted = 0 AND body LIKE '%/media/forum/%'
         UNION ALL
         SELECT body FROM forum_posts WHERE deleted = 0 AND body LIKE '%/media/forum/%'",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut forum_md_imgs: Vec<String> = Vec::new();
    for b in forum_bodies {
        for url in crate::markdown::extract_forum_image_urls(&b) {
            if let Some(rel) = url.strip_prefix("/media/") {
                forum_md_imgs.push(rel.to_string());
            }
        }
    }
    let forum_pending_recent: Vec<String> = sqlx::query_scalar(
        "SELECT rel_path FROM forum_uploads
         WHERE attached = 0 AND created_at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-24 hours')",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let team_avatars: Vec<String> =
        sqlx::query_scalar("SELECT avatar_url FROM teams WHERE TRIM(avatar_url) != ''")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
    let team_banners: Vec<String> =
        sqlx::query_scalar("SELECT banner_url FROM teams WHERE TRIM(banner_url) != ''")
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let mut required = BTreeSet::new();
    let mut allowed = HashSet::new();
    let mut invalid_missing = BTreeSet::new();

    for raw in covers {
        match thumbs::safe_media_rel(&raw) {
            Some(rel) => {
                if let Some(thumb_rel) = thumbs::thumb_rel_path(&rel) {
                    allowed.insert(thumb_rel);
                }
                allowed.insert(rel.clone());
                required.insert(rel);
            }
            None => {
                invalid_missing.insert(raw);
            }
        }
    }
    for raw in pages
        .into_iter()
        .chain(forum_topic_imgs)
        .chain(forum_post_imgs)
        .chain(forum_md_imgs)
        .chain(forum_pending_recent)
    {
        match thumbs::safe_media_rel(&raw) {
            Some(rel) => {
                allowed.insert(rel.clone());
                required.insert(rel);
            }
            None => {
                invalid_missing.insert(raw);
            }
        }
    }
    for raw in avatars.into_iter().chain(team_avatars).chain(team_banners) {
        if let Some(local) = raw.trim().strip_prefix("/media/") {
            let clean = local.split('?').next().unwrap_or(local);
            match thumbs::safe_media_rel(clean) {
                Some(rel) => {
                    allowed.insert(rel.clone());
                    required.insert(rel);
                }
                None => {
                    invalid_missing.insert(raw);
                }
            }
        }
    }

    let media_dir = media_dir.to_path_buf();
    let report = tokio::task::spawn_blocking(move || {
        let mut report = MediaCheckReport::default();
        for bad in invalid_missing {
            report.missing.push(bad);
        }
        for rel in required {
            if !media_dir.join(&rel).is_file() {
                report.missing.push(rel);
            }
        }

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        collect_media_entries(&media_dir, &media_dir, &mut dirs, &mut files);

        let now = SystemTime::now();
        for (rel, len, modified) in files {
            if allowed.contains(&rel) {
                continue;
            }
            if is_active_tmp(&rel, modified, now) {
                continue;
            }
            report.orphan_bytes = report.orphan_bytes.saturating_add(len);
            report.orphans.push((rel, len));
        }
        report.orphans.sort_by(|a, b| a.0.cmp(&b.0));

        if prune {
            for (rel, len) in &report.orphans {
                if fs::remove_file(media_dir.join(rel)).is_ok() {
                    report.pruned_files += 1;
                    report.pruned_bytes = report.pruned_bytes.saturating_add(*len);
                }
            }
            // Удаляем только опустевшие подпапки, не трогая сам корень media_dir.
            dirs.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| b.cmp(a)));
            for dir_rel in dirs {
                if fs::remove_dir(media_dir.join(dir_rel)).is_ok() {
                    report.pruned_dirs += 1;
                }
            }
        }

        report
    })
    .await?;

    Ok(report)
}

fn collect_media_entries(
    root: &Path,
    current: &Path,
    dirs: &mut Vec<String>,
    files: &mut Vec<(String, u64, Option<SystemTime>)>,
) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(rel_path) = path.strip_prefix(root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        if meta.is_dir() {
            dirs.push(rel);
            collect_media_entries(root, &path, dirs, files);
        } else if meta.is_file() {
            files.push((rel, meta.len(), meta.modified().ok()));
        }
    }
}

fn is_active_tmp(rel: &str, modified: Option<SystemTime>, now: SystemTime) -> bool {
    if !rel.ends_with(".tmp") {
        return false;
    }
    let Some(mtime) = modified else {
        return false;
    };
    now.duration_since(mtime)
        .map(|age| age < ACTIVE_TMP_MAX_AGE)
        .unwrap_or(true)
}

pub async fn run_check_media(
    pool: &SqlitePool,
    media_dir: &Path,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut prune = false;
    for arg in args {
        match arg.as_str() {
            "--prune" => prune = true,
            other => {
                eprintln!(
                    "Неизвестный аргумент '{other}'. Использование:\n  cargo run -- check-media [--prune]"
                );
                std::process::exit(2);
            }
        }
    }

    let report = check_media(pool, media_dir, prune).await?;

    println!(
        "Проверка медиа ({}): missing = {}, orphans = {} ({}).",
        media_dir.display(),
        report.missing.len(),
        report.orphans.len(),
        thumbs::format_bytes_human(i128::from(report.orphan_bytes)),
    );

    if !report.missing.is_empty() {
        println!("Отсутствуют на диске ({}):", report.missing.len());
        for rel in report.missing.iter().take(CHECK_MEDIA_PRINT_LIMIT) {
            println!("  - {rel}");
        }
        if report.missing.len() > CHECK_MEDIA_PRINT_LIMIT {
            println!(
                "  ... и ещё {}",
                report.missing.len() - CHECK_MEDIA_PRINT_LIMIT
            );
        }
    }

    if !report.orphans.is_empty() {
        println!(
            "Файлы без ссылок в БД ({}, {}):",
            report.orphans.len(),
            thumbs::format_bytes_human(i128::from(report.orphan_bytes))
        );
        for (rel, len) in report.orphans.iter().take(CHECK_MEDIA_PRINT_LIMIT) {
            println!(
                "  - {rel} ({})",
                thumbs::format_bytes_human(i128::from(*len))
            );
        }
        if report.orphans.len() > CHECK_MEDIA_PRINT_LIMIT {
            println!(
                "  ... и ещё {}",
                report.orphans.len() - CHECK_MEDIA_PRINT_LIMIT
            );
        }
        if !prune {
            println!("Режим только чтения: для удаления сирот запустите `cargo run -- check-media --prune`.");
        }
    }

    if prune {
        println!(
            "Удалено: файлов {}, пустых папок {}, освобождено {}.",
            report.pruned_files,
            report.pruned_dirs,
            thumbs::format_bytes_human(i128::from(report.pruned_bytes))
        );
    } else if report.missing.is_empty() && report.orphans.is_empty() {
        println!("Несоответствий не найдено.");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{
        SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
    };
    use std::str::FromStr;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn backup_creates_readable_sqlite_and_refuses_overwrite() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("mrv_backup_test_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src_db = dir.join("source.db");
        let backup_db = dir.join("backups").join("copy.db");

        let src_url = format!("sqlite://{}", src_db.to_string_lossy().replace('\\', "/"));
        let opts = SqliteConnectOptions::from_str(&src_url)
            .unwrap()
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(opts)
            .await
            .expect("open source wal db");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrate source");
        sqlx::query("INSERT INTO series (slug, title) VALUES ('demo', 'Демо')")
            .execute(&pool)
            .await
            .expect("insert series");

        let size = backup_database(&pool, &backup_db)
            .await
            .expect("create backup");
        assert!(size > 0);
        assert!(backup_db.is_file());

        // Повторный бэкап в тот же путь обязан отказать без перезаписи.
        let overwrite_err = backup_database(&pool, &backup_db)
            .await
            .expect_err("must refuse overwrite");
        assert!(overwrite_err.to_string().contains("уже существует"));

        let backup_url = format!(
            "sqlite://{}",
            backup_db.to_string_lossy().replace('\\', "/")
        );
        let check_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&backup_url)
            .await
            .expect("open backup db");
        let title: String = sqlx::query_scalar("SELECT title FROM series WHERE slug = 'demo'")
            .fetch_one(&check_pool)
            .await
            .expect("read backed up row");
        assert_eq!(title, "Демо");

        check_pool.close().await;
        pool.close().await;
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn check_media_finds_missing_orphans_and_prunes_safely() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "mrv_check_media_test_{}_{nanos}",
            std::process::id()
        ));
        let covers = dir.join("covers");
        let ch_dir = dir.join("series").join("1").join("ch-1");
        let orphan_dir = dir.join("series").join("99").join("ch-99");
        fs::create_dir_all(&covers).unwrap();
        fs::create_dir_all(&ch_dir).unwrap();
        fs::create_dir_all(&orphan_dir).unwrap();

        fs::write(covers.join("hero.png"), b"cover").unwrap();
        fs::write(covers.join("hero.thumb.jpg"), b"thumb").unwrap();
        fs::write(ch_dir.join("001.png"), b"page1").unwrap();
        fs::write(orphan_dir.join("old.png"), b"orphan-data").unwrap();
        fs::write(covers.join(".hero.thumb.jpg.1.tmp"), b"active-tmp").unwrap();

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrate");
        sqlx::query("INSERT INTO series (id, slug, title, cover_path) VALUES (1, 'hero', 'Hero', 'covers/hero.png')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chapters (id, series_id, number) VALUES (1, 1, 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO chapter_pages (chapter_id, page_index, file_path)
             VALUES (1, 1, 'series/1/ch-1/001.png'), (1, 2, 'series/1/ch-1/002.png')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Dry-run ничего не удаляет.
        let dry = check_media(&pool, &dir, false).await.expect("dry run");
        assert_eq!(dry.missing, vec!["series/1/ch-1/002.png".to_string()]);
        assert_eq!(
            dry.orphans,
            vec![("series/99/ch-99/old.png".to_string(), 11)]
        );
        assert_eq!(dry.orphan_bytes, 11);
        assert_eq!(dry.pruned_files, 0);
        assert!(orphan_dir.join("old.png").is_file());
        assert!(covers.join("hero.png").is_file());
        assert!(covers.join("hero.thumb.jpg").is_file());
        assert!(covers.join(".hero.thumb.jpg.1.tmp").is_file());

        // --prune удаляет только orphans и опустевшие подпапки, сохраняя корень, обложку, миниатюру и свежий .tmp.
        let pruned = check_media(&pool, &dir, true).await.expect("prune run");
        assert_eq!(pruned.pruned_files, 1);
        assert_eq!(pruned.pruned_bytes, 11);
        assert_eq!(pruned.pruned_dirs, 2);
        assert!(dir.is_dir());
        assert!(!orphan_dir.exists());
        assert!(!dir.join("series/99").exists());
        assert!(covers.join("hero.png").is_file());
        assert!(covers.join("hero.thumb.jpg").is_file());
        assert!(ch_dir.join("001.png").is_file());
        assert!(covers.join(".hero.thumb.jpg.1.tmp").is_file());

        pool.close().await;
        let _ = fs::remove_dir_all(&dir);
    }
}
