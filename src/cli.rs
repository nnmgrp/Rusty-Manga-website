use std::fs;
use std::path::{Path, PathBuf};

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
}
