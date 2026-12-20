use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

pub async fn init_pool(database_url: &str) -> Result<SqlitePool, Box<dyn std::error::Error>> {
    if let Some(file_part) = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))
    {
        let clean = file_part.split('?').next().unwrap_or(file_part);
        if !clean.is_empty() && clean != ":memory:" {
            if let Some(parent) = Path::new(clean).parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
        }
    }

    let opts = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationMode {
    Open,
    Approval,
    Invite,
    Closed,
}

impl RegistrationMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "approval" => Self::Approval,
            "invite" => Self::Invite,
            "closed" => Self::Closed,
            _ => Self::Open,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Approval => "approval",
            Self::Invite => "invite",
            Self::Closed => "closed",
        }
    }
}

pub async fn get_setting_strict(
    pool: &SqlitePool,
    key: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>("SELECT value FROM site_settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await
}

pub async fn get_setting(pool: &SqlitePool, key: &str, default: &str) -> String {
    match get_setting_strict(pool, key).await {
        Ok(Some(val)) => val,
        Ok(None) => default.to_string(),
        Err(err) => {
            tracing::error!("Ошибка чтения настройки '{key}' из БД: {err}");
            default.to_string()
        }
    }
}

pub async fn set_setting(pool: &SqlitePool, key: &str, value: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_registration_mode(pool: &SqlitePool) -> RegistrationMode {
    match get_setting_strict(pool, "registration_mode").await {
        Ok(Some(raw)) => RegistrationMode::parse(&raw),
        Ok(None) => RegistrationMode::Open,
        Err(err) => {
            // Fail-closed: при сбое БД не открываем свободную регистрацию.
            tracing::error!("Ошибка чтения registration_mode (fail-closed -> closed): {err}");
            RegistrationMode::Closed
        }
    }
}
