//! The app's own log, and what it says when it can't start.
//!
//! The release build has no console, so the log is also written to `<data folder>/app.log` (to the
//! temporary folder if that can't be done), for a user to send. A failed start also puts up a message box.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const NAME: &str = "app.log";
const TEMP_NAME: &str = "malleable-notes.log";
/// Past this the log is renamed to `*.old.log` (replacing the one before) and begun again.
const MAX_BYTES: u64 = 1024 * 1024;
/// Not `RUST_LOG`: a developer's `trace` includes interface code and notes, and this file gets sent.
const IN_FILE: &str = "warn,malleable_notes_lib=info";

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
}

impl LogFile {
    fn open(path: PathBuf, max: u64) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self { path, file, size, max })
    }

    fn begin_again(&mut self) {
        let _ = std::fs::rename(&self.path, self.path.with_extension("old.log"));
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&self.path) {
            self.file = file;
        }
        self.size = 0;
    }
}

impl Write for LogFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + buf.len() as u64 > self.max {
            self.begin_again();
        }
        let written = self.file.write(buf)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Start logging, to the console as `RUST_LOG` says and to a file, and watch for crashes.
pub fn init(home: Option<&Path>) {
    let console = tracing_subscriber::fmt::layer().with_filter(
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,malleable_notes_lib=debug".into()),
    );
    let file = home
        .and_then(|home| LogFile::open(home.join(NAME), MAX_BYTES).ok())
        .or_else(|| LogFile::open(std::env::temp_dir().join(TEMP_NAME), MAX_BYTES).ok());
    let to_file = file.map(|file| {
        let _ = LOG_PATH.set(file.path.clone());
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .with_filter(EnvFilter::new(IN_FILE))
    });
    let _ = tracing_subscriber::registry().with(console).with(to_file).try_init();
    tracing::info!("Malleable Notes {} starting", env!("CARGO_PKG_VERSION"));
    watch_for_crashes();
}

/// A panic is written to the log. One on the main thread before the window is up is also shown: it
/// would otherwise end the app without a word.
fn watch_for_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        usual(panic);
        if !STARTED.load(Ordering::SeqCst) && std::thread::current().name() == Some("main") {
            start_failed(&panic.to_string());
        }
        tracing::error!("crashed: {panic}");
    }));
}

/// The window is up: from here a crash is only logged.
pub fn started() {
    STARTED.store(true, Ordering::SeqCst);
}

/// Say why the app could not start, in the log and in a message box, and end it.
pub fn start_failed(why: &str) -> ! {
    tracing::error!("could not start: {why}");
    let details = LOG_PATH.get().map(|p| format!("\n\nDetails are in {}", p.display())).unwrap_or_default();
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Malleable Notes")
        .set_description(format!("Malleable Notes could not start.\n\n{why}{details}"))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    std::process::exit(1);
}

/// An address as it may be logged: where it points, not what it carries. A page picks these, and
/// could have put note text in one.
pub fn site(url: &tauri::Url) -> String {
    match url.host_str() {
        Some(host) => format!("{}://{host}", url.scheme()),
        None => format!("{}:", url.scheme()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_begins_again_when_it_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.log");
        let mut log = LogFile::open(path.clone(), 10).unwrap();
        log.write_all(b"12345678").unwrap();
        log.write_all(b"abc").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        assert_eq!(std::fs::read(dir.path().join("app.old.log")).unwrap(), b"12345678");

        // Opened again it is added to, and it knows how full it already is.
        drop(log);
        let mut log = LogFile::open(path.clone(), 10).unwrap();
        log.write_all(b"defg").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdefg");
        log.write_all(b"hijk").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hijk");
    }

    #[test]
    fn an_address_is_logged_without_what_it_carries() {
        let url = tauri::Url::parse("https://example.com/a?note=secret#more").unwrap();
        assert_eq!(site(&url), "https://example.com");
        assert_eq!(site(&tauri::Url::parse("data:text/plain,secret").unwrap()), "data:");
    }
}
