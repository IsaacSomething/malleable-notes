//! Filesystem layout of the app's home folder and first-run extraction of the
//! embedded default UI.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use include_dir::{include_dir, Dir};
use sha2::{Digest, Sha256};

/// The seed UI shipped inside the binary. Extracted to `<home>/ui` on first run
/// and used again by "Reset to default UI".
pub static DEFAULT_UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../default-ui");

/// Environment variable that overrides the home folder (used by tests and for
/// running several isolated instances).
pub const HOME_ENV: &str = "MALLEABLE_NOTES_HOME";

/// A file in `ui/` saying which default interface this one started from, so that a later release can
/// tell. It is part of every version, so Undo, Restore and Reset carry it along with the files it
/// describes. The dot keeps it from `ui://` and from the app's file tools. An interface without one
/// was installed before the first release.
pub const DEFAULT_UI_STAMP: &str = ".default-ui.json";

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
    write_dir(&DEFAULT_UI, dest)?;
    // Last, so that a half-written interface does not claim to be a whole one.
    let stamp = dest.join(DEFAULT_UI_STAMP);
    std::fs::write(&stamp, default_ui_stamp()).with_context(|| format!("writing {}", stamp.display()))
}

/// What [`DEFAULT_UI_STAMP`] says for the default in this build: the release it came with, and a
/// fingerprint of its files, which also tells apart two builds with the same release number.
pub fn default_ui_stamp() -> String {
    let mut files = Vec::new();
    collect_files(&DEFAULT_UI, &mut files);
    stamp_text(env!("CARGO_PKG_VERSION"), &fingerprint(files))
}

fn stamp_text(release: &str, files: &str) -> String {
    let stamp = serde_json::json!({ "release": release, "files": files });
    format!("{stamp}\n")
}

/// What a [`DEFAULT_UI_STAMP`] file says, read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub release: String,
    /// The fingerprint of the default's files.
    pub files: String,
}

impl Stamp {
    /// `None` for anything that is not a stamp the app wrote.
    pub fn parse(text: &[u8]) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_slice(text).ok()?;
        let release = value.get("release")?.as_str()?.to_string();
        let files = value.get("files")?.as_str()?.to_string();
        (files.len() == 64 && files.bytes().all(|b| b.is_ascii_hexdigit())).then_some(Self { release, files })
    }
}

/// A default interface: the one in this build, or (in tests) any other.
pub struct DefaultUi {
    pub release: String,
    /// What [`DEFAULT_UI_STAMP`] calls `files`.
    pub fingerprint: String,
    /// Each file's path (with `/`) and contents.
    pub files: Vec<(String, Vec<u8>)>,
}

impl DefaultUi {
    /// The default interface compiled into this build.
    pub fn embedded() -> Self {
        let mut files = Vec::new();
        collect_files(&DEFAULT_UI, &mut files);
        Self::new(env!("CARGO_PKG_VERSION"), files.into_iter().map(|(path, text)| (path, text.to_vec())).collect())
    }

    pub fn new(release: &str, files: Vec<(String, Vec<u8>)>) -> Self {
        let fingerprint = fingerprint(files.iter().map(|(path, text)| (path.clone(), text.as_slice())).collect());
        Self { release: release.to_string(), fingerprint, files }
    }

    /// The text of its [`DEFAULT_UI_STAMP`].
    pub fn stamp(&self) -> String {
        stamp_text(&self.release, &self.fingerprint)
    }
}

fn collect_files<'a>(dir: &Dir<'a>, out: &mut Vec<(String, &'a [u8])>) {
    for file in dir.files() {
        out.push((file.path().to_string_lossy().replace('\\', "/"), file.contents()));
    }
    for sub in dir.dirs() {
        collect_files(sub, out);
    }
}

/// SHA-256 of the names and contents, whatever order they come in. CRLF counts as LF: which of the
/// two a file has depends on how git checked it out on the machine that built the app.
pub(crate) fn fingerprint(mut files: Vec<(String, &[u8])>) -> String {
    files.sort();
    let mut hash = Sha256::new();
    for (path, contents) in files {
        let text: Vec<u8> = contents
            .iter()
            .enumerate()
            .filter(|&(i, &byte)| !(byte == b'\r' && contents.get(i + 1) == Some(&b'\n')))
            .map(|(_, &byte)| byte)
            .collect();
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(&text);
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_installation_says_what_it_started_from() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        assert!(paths.ensure().unwrap());
        let text = std::fs::read_to_string(paths.ui_dir.join(DEFAULT_UI_STAMP)).unwrap();
        let stamp: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(stamp["release"], env!("CARGO_PKG_VERSION"));
        assert_eq!(stamp["files"].as_str().unwrap().len(), 64);

        // It is in the first version, and the app's file tools can't touch it.
        crate::snapshot::Snapshots::open_or_init(&paths.ui_dir).unwrap();
        let repo = git2::Repository::open(&paths.ui_dir).unwrap();
        let first = repo.head().unwrap().peel_to_tree().unwrap();
        assert!(first.get_path(Path::new(DEFAULT_UI_STAMP)).is_ok());
        assert!(crate::jail::normalize(DEFAULT_UI_STAMP).is_err());

        // Starting again leaves an existing interface, and what it says, alone.
        std::fs::write(paths.ui_dir.join(DEFAULT_UI_STAMP), "older").unwrap();
        assert!(!paths.ensure().unwrap());
        assert_eq!(std::fs::read_to_string(paths.ui_dir.join(DEFAULT_UI_STAMP)).unwrap(), "older");
    }

    #[test]
    fn the_fingerprint_follows_the_files_not_the_line_endings() {
        let of = |files: &[(&str, &'static str)]| {
            fingerprint(files.iter().map(|&(name, text)| (name.to_string(), text.as_bytes())).collect())
        };
        let base = of(&[("a", "one\ntwo\n"), ("b", "x")]);
        assert_eq!(of(&[("b", "x"), ("a", "one\r\ntwo\r\n")]), base);
        assert_ne!(of(&[("a", "one\ntwo!\n"), ("b", "x")]), base);
        assert_ne!(of(&[("a", "one\ntwo\n"), ("c", "x")]), base);
        // A lone carriage return is part of the text.
        assert_ne!(of(&[("a", "one\rtwo\n"), ("b", "x")]), base);
    }
}
