use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

const LOG_FILE_NAME: &str = "manga-site.log";
const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
const MAX_ROTATED_FILES: usize = 3;

struct RotatingFileInner {
    dir: PathBuf,
    file: File,
    size: u64,
}

impl RotatingFileInner {
    fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(LOG_FILE_NAME);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            dir: dir.to_path_buf(),
            file,
            size,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        for idx in (1..MAX_ROTATED_FILES).rev() {
            let src = self.dir.join(format!("{LOG_FILE_NAME}.{idx}"));
            let dst = self.dir.join(format!("{LOG_FILE_NAME}.{}", idx + 1));
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let active = self.dir.join(LOG_FILE_NAME);
        let first = self.dir.join(format!("{LOG_FILE_NAME}.1"));
        if active.exists() {
            let _ = fs::rename(&active, &first);
        }
        self.file = OpenOptions::new().create(true).append(true).open(&active)?;
        self.size = 0;
        Ok(())
    }

    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<()> {
        if self.size + buf.len() as u64 > MAX_LOG_BYTES {
            let _ = self.file.flush();
            let _ = self.rotate();
        }
        self.file.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(())
    }
}

#[derive(Clone)]
pub struct DualLogMakeWriter {
    file: Arc<Mutex<RotatingFileInner>>,
}

pub struct DualLogWriter {
    file: Arc<Mutex<RotatingFileInner>>,
}

impl Write for DualLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stdout().write_all(buf);
        if let Ok(mut inner) = self.file.lock() {
            let _ = inner.write_bytes(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stdout().flush();
        if let Ok(mut inner) = self.file.lock() {
            let _ = inner.file.flush();
        }
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for DualLogMakeWriter {
    type Writer = DualLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        DualLogWriter {
            file: self.file.clone(),
        }
    }
}

pub fn init_logging(log_dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let inner = RotatingFileInner::open(log_dir)?;
    let log_path = log_dir.join(LOG_FILE_NAME);
    let writer = DualLogMakeWriter {
        file: Arc::new(Mutex::new(inner)),
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("manga_site=info,tower_http=info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .init();
    Ok(log_path)
}
