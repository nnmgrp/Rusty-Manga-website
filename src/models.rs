use serde::Serialize;
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow)]
#[allow(dead_code)]
pub struct SeriesRow {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub alt_titles: String,
    pub description: String,
    pub year: Option<i64>,
    pub country: String,
    pub status: String,
    pub format: String,
    pub reading_direction: String,
    pub default_mode: String,
    pub age_rating: String,
    pub author: String,
    pub artist: String,
    pub publisher: String,
    pub magazine: String,
    pub genres_json: String,
    pub cover_path: String,
    pub finished: bool,
}

impl SeriesRow {
    pub fn genres(&self) -> Vec<String> {
        serde_json::from_str(&self.genres_json).unwrap_or_default()
    }

    pub fn cover_url(&self) -> String {
        if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "completed" => "Завершён",
            "hiatus" => "Пауза",
            _ => "Онгоинг",
        }
    }

    pub fn format_label(&self) -> &'static str {
        match self.format.as_str() {
            "manhwa" => "Манхва · Лента",
            "comic" => "Комикс · LTR",
            _ => "Манга · RTL",
        }
    }
}

#[derive(Debug, Clone, FromRow)]
#[allow(dead_code)]
pub struct SeriesCatalogRow {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub year: Option<i64>,
    pub status: String,
    pub format: String,
    pub reading_direction: String,
    pub author: String,
    pub cover_path: String,
    #[sqlx(skip)]
    pub thumb_url: String,
    pub chapter_count: i64,
    pub last_chapter_number: Option<f64>,
    pub last_chapter_label: Option<String>,
    pub first_chapter_id: Option<i64>,
    pub lib_status: String,
}

impl SeriesCatalogRow {
    pub fn cover_url(&self) -> String {
        if !self.thumb_url.is_empty() {
            self.thumb_url.clone()
        } else if self.cover_path.is_empty() {
            String::new()
        } else {
            format!("/media/{}", self.cover_path.trim_start_matches('/'))
        }
    }

    pub fn initial(&self) -> String {
        self.title
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_string())
    }

    pub fn format_short(&self) -> &'static str {
        match self.format.as_str() {
            "manhwa" => "Манхва",
            "comic" => "Комикс",
            _ => "Манга",
        }
    }

    pub fn dir_label(&self) -> &'static str {
        if self.format == "manhwa" {
            "Лента"
        } else if self.reading_direction == "ltr" {
            "LTR"
        } else {
            "RTL"
        }
    }

    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "completed" => "Завершён",
            "hiatus" => "Пауза",
            _ => "Онгоинг",
        }
    }

    pub fn status_key(&self) -> &'static str {
        match self.status.as_str() {
            "completed" => "completed",
            "hiatus" => "hiatus",
            _ => "ongoing",
        }
    }

    pub fn last_chapter_text(&self) -> String {
        if let Some(ref lbl) = self.last_chapter_label {
            let trimmed = lbl.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        match self.last_chapter_number {
            Some(num) => format!("Глава {}", format_chapter_number(num)),
            None => String::new(),
        }
    }

    pub fn lib_status_label(&self) -> &'static str {
        match self.lib_status.as_str() {
            "reading" => "Читаю",
            "planned" => "В планах",
            "completed" => "Прочитано",
            _ => "",
        }
    }

    pub fn lib_status_key(&self) -> &'static str {
        match self.lib_status.as_str() {
            "reading" => "reading",
            "planned" => "planned",
            "completed" => "completed",
            _ => "",
        }
    }

    pub fn read_href(&self) -> String {
        match self.first_chapter_id {
            Some(id) => format!("/read/{id}"),
            None => format!("/manga/{}", self.slug),
        }
    }
}

#[derive(Debug, Clone, FromRow)]
#[allow(dead_code)]
pub struct ChapterRow {
    pub id: i64,
    pub series_id: i64,
    pub number: f64,
    pub label: String,
    pub title: String,
    pub translator: String,
    pub status: String,
    pub created_at: String,
    pub page_count: i64,
    pub first_page_path: String,
}

impl ChapterRow {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            self.label.trim().to_string()
        } else {
            format!("Глава {}", format_chapter_number(self.number))
        }
    }

    pub fn is_draft(&self) -> bool {
        self.status != "published"
    }
}

#[derive(Debug, Clone, FromRow)]
#[allow(dead_code)]
pub struct PageRow {
    pub page_index: i64,
    pub file_path: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

pub fn format_chapter_number(num: f64) -> String {
    if (num - num.round()).abs() < 1e-6 {
        format!("{}", num.round() as i64)
    } else {
        let s = format!("{num:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/* ---------- Контракт <manga-reader> (manifest.json / chapters.json) ---------- */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderManifest {
    pub id: String,
    pub series_id: String,
    pub series: String,
    pub title: String,
    pub chapter_label: String,
    pub reading_direction: String,
    pub default_mode: String,
    pub cover_alone: bool,
    pub chapters_url: String,
    pub pages: Vec<ReaderPage>,
}

#[derive(Debug, Serialize)]
pub struct ReaderPage {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderChaptersIndex {
    pub chapters: Vec<ReaderChapterRef>,
    pub finished: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderChapterRef {
    pub label: String,
    pub title: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
}
