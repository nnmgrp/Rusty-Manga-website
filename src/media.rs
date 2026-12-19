use std::cmp::Ordering;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use image::ImageReader;
use sqlx::SqlitePool;
use zip::ZipArchive;

pub struct RawUploadFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

pub struct SavedPage {
    pub page_index: i64,
    pub rel_path: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

pub fn allowed_image_ext(filename: &str) -> Option<&'static str> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => Some("jpg"),
        "png" => Some("png"),
        "webp" => Some("webp"),
        "gif" => Some("gif"),
        _ => None,
    }
}

pub fn probe_dimensions(bytes: &[u8]) -> Option<(i64, i64)> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some((w as i64, h as i64))
}

/// Натуральное сравнение строк: `2.jpg` идёт перед `10.jpg`, `01.png` перед `2.png`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.bytes().peekable();
    let mut bi = b.bytes().peekable();

    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut a_digits = Vec::new();
                while let Some(&d) = ai.peek() {
                    if !d.is_ascii_digit() {
                        break;
                    }
                    a_digits.push(d);
                    ai.next();
                }
                let mut b_digits = Vec::new();
                while let Some(&d) = bi.peek() {
                    if !d.is_ascii_digit() {
                        break;
                    }
                    b_digits.push(d);
                    bi.next();
                }
                let a_trim = trim_leading_zeros(&a_digits);
                let b_trim = trim_leading_zeros(&b_digits);
                let cmp = a_trim
                    .len()
                    .cmp(&b_trim.len())
                    .then_with(|| a_trim.cmp(b_trim))
                    .then_with(|| a_digits.len().cmp(&b_digits.len()));
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(ac), Some(bc)) => {
                let cmp = ac.to_ascii_lowercase().cmp(&bc.to_ascii_lowercase());
                if cmp != Ordering::Equal {
                    return cmp;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_non_zero = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[first_non_zero..]
}

pub fn extract_archive_images(archive_bytes: &[u8]) -> Result<Vec<RawUploadFile>, String> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes))
        .map_err(|e| format!("Не удалось открыть ZIP/CBZ архив: {e}"))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения файла #{i} из архива: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let is_junk = name
            .split(['/', '\\'])
            .any(|seg| seg.is_empty() || seg == "__MACOSX" || seg.starts_with('.'));
        if is_junk || allowed_image_ext(&name).is_none() {
            continue;
        }
        let mut bytes = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Ошибка распаковки {name}: {e}"))?;
        if !bytes.is_empty() {
            out.push(RawUploadFile { name, bytes });
        }
    }
    if out.is_empty() {
        return Err("В архиве не найдено изображений (jpg/png/webp/gif)".to_string());
    }
    out.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(out)
}

pub fn prepare_uploaded_images(
    mut files: Vec<RawUploadFile>,
) -> Result<Vec<RawUploadFile>, String> {
    files.retain(|f| !f.bytes.is_empty() && allowed_image_ext(&f.name).is_some());
    if files.is_empty() {
        return Err(
            "Не выбраны изображения поддерживаемых форматов (jpg/png/webp/gif)".to_string(),
        );
    }
    files.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(files)
}

/// Сохраняет обложку серии в `data/media/covers/{slug}.{ext}` и возвращает относительный путь.
pub fn save_series_cover(
    media_dir: &Path,
    slug: &str,
    filename: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let ext = allowed_image_ext(filename)
        .ok_or_else(|| "Обложка должна быть в формате jpg, png, webp или gif".to_string())?;
    let covers_dir = media_dir.join("covers");
    fs::create_dir_all(&covers_dir).map_err(|e| format!("Ошибка создания папки обложек: {e}"))?;
    let rel = format!("covers/{slug}.{ext}");
    let dest = media_dir.join(&rel);
    fs::write(&dest, bytes).map_err(|e| format!("Ошибка записи обложки: {e}"))?;
    Ok(rel)
}

/// Создаёт запись главы, сохраняет страницы на диск и фиксирует их размеры в `chapter_pages`.
pub async fn create_chapter_with_pages(
    pool: &SqlitePool,
    media_dir: &Path,
    series_id: i64,
    number: f64,
    label: &str,
    title: &str,
    translator: &str,
    status: &str,
    pages: Vec<RawUploadFile>,
) -> Result<i64, String> {
    if pages.is_empty() {
        return Err("Нет страниц для сохранения".to_string());
    }
    let clean_status = if status == "draft" {
        "draft"
    } else {
        "published"
    };

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Ошибка транзакции БД: {e}"))?;

    let chapter_id: i64 = sqlx::query_scalar(
        "INSERT INTO chapters (series_id, number, label, title, translator, status)
         VALUES (?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(series_id)
    .bind(number)
    .bind(label.trim())
    .bind(title.trim())
    .bind(translator.trim())
    .bind(clean_status)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Не удалось создать главу в БД: {e}"))?;

    let chapter_rel_dir = format!("series/{series_id}/ch-{chapter_id}");
    let chapter_abs_dir = media_dir.join(&chapter_rel_dir);
    if let Err(err) = fs::create_dir_all(&chapter_abs_dir) {
        let _ = tx.rollback().await;
        return Err(format!("Не удалось создать папку главы: {err}"));
    }

    let mut saved: Vec<SavedPage> = Vec::with_capacity(pages.len());
    for (idx, file) in pages.into_iter().enumerate() {
        let ext = allowed_image_ext(&file.name).unwrap_or("jpg");
        let page_index = (idx + 1) as i64;
        let filename = format!("{page_index:03}.{ext}");
        let rel_path = format!("{chapter_rel_dir}/{filename}");
        let abs_path = chapter_abs_dir.join(&filename);
        if let Err(err) = fs::write(&abs_path, &file.bytes) {
            let _ = fs::remove_dir_all(&chapter_abs_dir);
            let _ = tx.rollback().await;
            return Err(format!("Ошибка записи страницы {filename}: {err}"));
        }
        let (width, height) = probe_dimensions(&file.bytes)
            .map(|(w, h)| (Some(w), Some(h)))
            .unwrap_or((None, None));
        saved.push(SavedPage {
            page_index,
            rel_path,
            width,
            height,
        });
    }

    for p in saved {
        if let Err(err) = sqlx::query(
            "INSERT INTO chapter_pages (chapter_id, page_index, file_path, width, height)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(chapter_id)
        .bind(p.page_index)
        .bind(&p.rel_path)
        .bind(p.width)
        .bind(p.height)
        .execute(&mut *tx)
        .await
        {
            let _ = fs::remove_dir_all(&chapter_abs_dir);
            let _ = tx.rollback().await;
            return Err(format!("Ошибка сохранения страницы в БД: {err}"));
        }
    }

    let _ = sqlx::query(
        "UPDATE series SET updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
    )
    .bind(series_id)
    .execute(&mut *tx)
    .await;

    tx.commit()
        .await
        .map_err(|e| format!("Ошибка фиксации транзакции: {e}"))?;

    Ok(chapter_id)
}

/// Транслитерация и генерация URL-безопасного slug (поддерживает кириллицу).
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.trim().chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let mapped: Option<&str> = match lower {
            'a'..='z' | '0'..='9' => {
                out.push(lower);
                prev_dash = false;
                continue;
            }
            'а' => Some("a"),
            'б' => Some("b"),
            'в' => Some("v"),
            'г' => Some("g"),
            'д' => Some("d"),
            'е' | 'ё' => Some("e"),
            'ж' => Some("zh"),
            'з' => Some("z"),
            'и' => Some("i"),
            'й' => Some("y"),
            'к' => Some("k"),
            'л' => Some("l"),
            'м' => Some("m"),
            'н' => Some("n"),
            'о' => Some("o"),
            'п' => Some("p"),
            'р' => Some("r"),
            'с' => Some("s"),
            'т' => Some("t"),
            'у' => Some("u"),
            'ф' => Some("f"),
            'х' => Some("h"),
            'ц' => Some("ts"),
            'ч' => Some("ch"),
            'ш' => Some("sh"),
            'щ' => Some("sch"),
            'ы' => Some("y"),
            'э' => Some("e"),
            'ю' => Some("yu"),
            'я' => Some("ya"),
            'ъ' | 'ь' => Some(""),
            _ => None,
        };
        if let Some(s) = mapped {
            if !s.is_empty() {
                out.push_str(s);
                prev_dash = false;
            }
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "series".to_string()
    } else {
        trimmed
    }
}
