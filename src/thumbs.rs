use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageReader, Limits, Rgb, RgbImage};

pub const THUMB_MAX_WIDTH: u32 = 640;
pub const THUMB_MAX_HEIGHT: u32 = 1280;
pub const THUMB_JPEG_QUALITY: u8 = 82;
pub const MAX_DECODE_DIM: u32 = 16_384;
pub const MAX_DECODE_ALLOC_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SOURCE_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RebuildSummary {
    pub rebuilt: usize,
    pub skipped: usize,
    pub errors: usize,
    pub orig_bytes: u64,
    pub thumb_bytes: u64,
}

impl RebuildSummary {
    pub fn saved_bytes(&self) -> i128 {
        i128::from(self.orig_bytes) - i128::from(self.thumb_bytes)
    }
}

/// Проверяет относительный путь внутри `media_dir` и защищает от path traversal / схем.
pub fn safe_media_rel(raw: &str) -> Option<String> {
    let rel = raw.trim().trim_start_matches('/');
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
        return None;
    }
    Some(rel.to_string())
}

/// Детерминированный путь миниатюры рядом с оригиналом:
/// `covers/my-title.png` -> `covers/my-title.thumb.jpg`.
pub fn thumb_rel_path(cover_rel: &str) -> Option<String> {
    let rel = safe_media_rel(cover_rel)?;
    let (dir, filename) = match rel.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, rel.as_str()),
    };
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    if stem.is_empty() || stem == "." || stem == ".." {
        return None;
    }
    let thumb_name = format!("{stem}.thumb.jpg");
    Some(match dir {
        Some(d) => format!("{d}/{thumb_name}"),
        None => thumb_name,
    })
}

fn versioned_media_url(media_dir: &Path, rel: &str) -> String {
    match fs::metadata(media_dir.join(rel))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    {
        Some(dur) => format!("/media/{rel}?v={}", dur.as_secs()),
        None => format!("/media/{rel}"),
    }
}

/// Возвращает URL миниатюры с `?v=<mtime>`, если файл существует; иначе откатывается на оригинал.
pub fn cover_display_url(media_dir: &Path, cover_rel: &str) -> String {
    let Some(rel) = safe_media_rel(cover_rel) else {
        return String::new();
    };
    if let Some(thumb_rel) = thumb_rel_path(&rel) {
        if media_dir.join(&thumb_rel).is_file() {
            return versioned_media_url(media_dir, &thumb_rel);
        }
    }
    versioned_media_url(media_dir, &rel)
}

/// Возвращает URL оригинала обложки с `?v=<mtime>` для крупного превью (страница тайтла/админка).
pub fn cover_original_url(media_dir: &Path, cover_rel: &str) -> String {
    let Some(rel) = safe_media_rel(cover_rel) else {
        return String::new();
    };
    versioned_media_url(media_dir, &rel)
}

/// Декодирует изображение с лимитами от decompression bomb, уменьшает без апскейла
/// до 480×960, накладывает альфа-канал на `#ffffff` и кодирует в JPEG (качество 82).
pub fn encode_cover_thumb_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Файл обложки пуст".to_string());
    }
    if bytes.len() as u64 > MAX_SOURCE_FILE_BYTES {
        return Err(format!(
            "Файл обложки слишком большой (максимум {} МБ)",
            MAX_SOURCE_FILE_BYTES / (1024 * 1024)
        ));
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIM);
    limits.max_image_height = Some(MAX_DECODE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Не удалось определить формат обложки: {e}"))?;
    if reader.format().is_none() {
        return Err("Неизвестный или повреждённый формат изображения".to_string());
    }
    reader.limits(limits);

    let decoded = reader
        .decode()
        .map_err(|e| format!("Не удалось декодировать обложку: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("Изображение имеет нулевые размеры".to_string());
    }

    let rgb_src = DynamicImage::ImageRgb8(flatten_to_rgb_white(&decoded));
    let resized = if w > THUMB_MAX_WIDTH || h > THUMB_MAX_HEIGHT {
        rgb_src.resize(THUMB_MAX_WIDTH, THUMB_MAX_HEIGHT, FilterType::Lanczos3)
    } else {
        rgb_src
    };

    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("Ошибка кодирования JPEG-миниатюры: {e}"))?;
    Ok(out)
}

fn flatten_to_rgb_white(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let out = if a == 255 {
            Rgb([r, g, b])
        } else if a == 0 {
            Rgb([255, 255, 255])
        } else {
            let af = u16::from(a);
            let inv = 255u16 - af;
            let blend = |c: u8| -> u8 { ((u16::from(c) * af + 255u16 * inv + 127) / 255) as u8 };
            Rgb([blend(r), blend(g), blend(b)])
        };
        rgb.put_pixel(x, y, out);
    }
    rgb
}

/// Атомарно записывает готовые байты миниатюры для указанной обложки.
pub fn write_cover_thumb_bytes(
    media_dir: &Path,
    cover_rel: &str,
    jpeg_bytes: &[u8],
) -> Result<String, String> {
    let thumb_rel =
        thumb_rel_path(cover_rel).ok_or_else(|| "Некорректный путь обложки".to_string())?;
    let dest = media_dir.join(&thumb_rel);
    write_atomic(&dest, jpeg_bytes)?;
    Ok(thumb_rel)
}

/// Удаляет миниатюру, если она существует; ошибка отсутствующего файла игнорируется.
pub fn remove_thumb_for_cover(media_dir: &Path, cover_rel: &str) {
    if let Some(thumb_rel) = thumb_rel_path(cover_rel) {
        let _ = fs::remove_file(media_dir.join(thumb_rel));
    }
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| "Некорректная целевая директория миниатюры".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Ошибка создания папки миниатюр: {e}"))?;

    let file_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("thumb.jpg");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path: PathBuf = parent.join(format!(".{file_name}.{}.{nanos}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Ошибка записи временной миниатюры: {err}"));
    }

    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Ошибка атомарной замены миниатюры: {err}"));
    }
    Ok(())
}

fn is_thumb_fresh(src_path: &Path, dst_path: &Path) -> bool {
    let (Ok(src_meta), Ok(dst_meta)) = (fs::metadata(src_path), fs::metadata(dst_path)) else {
        return false;
    };
    if !src_meta.is_file() || !dst_meta.is_file() || dst_meta.len() == 0 {
        return false;
    }
    match (src_meta.modified(), dst_meta.modified()) {
        (Ok(src_m), Ok(dst_m)) => dst_m >= src_m,
        _ => false,
    }
}

/// Пересобирает миниатюры для списка относительных путей обложек.
/// При отсутствующем или битом файле не прерывает прогон.
pub fn rebuild_thumbs_for_covers(
    media_dir: &Path,
    covers: &[String],
    force: bool,
) -> RebuildSummary {
    let mut summary = RebuildSummary::default();
    for cover_rel in covers {
        let Some(safe_rel) = safe_media_rel(cover_rel) else {
            eprintln!("WARN: некорректный путь обложки '{cover_rel}' — пропущено");
            summary.errors += 1;
            continue;
        };
        let Some(thumb_rel) = thumb_rel_path(&safe_rel) else {
            eprintln!("WARN: не удалось вычислить путь миниатюры для '{safe_rel}'");
            summary.errors += 1;
            continue;
        };
        let src_path = media_dir.join(&safe_rel);
        let dst_path = media_dir.join(&thumb_rel);

        let src_meta = match fs::metadata(&src_path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => {
                eprintln!("WARN: исходная обложка '{safe_rel}' не является файлом");
                summary.errors += 1;
                continue;
            }
            Err(err) => {
                eprintln!("WARN: не найдена обложка '{safe_rel}': {err}");
                summary.errors += 1;
                continue;
            }
        };
        if src_meta.len() > MAX_SOURCE_FILE_BYTES {
            eprintln!(
                "WARN: обложка '{safe_rel}' превышает лимит {} МБ",
                MAX_SOURCE_FILE_BYTES / (1024 * 1024)
            );
            summary.errors += 1;
            continue;
        }

        if !force && is_thumb_fresh(&src_path, &dst_path) {
            if let Ok(dst_meta) = fs::metadata(&dst_path) {
                summary.orig_bytes += src_meta.len();
                summary.thumb_bytes += dst_meta.len();
            }
            summary.skipped += 1;
            continue;
        }

        let raw = match fs::read(&src_path) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("WARN: не удалось прочитать '{safe_rel}': {err}");
                summary.errors += 1;
                continue;
            }
        };
        let jpeg = match encode_cover_thumb_jpeg(&raw) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("WARN: битая обложка '{safe_rel}': {err}");
                summary.errors += 1;
                continue;
            }
        };
        if let Err(err) = write_atomic(&dst_path, &jpeg) {
            eprintln!("WARN: не удалось записать миниатюру '{thumb_rel}': {err}");
            summary.errors += 1;
            continue;
        }
        summary.orig_bytes += src_meta.len();
        summary.thumb_bytes += jpeg.len() as u64;
        summary.rebuilt += 1;
    }
    summary
}

pub fn format_bytes_human(bytes: i128) -> String {
    let abs = bytes.unsigned_abs();
    let sign = if bytes < 0 { "-" } else { "" };
    if abs >= 1024 * 1024 {
        format!("{sign}{:.2} МБ", abs as f64 / (1024.0 * 1024.0))
    } else if abs >= 1024 {
        format!("{sign}{:.1} КБ", abs as f64 / 1024.0)
    } else {
        format!("{sign}{abs} Б")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::thread;
    use std::time::Duration;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "mrv_thumbs_test_{tag}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn encode_png_rgba(img: &RgbaImage) -> Vec<u8> {
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn generates_jpeg_thumb_from_alpha_png_and_composites_onto_white() {
        let mut rgba = RgbaImage::new(1280, 1920);
        for (x, y, px) in rgba.enumerate_pixels_mut() {
            if x < 80 && y < 80 {
                // Полностью прозрачный угол должен стать белым (#ffffff).
                *px = Rgba([0, 0, 0, 0]);
            } else {
                *px = Rgba([30, 80, 180, 255]);
            }
        }
        let png_bytes = encode_png_rgba(&rgba);
        let jpeg_bytes = encode_cover_thumb_jpeg(&png_bytes).expect("encode thumb");

        assert_eq!(&jpeg_bytes[..3], &[0xFF, 0xD8, 0xFF], "must be JPEG");
        let decoded = image::load_from_memory(&jpeg_bytes)
            .expect("decode jpeg")
            .to_rgb8();
        assert_eq!(decoded.width(), 640);
        assert_eq!(decoded.height(), 960);
        let corner = decoded.get_pixel(0, 0).0;
        assert!(
            corner[0] > 240 && corner[1] > 240 && corner[2] > 240,
            "expected white background in transparent corner, got {corner:?}"
        );

        let tall = RgbaImage::from_pixel(800, 2000, Rgba([20, 60, 120, 255]));
        let tall_jpeg = encode_cover_thumb_jpeg(&encode_png_rgba(&tall)).expect("encode tall");
        let tall_dec = image::load_from_memory(&tall_jpeg).expect("decode tall");
        assert_eq!(tall_dec.width(), 512);
        assert_eq!(tall_dec.height(), 1280);
    }

    #[test]
    fn does_not_upscale_small_images() {
        let small = RgbaImage::from_pixel(200, 300, Rgba([120, 40, 60, 255]));
        let png_bytes = encode_png_rgba(&small);
        let jpeg_bytes = encode_cover_thumb_jpeg(&png_bytes).expect("encode small");
        let decoded = image::load_from_memory(&jpeg_bytes).expect("decode small");
        assert_eq!(decoded.width(), 200);
        assert_eq!(decoded.height(), 300);
    }

    #[test]
    fn rejects_corrupted_bytes_and_handles_missing_fallback() {
        let err = encode_cover_thumb_jpeg(b"not an image at all").unwrap_err();
        assert!(!err.is_empty());

        let dir = make_temp_dir("fallback");
        assert_eq!(
            cover_display_url(&dir, "covers/demo.png"),
            "/media/covers/demo.png"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebuild_thumbs_is_idempotent_and_force_rebuilds() {
        let dir = make_temp_dir("rebuild");
        let covers_dir = dir.join("covers");
        fs::create_dir_all(&covers_dir).unwrap();

        let img = RgbaImage::from_pixel(600, 900, Rgba([15, 90, 140, 255]));
        let png_bytes = encode_png_rgba(&img);
        let rel = "covers/sample.png".to_string();
        fs::write(dir.join(&rel), &png_bytes).unwrap();

        let covers = vec![rel.clone(), "covers/missing.png".to_string()];
        let first = rebuild_thumbs_for_covers(&dir, &covers, false);
        assert_eq!(first.rebuilt, 1);
        assert_eq!(first.skipped, 0);
        assert_eq!(first.errors, 1);
        let thumb_url = cover_display_url(&dir, &rel);
        assert!(
            thumb_url.starts_with("/media/covers/sample.thumb.jpg?v="),
            "unexpected thumb_url: {thumb_url}"
        );
        let orig_url = cover_original_url(&dir, &rel);
        assert!(
            orig_url.starts_with("/media/covers/sample.png?v="),
            "unexpected orig_url: {orig_url}"
        );
        let v_suffix = thumb_url.split("?v=").nth(1).expect("version query");
        assert!(
            !v_suffix.is_empty() && v_suffix.bytes().all(|b| b.is_ascii_digit()),
            "expected numeric unix timestamp in ?v=, got {v_suffix}"
        );

        let thumb_path = dir.join("covers/sample.thumb.jpg");
        let mtime_before = fs::metadata(&thumb_path).unwrap().modified().unwrap();

        let second = rebuild_thumbs_for_covers(&dir, &covers, false);
        assert_eq!(second.rebuilt, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(second.errors, 1);

        thread::sleep(Duration::from_millis(30));
        let forced = rebuild_thumbs_for_covers(&dir, &covers, true);
        assert_eq!(forced.rebuilt, 1);
        assert_eq!(forced.skipped, 0);
        assert_eq!(forced.errors, 1);
        let mtime_after = fs::metadata(&thumb_path).unwrap().modified().unwrap();
        assert!(mtime_after >= mtime_before);

        remove_thumb_for_cover(&dir, &rel);
        let fallback_url = cover_display_url(&dir, &rel);
        assert!(
            fallback_url.starts_with("/media/covers/sample.png?v="),
            "unexpected fallback_url: {fallback_url}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
