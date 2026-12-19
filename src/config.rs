use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub database_url: String,
    pub media_dir: PathBuf,
    pub mrv_dist_dir: PathBuf,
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
            mrv_dist_dir: PathBuf::from(
                env::var("MRV_DIST_DIR").unwrap_or_else(|_| "../GLM_0.2.0/dist".to_string()),
            ),
        }
    }
}
