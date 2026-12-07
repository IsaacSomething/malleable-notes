//! Filesystem layout of the app's home folder and first-run extraction of the
//! embedded default UI.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use include_dir::{include_dir, Dir};

/// The seed UI shipped inside the binary. Extracted to `<home>/ui` on first run
/// and used again by "Reset to default UI".
pub static DEFAULT_UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../default-ui");

/// Environment variable that overrides the home folder (used by tests and for
/// running several isolated instances).
pub const HOME_ENV: &str = "MALLEABLE_NOTES_HOME";

/// Name of the error log inside `ui/`. Never served, written or committed.
pub const ERRORS_LOG: &str = "runtime_errors.log";
/// Environment variable that hands the AI panel's agent the key to say it is that (`mcp::socket`).
pub const PANEL_ENV: &str = "MALLEABLE_NOTES_PANEL";

#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub ui_dir: PathBuf,
    pub db_path: PathBuf,
    pub config_path: PathBuf,
    pub token_path: PathBuf,
    /// API keys for AI providers (kept out of `config.toml` on purpose).
    pub secrets_path: PathBuf,
    pub errors_log: PathBuf,
}

impl Paths {
    /// Resolve the home folder: `$MALLEABLE_NOTES_HOME` or `~/.malleable-notes`.
    pub fn resolve() -> Result<Self> {
        let home = match std::env::var_os(HOME_ENV) {
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ => dirs::home_dir()
                .context("could not determine the user's home directory")?
                .join(".malleable-notes"),
        };
        Ok(Self::at(home))
    }

    pub fn at(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let ui_dir = home.join("ui");
        Self {
            db_path: home.join("notes.db"),
            config_path: home.join("config.toml"),
            token_path: home.join("mcp-token"),
            secrets_path: home.join("secrets.toml"),
            // Not in `ui/`: a command-line agent is started there and reads what it likes in it,
            // and a page's errors can quote the notes (see `redact`).
            errors_log: home.join(ERRORS_LOG),
            ui_dir,
            home,
        }
    }

    /// Create the home folder and extract the default UI if `ui/` is missing.
    /// Returns `true` when the UI was freshly extracted.
    pub fn ensure(&self) -> Result<bool> {
        std::fs::create_dir_all(&self.home)
            .with_context(|| format!("creating {}", self.home.display()))?;
        // The log used to be written in `ui/`.
        let _ = std::fs::remove_file(self.ui_dir.join(ERRORS_LOG));
        if self.ui_dir.exists() {
            return Ok(false);
        }
        extract_default_ui(&self.ui_dir)?;
        Ok(true)
    }
}

/// Write every file of the embedded default UI below `dest`, overwriting.
pub fn extract_default_ui(dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    write_dir(&DEFAULT_UI, dest)
}

fn write_dir(dir: &Dir<'_>, dest: &Path) -> Result<()> {
    for file in dir.files() {
        let target = dest.join(file.path());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, file.contents())
            .with_context(|| format!("writing {}", target.display()))?;
    }
    for sub in dir.dirs() {
        write_dir(sub, dest)?;
    }
    Ok(())
}

/// Base URL the mutable UI is served from. WebView2 (Windows) and Android map
/// custom schemes to `http://<scheme>.localhost/`.
pub fn ui_base_url() -> &'static str {
    if cfg!(any(windows, target_os = "android")) {
        "http://ui.localhost/"
    } else {
        "ui://localhost/"
    }
}

/// Local-socket name used by the stdio MCP bridge to reach the running app.
pub fn socket_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".into());
    let user: String = user
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    // Include a hash of the home folder so isolated instances (tests, a custom
    // MALLEABLE_NOTES_HOME) don't collide with the user's main instance.
    let home = Paths::resolve().map(|p| p.home).unwrap_or_default();
    let mut h: u32 = 2166136261;
    for b in home.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    format!("malleable-notes-{user}-{h:08x}.sock")
}
