use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub database_url: String,
    pub media_dir: PathBuf,
    pub log_dir: PathBuf,
    pub mrv_dist_dir: PathBuf,
    pub cookie_secure: bool,
    pub trust_proxy: bool,
    pub public_base_url: String,
}

fn env_flag(name: &str) -> bool {
    matches!(
        env::var(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}

impl Config {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        Self {
            bind: env::var("BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_string()),
            database_url: env::var("DATABASE_URL")
                .unwrap_or_else(|_| "sqlite://data/site.db".to_string()),
            media_dir: PathBuf::from(
                env::var("MEDIA_DIR").unwrap_or_else(|_| "data/media".to_string()),
            ),
            log_dir: PathBuf::from(env::var("LOG_DIR").unwrap_or_else(|_| "data/logs".to_string())),
            mrv_dist_dir: PathBuf::from(
                env::var("MRV_DIST_DIR").unwrap_or_else(|_| "../GLM_0.2.0/dist".to_string()),
            ),
            cookie_secure: env_flag("COOKIE_SECURE"),
            trust_proxy: env_flag("TRUST_PROXY"),
            public_base_url: env::var("PUBLIC_BASE_URL")
                .unwrap_or_default()
                .trim()
                .trim_end_matches('/')
                .to_string(),
        }
    }
}
