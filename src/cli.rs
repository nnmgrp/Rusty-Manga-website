use std::fs;
use std::path::Path;

use sqlx::SqlitePool;

use crate::media::{self, RawUploadFile};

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
