use std::cmp::Ordering;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use image::imageops::FilterType;
use image::{ImageReader, Limits};
use image_webp::{ColorType as WebpColorType, EncoderParams, WebPEncoder};
use sqlx::SqlitePool;
use zip::ZipArchive;

pub const WEBP_LOSSY_QUALITY: u8 = 90;
pub const AVATAR_SIZE: u32 = 512;
pub const MAX_AVATAR_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_FORUM_IMAGE_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_FORUM_IMAGE_DIM: u32 = 1600;
const MAX_AVATAR_DECODE_DIM: u32 = 16_384;
const MAX_AVATAR_DECODE_ALLOC_BYTES: u64 = 512 * 1024 * 1024;
const MAX_WEBP_DIM: u32 = 16_383;

/// Нормализованная квадратная область обрезки аватара (доли исходного изображения).
#[derive(Clone, Copy, Debug)]
pub struct AvatarCrop {
    /// Левая граница `x / width` в диапазоне `0.0..=1.0`.
    pub x: f64,
    /// Верхняя граница `y / height` в диапазоне `0.0..=1.0`.
    pub y: f64,
    /// Доля стороны квадрата от `min(width, height)` в диапазоне `0.1..=1.0`.
    pub size: f64,
}
const MAX_PAGE_DECODE_DIM: u32 = 16_384;
const MAX_PAGE_DECODE_ALLOC_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressionPreset {
    Standard,
    Detailed,
    Ultra,
}

impl CompressionPreset {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" | "normal" | "1200x1706" => Some(Self::Standard),
            "detailed" | "2000x3000" => Some(Self::Detailed),
            "ultra" | "3500x4000" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn bounds(self) -> (u32, u32) {
        match self {
            Self::Standard => (1200, 1706),
            Self::Detailed => (2000, 3000),
            Self::Ultra => (3500, 4000),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "1200×1706 (обычная манга)",
            Self::Detailed => "2000×3000 (детальная манга)",
            Self::Ultra => "3500×4000 (сверхдетальная манга)",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RecompressSummary {
    pub recompressed: usize,
    pub skipped: usize,
    pub errors: usize,
    pub orig_bytes: u64,
    pub new_bytes: u64,
}

impl RecompressSummary {
    pub fn saved_bytes(&self) -> i128 {
        i128::from(self.orig_bytes) - i128::from(self.new_bytes)
    }
}

/// Вычисляет целевые размеры страницы без апскейла:
/// - обычная страница: вписывается в `max_w x max_h`;
/// - горизонтальный разворот (`w > h`): вписывается в `(max_w * 2) x max_h`;
/// - длинная вебтун-полоса (`h > w * 2.5`): ограничивается только по ширине `max_w` (и `MAX_WEBP_DIM` по высоте).
pub fn compute_page_target_size(w: u32, h: u32, preset: CompressionPreset) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (w, h);
    }
    let (base_w, base_h) = preset.bounds();
    let (max_w, max_h) = if (h as f64) > (w as f64) * 2.5 {
        (base_w, MAX_WEBP_DIM)
    } else if w > h {
        (base_w.saturating_mul(2).min(MAX_WEBP_DIM), base_h)
    } else {
        (base_w, base_h)
    };
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    let tw = ((w as f64 * scale).round() as u32).clamp(1, max_w.min(MAX_WEBP_DIM));
    let th = ((h as f64 * scale).round() as u32).clamp(1, max_h.min(MAX_WEBP_DIM));
    (tw, th)
}

/// Декодирует страницу, уменьшает под выбранный пресет (без апскейла) и строго кодирует в lossy WebP.
pub fn encode_page_to_webp(
    bytes: &[u8],
    preset: CompressionPreset,
) -> Result<(Vec<u8>, u32, u32), String> {
    if bytes.is_empty() {
        return Err("Файл страницы пуст".to_string());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_PAGE_DECODE_DIM);
    limits.max_image_height = Some(MAX_PAGE_DECODE_DIM);
    limits.max_alloc = Some(MAX_PAGE_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Не удалось определить формат изображения: {e}"))?;
    if reader.format().is_none() {
        return Err("Неизвестный или повреждённый формат изображения".to_string());
    }
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("Не удалось декодировать изображение: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("Изображение имеет нулевые размеры".to_string());
    }

    let (tw, th) = compute_page_target_size(w, h, preset);
    let prepared = if tw != w || th != h {
        decoded.resize_exact(tw, th, FilterType::Lanczos3)
    } else {
        decoded
    };

    let (out_w, out_h) = (prepared.width(), prepared.height());
    let out = encode_image_to_lossy_webp(&prepared, (bytes.len() / 2).max(4096))?;
    Ok((out, out_w, out_h))
}

fn encode_image_to_lossy_webp(
    prepared: &image::DynamicImage,
    capacity_hint: usize,
) -> Result<Vec<u8>, String> {
    let (out_w, out_h) = (prepared.width(), prepared.height());
    let mut out = Vec::with_capacity(capacity_hint);
    let mut params = EncoderParams::default();
    params.use_lossy = true;
    params.lossy_quality = WEBP_LOSSY_QUALITY;

    let mut encoder = WebPEncoder::new(&mut out);
    encoder.set_params(params);
    if prepared.color().has_alpha() {
        let rgba = prepared.to_rgba8();
        encoder
            .encode(rgba.as_raw(), out_w, out_h, WebpColorType::Rgba8)
            .map_err(|e| format!("Ошибка кодирования WebP: {e}"))?;
    } else {
        let rgb = prepared.to_rgb8();
        encoder
            .encode(rgb.as_raw(), out_w, out_h, WebpColorType::Rgb8)
            .map_err(|e| format!("Ошибка кодирования WebP: {e}"))?;
    }
    if out.len() < 12 || &out[0..4] != b"RIFF" || &out[8..12] != b"WEBP" {
        return Err("Кодировщик вернул некорректный WebP".to_string());
    }
    Ok(out)
}

/// Вычисляет безопасный квадрат обрезки `(x, y, side)` в пикселях исходного изображения.
pub fn compute_avatar_crop_rect(w: u32, h: u32, crop: Option<AvatarCrop>) -> (u32, u32, u32) {
    let min_side = w.min(h).max(1);
    let Some(c) = crop else {
        let side = min_side;
        return ((w - side) / 2, (h - side) / 2, side);
    };
    let size_frac = if c.size.is_finite() {
        c.size.clamp(0.1, 1.0)
    } else {
        1.0
    };
    let side = ((min_side as f64) * size_frac)
        .round()
        .clamp(1.0, min_side as f64) as u32;
    let max_x = w.saturating_sub(side);
    let max_y = h.saturating_sub(side);
    let x = if c.x.is_finite() {
        ((w as f64) * c.x).round().clamp(0.0, max_x as f64) as u32
    } else {
        max_x / 2
    };
    let y = if c.y.is_finite() {
        ((h as f64) * c.y).round().clamp(0.0, max_y as f64) as u32
    } else {
        max_y / 2
    };
    (x, y, side)
}

/// Декодирует аватар, обрезает по выбранному (или центральному) квадрату, уменьшает до 512×512 без апскейла и кодирует в lossy WebP.
pub fn encode_avatar_to_webp_with_crop(
    bytes: &[u8],
    crop: Option<AvatarCrop>,
) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Файл аватара пуст".to_string());
    }
    if bytes.len() > MAX_AVATAR_BYTES {
        return Err("Аватар слишком большой (максимум 25 МБ)".to_string());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_AVATAR_DECODE_DIM);
    limits.max_image_height = Some(MAX_AVATAR_DECODE_DIM);
    limits.max_alloc = Some(MAX_AVATAR_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Не удалось определить формат изображения: {e}"))?;
    if reader.format().is_none() {
        return Err("Неподдерживаемый или повреждённый формат изображения".to_string());
    }
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("Не удалось декодировать изображение: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("Изображение имеет нулевые размеры".to_string());
    }
    let (x, y, side) = compute_avatar_crop_rect(w, h, crop);
    let cropped = decoded.crop_imm(x, y, side, side);
    let prepared = if side > AVATAR_SIZE {
        cropped.resize_exact(AVATAR_SIZE, AVATAR_SIZE, FilterType::Lanczos3)
    } else {
        cropped
    };
    encode_image_to_lossy_webp(&prepared, 24 * 1024)
}

/// Атомарно сохраняет аватар пользователя в `media_dir/avatars/u-{user_id}.webp` и возвращает URL с cache-busting `?v=`.
/// При `crop = None` (например, при импорте фото из Telegram) выполняется автоматическая центрированная обрезка.
pub fn save_user_avatar(
    media_dir: &Path,
    user_id: i64,
    bytes: &[u8],
    crop: Option<AvatarCrop>,
) -> Result<String, String> {
    let webp = encode_avatar_to_webp_with_crop(bytes, crop)?;
    let dir = media_dir.join("avatars");
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку avatars: {e}"))?;
    let target = dir.join(format!("u-{user_id}.webp"));
    let tmp = dir.join(format!("u-{user_id}.webp.tmp"));
    fs::write(&tmp, &webp).map_err(|e| format!("Не удалось записать файл аватара: {e}"))?;
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить файл аватара: {err}"));
    }
    let ver = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(format!("/media/avatars/u-{user_id}.webp?v={ver}"))
}

/// Безопасно удаляет локальный файл аватара пользователя внутри `media_dir/avatars/`.
pub fn delete_user_avatar_file(media_dir: &Path, avatar_url: &str) {
    let Some(local) = avatar_url.trim().strip_prefix("/media/") else {
        return;
    };
    let clean = local.split('?').next().unwrap_or(local);
    if !clean.starts_with("avatars/") {
        return;
    }
    if let Some(rel) = crate::thumbs::safe_media_rel(clean) {
        let _ = fs::remove_file(media_dir.join(rel));
    }
}

/// Атомарно сохраняет иконку команды в `media_dir/teams/t-{team_id}-avatar.webp` (`512×512` WebP).
pub fn save_team_avatar(media_dir: &Path, team_id: i64, bytes: &[u8]) -> Result<String, String> {
    let webp = encode_avatar_to_webp_with_crop(bytes, None)?;
    let dir = media_dir.join("teams");
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку teams: {e}"))?;
    let target = dir.join(format!("t-{team_id}-avatar.webp"));
    let tmp = dir.join(format!("t-{team_id}-avatar.webp.tmp"));
    fs::write(&tmp, &webp).map_err(|e| format!("Не удалось записать иконку команды: {e}"))?;
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить иконку команды: {err}"));
    }
    let ver = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(format!("/media/teams/t-{team_id}-avatar.webp?v={ver}"))
}

/// Атомарно сохраняет обои шапки команды в `media_dir/teams/t-{team_id}-banner.webp` (до `1600px` WebP).
pub fn save_team_banner(media_dir: &Path, team_id: i64, bytes: &[u8]) -> Result<String, String> {
    let webp = encode_forum_image_to_webp(bytes)?;
    let dir = media_dir.join("teams");
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку teams: {e}"))?;
    let target = dir.join(format!("t-{team_id}-banner.webp"));
    let tmp = dir.join(format!("t-{team_id}-banner.webp.tmp"));
    fs::write(&tmp, &webp).map_err(|e| format!("Не удалось записать обои команды: {e}"))?;
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить обои команды: {err}"));
    }
    let ver = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(format!("/media/teams/t-{team_id}-banner.webp?v={ver}"))
}

/// Безопасно удаляет локальный файл команды (иконку или обои) внутри `media_dir/teams/`.
pub fn delete_team_media_file(media_dir: &Path, url: &str) {
    let Some(local) = url.trim().strip_prefix("/media/") else {
        return;
    };
    let clean = local.split('?').next().unwrap_or(local);
    if !clean.starts_with("teams/") {
        return;
    }
    if let Some(rel) = crate::thumbs::safe_media_rel(clean) {
        let _ = fs::remove_file(media_dir.join(rel));
    }
}

/// Декодирует вложение форума, вписывает в `1600×1600` без апскейла и кодирует в lossy WebP.
pub fn encode_forum_image_to_webp(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Файл изображения пуст".to_string());
    }
    if bytes.len() > MAX_FORUM_IMAGE_BYTES {
        return Err("Изображение слишком большое (максимум 25 МБ)".to_string());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_PAGE_DECODE_DIM);
    limits.max_image_height = Some(MAX_PAGE_DECODE_DIM);
    limits.max_alloc = Some(MAX_PAGE_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Не удалось определить формат изображения: {e}"))?;
    if reader.format().is_none() {
        return Err("Неподдерживаемый или повреждённый формат изображения".to_string());
    }
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("Не удалось декодировать изображение: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("Изображение имеет нулевые размеры".to_string());
    }
    let prepared = if w > MAX_FORUM_IMAGE_DIM || h > MAX_FORUM_IMAGE_DIM {
        let scale =
            (MAX_FORUM_IMAGE_DIM as f64 / w as f64).min(MAX_FORUM_IMAGE_DIM as f64 / h as f64);
        let tw = ((w as f64 * scale).round() as u32).clamp(1, MAX_FORUM_IMAGE_DIM);
        let th = ((h as f64 * scale).round() as u32).clamp(1, MAX_FORUM_IMAGE_DIM);
        decoded.resize_exact(tw, th, FilterType::Lanczos3)
    } else {
        decoded
    };
    encode_image_to_lossy_webp(&prepared, (bytes.len() / 2).max(8192))
}

pub const MAX_FORUM_GIF_BYTES: usize = 10 * 1024 * 1024;
const MAX_FORUM_GIF_DIM: u32 = 4096;

/// Сохраняет загруженную картинку форума (в WebP до `1600px`) или, если `allow_gif == true`,
/// оригинальный анимированный GIF до 10 МБ с проверкой заголовка. Возвращает `(rel_path, "image" | "gif")`.
pub fn save_forum_upload(
    media_dir: &Path,
    uploader_id: i64,
    bytes: &[u8],
    allow_gif: bool,
) -> Result<(String, &'static str), String> {
    if bytes.is_empty() {
        return Err("Файл изображения пуст".to_string());
    }
    let fmt = image::guess_format(bytes)
        .map_err(|_| "Неподдерживаемый или повреждённый формат изображения".to_string())?;
    let dir = media_dir.join("forum");
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку forum: {e}"))?;
    let nonce = crate::auth::random_hex(4);

    if fmt == image::ImageFormat::Gif {
        if !allow_gif {
            return Err("GIF-файлы разрешены только в комментариях, когда эта опция включена администратором.".to_string());
        }
        if bytes.len() > MAX_FORUM_GIF_BYTES {
            return Err("GIF слишком большой (максимум 10 МБ)".to_string());
        }
        let dims = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| format!("Не удалось прочитать GIF: {e}"))?
            .into_dimensions()
            .map_err(|e| format!("Некорректный GIF: {e}"))?;
        if dims.0 == 0 || dims.1 == 0 || dims.0 > MAX_FORUM_GIF_DIM || dims.1 > MAX_FORUM_GIF_DIM {
            return Err("Недопустимые размеры GIF (максимум 4096×4096)".to_string());
        }
        let rel = format!("forum/u-{uploader_id}-{nonce}.gif");
        let target = media_dir.join(&rel);
        let tmp = media_dir.join(format!("{rel}.tmp"));
        fs::write(&tmp, bytes).map_err(|e| format!("Не удалось записать GIF: {e}"))?;
        if let Err(err) = fs::rename(&tmp, &target) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Не удалось сохранить GIF: {err}"));
        }
        return Ok((rel, "gif"));
    }

    let webp = encode_forum_image_to_webp(bytes)?;
    let rel = format!("forum/u-{uploader_id}-{nonce}.webp");
    let target = media_dir.join(&rel);
    let tmp = media_dir.join(format!("{rel}.tmp"));
    fs::write(&tmp, &webp).map_err(|e| format!("Не удалось записать изображение форума: {e}"))?;
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить изображение форума: {err}"));
    }
    Ok((rel, "image"))
}

/// Атомарно сохраняет картинку форума в `media_dir/forum/{prefix}-{id}-{nonce}.webp` и возвращает относительный путь `forum/...`.
pub fn save_forum_image(
    media_dir: &Path,
    prefix: &str,
    id: i64,
    bytes: &[u8],
) -> Result<String, String> {
    let webp = encode_forum_image_to_webp(bytes)?;
    let dir = media_dir.join("forum");
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку forum: {e}"))?;
    let nonce = crate::auth::random_hex(4);
    let rel = format!("forum/{prefix}-{id}-{nonce}.webp");
    let target = media_dir.join(&rel);
    let tmp = media_dir.join(format!("{rel}.tmp"));
    fs::write(&tmp, &webp).map_err(|e| format!("Не удалось записать изображение форума: {e}"))?;
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить изображение форума: {err}"));
    }
    Ok(rel)
}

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

const MAX_ARCHIVE_PAGES: usize = 400;
const MAX_ARCHIVE_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ARCHIVE_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;

pub fn extract_archive_images(archive_bytes: &[u8]) -> Result<Vec<RawUploadFile>, String> {
    extract_archive_images_with_limits(
        archive_bytes,
        MAX_ARCHIVE_PAGES,
        MAX_ARCHIVE_ENTRY_BYTES,
        MAX_ARCHIVE_TOTAL_BYTES,
    )
}

fn extract_archive_images_with_limits(
    archive_bytes: &[u8],
    max_pages: usize,
    max_entry_bytes: u64,
    max_total_bytes: u64,
) -> Result<Vec<RawUploadFile>, String> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes))
        .map_err(|e| format!("Не удалось открыть ZIP/CBZ архив: {e}"))?;
    let mut out = Vec::new();
    let mut total_bytes: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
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
        if out.len() >= max_pages {
            return Err(format!(
                "В архиве слишком много страниц (лимит: {max_pages})"
            ));
        }
        let mut bytes = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
        entry
            .take(max_entry_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Ошибка распаковки {name}: {e}"))?;
        if bytes.len() as u64 > max_entry_bytes {
            return Err(format!(
                "Файл {name} превышает лимит распакованного размера"
            ));
        }
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > max_total_bytes {
            return Err("Суммарный распакованный размер архива превышает лимит".to_string());
        }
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

/// Создаёт запись главы, пережимает страницы в WebP по пресету и сохраняет их размеры в `chapter_pages`.
#[allow(clippy::too_many_arguments)]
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
    preset: CompressionPreset,
) -> Result<i64, String> {
    create_chapter_with_pages_for_team(
        pool, media_dir, series_id, None, number, label, title, translator, status, pages, preset,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn create_chapter_with_pages_for_team(
    pool: &SqlitePool,
    media_dir: &Path,
    series_id: i64,
    team_id: Option<i64>,
    number: f64,
    label: &str,
    title: &str,
    translator: &str,
    status: &str,
    pages: Vec<RawUploadFile>,
    preset: CompressionPreset,
) -> Result<i64, String> {
    if pages.is_empty() {
        return Err("Нет страниц для сохранения".to_string());
    }
    let clean_status = if status == "draft" {
        "draft"
    } else {
        "published"
    };

    let encoded_pages: Vec<(Vec<u8>, u32, u32)> = tokio::task::spawn_blocking(move || {
        let mut out = Vec::with_capacity(pages.len());
        for file in pages {
            let encoded = encode_page_to_webp(&file.bytes, preset)
                .map_err(|e| format!("{}: {e}", file.name))?;
            out.push(encoded);
        }
        Ok::<_, String>(out)
    })
    .await
    .map_err(|e| format!("Ошибка фонового сжатия страниц: {e}"))??;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Ошибка транзакции БД: {e}"))?;

    let chapter_id: i64 = sqlx::query_scalar(
        "INSERT INTO chapters (series_id, team_id, number, label, title, translator, status)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(series_id)
    .bind(team_id)
    .bind(number)
    .bind(label.trim())
    .bind(title.trim())
    .bind(translator.trim())
    .bind(clean_status)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Не удалось создать главу в БД: {e}"))?;

    let dir_suffix = crate::auth::random_hex(8);
    let chapter_rel_dir = format!("series/{series_id}/ch-{chapter_id}-{dir_suffix}");
    let chapter_abs_dir = media_dir.join(&chapter_rel_dir);
    if let Err(err) = fs::create_dir_all(&chapter_abs_dir) {
        let _ = tx.rollback().await;
        return Err(format!("Не удалось создать папку главы: {err}"));
    }

    let mut saved: Vec<SavedPage> = Vec::with_capacity(encoded_pages.len());
    for (idx, (webp_bytes, width, height)) in encoded_pages.into_iter().enumerate() {
        let page_index = (idx + 1) as i64;
        let filename = format!("{page_index:03}.webp");
        let rel_path = format!("{chapter_rel_dir}/{filename}");
        let abs_path = chapter_abs_dir.join(&filename);
        if let Err(err) = fs::write(&abs_path, &webp_bytes) {
            let _ = fs::remove_dir_all(&chapter_abs_dir);
            let _ = tx.rollback().await;
            return Err(format!("Ошибка записи страницы {filename}: {err}"));
        }
        saved.push(SavedPage {
            page_index,
            rel_path,
            width: Some(width as i64),
            height: Some(height as i64),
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

fn webp_rel_path(rel: &str) -> Option<String> {
    let clean = crate::thumbs::safe_media_rel(rel)?;
    let (dir, filename) = match clean.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, clean.as_str()),
    };
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    if stem.is_empty() || stem == "." || stem == ".." {
        return None;
    }
    Some(match dir {
        Some(d) => format!("{d}/{stem}.webp"),
        None => format!("{stem}.webp"),
    })
}

/// Пережимает все существующие страницы в WebP под выбранный пресет.
/// Уже готовые `.webp` файлы, не превышающие границы пресета, пропускаются (идемпотентно).
pub async fn recompress_all_pages(
    pool: &SqlitePool,
    media_dir: &Path,
    preset: CompressionPreset,
) -> Result<RecompressSummary, String> {
    let rows: Vec<(i64, String, Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT id, file_path, width, height FROM chapter_pages ORDER BY id ASC")
            .fetch_all(pool)
            .await
            .map_err(|e| format!("Ошибка чтения списка страниц из БД: {e}"))?;

    let mut summary = RecompressSummary::default();
    for (page_id, raw_rel, db_w, db_h) in rows {
        let Some(old_rel) = crate::thumbs::safe_media_rel(&raw_rel) else {
            summary.errors += 1;
            continue;
        };
        let Some(new_rel) = webp_rel_path(&old_rel) else {
            summary.errors += 1;
            continue;
        };
        let is_already_webp = old_rel.to_ascii_lowercase().ends_with(".webp");
        if is_already_webp {
            if let (Some(w), Some(h)) = (db_w, db_h) {
                if w > 0 && h > 0 {
                    let (wu, hu) = (w as u32, h as u32);
                    if compute_page_target_size(wu, hu, preset) == (wu, hu) {
                        summary.skipped += 1;
                        continue;
                    }
                }
            }
        }
        let old_abs = media_dir.join(&old_rel);
        let new_abs = media_dir.join(&new_rel);
        let old_abs_for_task = old_abs.clone();
        let new_abs_for_task = new_abs.clone();
        let job = tokio::task::spawn_blocking(move || -> Result<(u64, u64, u32, u32), String> {
            let src_bytes =
                fs::read(&old_abs_for_task).map_err(|e| format!("Ошибка чтения файла: {e}"))?;
            let orig_len = src_bytes.len() as u64;
            let (webp_bytes, out_w, out_h) = encode_page_to_webp(&src_bytes, preset)?;
            let new_len = webp_bytes.len() as u64;
            let tmp_path = new_abs_for_task.with_extension("webp.tmp");
            fs::write(&tmp_path, &webp_bytes)
                .map_err(|e| format!("Ошибка записи временного файла: {e}"))?;
            if let Err(err) = fs::rename(&tmp_path, &new_abs_for_task) {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!("Ошибка переименования файла: {err}"));
            }
            Ok((orig_len, new_len, out_w, out_h))
        })
        .await;

        let Ok(Ok((orig_len, new_len, out_w, out_h))) = job else {
            summary.errors += 1;
            continue;
        };

        let update_res = sqlx::query(
            "UPDATE chapter_pages SET file_path = ?, width = ?, height = ? WHERE id = ?",
        )
        .bind(&new_rel)
        .bind(out_w as i64)
        .bind(out_h as i64)
        .bind(page_id)
        .execute(pool)
        .await;

        if update_res.is_err() {
            if new_rel != old_rel {
                let _ = fs::remove_file(&new_abs);
            }
            summary.errors += 1;
            continue;
        }
        if new_rel != old_rel {
            let _ = fs::remove_file(&old_abs);
        }
        summary.recompressed += 1;
        summary.orig_bytes += orig_len;
        summary.new_bytes += new_len;
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};

    #[test]
    fn preset_parse_and_target_size_rules() {
        assert_eq!(
            CompressionPreset::parse("standard"),
            Some(CompressionPreset::Standard)
        );
        assert_eq!(
            CompressionPreset::parse("detailed"),
            Some(CompressionPreset::Detailed)
        );
        assert_eq!(
            CompressionPreset::parse("ultra"),
            Some(CompressionPreset::Ultra)
        );
        assert_eq!(CompressionPreset::parse("unknown"), None);

        // Обычная страница: уменьшается до границ пресета без апскейла.
        assert_eq!(
            compute_page_target_size(2400, 3412, CompressionPreset::Standard),
            (1200, 1706)
        );
        assert_eq!(
            compute_page_target_size(800, 1200, CompressionPreset::Standard),
            (800, 1200)
        );
        // Горизонтальный разворот: ширина ограничена 2*max_w при сохранении высоты max_h.
        assert_eq!(
            compute_page_target_size(4000, 2800, CompressionPreset::Standard),
            (2400, 1680)
        );
        // Длинная вебтун-полоса: ограничивается по ширине, не сжимается до 170px.
        let (tw, th) = compute_page_target_size(1600, 8000, CompressionPreset::Standard);
        assert_eq!(tw, 1200);
        assert_eq!(th, 6000);
    }

    #[test]
    fn encode_page_to_webp_produces_valid_lossy_webp() {
        let mut img = RgbImage::new(600, 900);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let v = (((x * 3 + y * 5) % 256) as u8).wrapping_mul(1);
            *p = image::Rgb([v, 255 - v, ((x ^ y) % 256) as u8]);
        }
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode test png");

        let (webp, w, h) = encode_page_to_webp(&png_bytes, CompressionPreset::Standard)
            .expect("encode lossy webp");
        assert_eq!((w, h), (600, 900));
        assert!(webp.len() >= 12);
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.len() < png_bytes.len());
        let decoded = ImageReader::new(Cursor::new(&webp))
            .with_guessed_format()
            .unwrap()
            .decode()
            .expect("decode produced webp");
        assert_eq!((decoded.width(), decoded.height()), (600, 900));
    }

    #[test]
    fn encode_avatar_to_webp_downscales_and_crops_without_upscale() {
        // Большая картинка уменьшается до 512×512 (не апскейлится если меньше).
        let mut big = RgbImage::new(1200, 800);
        for (x, y, p) in big.enumerate_pixels_mut() {
            *p = image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]);
        }
        let mut big_png = Vec::new();
        big.write_to(&mut Cursor::new(&mut big_png), ImageFormat::Png)
            .expect("encode big avatar png");

        let webp_big = encode_avatar_to_webp_with_crop(
            &big_png,
            Some(AvatarCrop {
                x: 0.25,
                y: 0.1,
                size: 0.75,
            }),
        )
        .expect("encode cropped big avatar webp");
        assert_eq!(&webp_big[0..4], b"RIFF");
        assert_eq!(&webp_big[8..12], b"WEBP");
        let dec_big = ImageReader::new(Cursor::new(&webp_big))
            .with_guessed_format()
            .unwrap()
            .decode()
            .expect("decode big avatar webp");
        assert_eq!(
            (dec_big.width(), dec_big.height()),
            (AVATAR_SIZE, AVATAR_SIZE)
        );

        // Маленькая картинка не растягивается вверх.
        let small = RgbImage::new(320, 200);
        let mut small_png = Vec::new();
        small
            .write_to(&mut Cursor::new(&mut small_png), ImageFormat::Png)
            .expect("encode small avatar png");
        let webp_small =
            encode_avatar_to_webp_with_crop(&small_png, None).expect("encode small avatar");
        let dec_small = ImageReader::new(Cursor::new(&webp_small))
            .with_guessed_format()
            .unwrap()
            .decode()
            .expect("decode small avatar");
        assert_eq!((dec_small.width(), dec_small.height()), (200, 200));

        // Проверка границ обрезки с выходом за край.
        assert_eq!(
            compute_avatar_crop_rect(
                1000,
                500,
                Some(AvatarCrop {
                    x: 0.99,
                    y: -0.5,
                    size: 0.5,
                }),
            ),
            (750, 0, 250)
        );
    }

    #[test]
    fn extract_archive_images_enforces_page_and_size_limits() {
        use std::io::Write;
        let make_zip = |files: &[(&str, &[u8])]| -> Vec<u8> {
            let mut buf = Cursor::new(Vec::new());
            {
                let mut zip = zip::ZipWriter::new(&mut buf);
                let opts = zip::write::SimpleFileOptions::default();
                for (name, data) in files {
                    zip.start_file(*name, opts).expect("start file");
                    zip.write_all(data).expect("write data");
                }
                zip.finish().expect("finish zip");
            }
            buf.into_inner()
        };

        let ok_zip = make_zip(&[("2.webp", b"abcd"), ("1.webp", b"efgh")]);
        let files = extract_archive_images_with_limits(&ok_zip, 2, 10, 10).expect("within limits");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "1.webp");

        let too_many = extract_archive_images_with_limits(&ok_zip, 1, 10, 10);
        assert!(too_many.is_err());

        let too_big_entry = make_zip(&[("1.webp", b"0123456789X")]);
        assert!(extract_archive_images_with_limits(&too_big_entry, 5, 10, 100).is_err());

        let too_big_total = extract_archive_images_with_limits(&ok_zip, 5, 10, 7);
        assert!(too_big_total.is_err());
    }
}
