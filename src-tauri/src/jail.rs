//! Path jail for the mutable UI folder. Every path coming from the WebView
//! protocol handler or an MCP tool goes through [`resolve`].

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::paths::ERRORS_LOG;

#[derive(Debug, thiserror::Error)]
pub enum JailError {
    #[error("path is empty")]
    Empty,
    #[error("path {0:?} is not allowed: {1}")]
    Forbidden(String, &'static str),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

const RESERVED_WIN: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Files that command-line AIs read as their own settings or instructions, besides everything
/// whose name starts with '.' (`.claude`, `.mcp.json`, `.gemini`, `.codex`, `.env`). Those AIs are
/// started in the UI folder, and a settings file there can make one run any program
/// (`.claude/settings.json` does, as soon as Claude Code starts), so no AI may make one through the
/// app's tools, which are approved without asking.
const AGENT_FILES: &[&str] = &[
    "claude.md",
    "claude.local.md",
    "agents.md",
    "agents.override.md",
    "gemini.md",
    "opencode.json",
    "opencode.jsonc",
];

/// Lexically normalize a relative UI path to `a/b/c.ext` form, rejecting
/// anything that could escape the jail or address reserved files.
pub fn normalize(rel: &str) -> Result<String, JailError> {
    let forbid = |why| Err(JailError::Forbidden(rel.to_string(), why));
    let s = rel.trim().replace('\\', "/");
    if s.is_empty() {
        return Err(JailError::Empty);
    }
    if s.starts_with('/') {
        return forbid("absolute paths are not allowed");
    }
    if s.contains(':') {
        return forbid("':' (drive letters, streams) is not allowed");
    }
    let mut parts = Vec::new();
    for seg in s.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return forbid("'..' is not allowed"),
            _ => {}
        }
        if seg.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
            return forbid("invalid characters");
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return forbid("segments may not end with '.' or ' '");
        }
        let stem = seg.split('.').next().unwrap_or("").to_ascii_lowercase();
        if RESERVED_WIN.contains(&stem.as_str()) {
            return forbid("reserved device name");
        }
        if seg.eq_ignore_ascii_case(".git") {
            return forbid("the .git folder is managed by the app");
        }
        if seg.starts_with('.') {
            return forbid("names starting with '.' are not allowed");
        }
        if AGENT_FILES.iter().any(|f| seg.eq_ignore_ascii_case(f)) {
            return forbid("AI settings and instruction files are not allowed (FEATURES.md is the place for notes about the UI)");
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(JailError::Empty);
    }
    let joined = parts.join("/");
    if joined.eq_ignore_ascii_case(ERRORS_LOG) {
        return forbid("the error log is managed by the app");
    }
    Ok(joined)
}

/// Resolve `rel` inside `root`. Existing paths are canonicalized and must stay
/// inside the canonical root (this catches symlink escapes); for new paths
/// the deepest existing ancestor is checked instead.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, JailError> {
    let norm = normalize(rel)?;
    let croot = dunce::canonicalize(root)?;
    let candidate = croot.join(&norm);
    let mut probe = candidate.as_path();
    loop {
        if probe.symlink_metadata().is_ok() {
            let real = dunce::canonicalize(probe)?;
            let Ok(inside) = real.strip_prefix(&croot) else {
                return Err(JailError::Forbidden(
                    rel.to_string(),
                    "resolves outside the UI folder",
                ));
            };
            // A path can lead somewhere its words don't say: through a link, or through the second,
            // short name Windows gives a file ("GIT~1" for ".git"). Check what is really there.
            if !inside.as_os_str().is_empty() {
                normalize(&inside.to_string_lossy())?;
            }
            break;
        }
        match probe.parent() {
            Some(p) => probe = p,
            None => break,
        }
    }
    Ok(candidate)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub modified: String,
}

/// List regular files under `root` (no symlinks, no `.git`, no error log).
pub fn list_files(root: &Path) -> std::io::Result<Vec<FileEntry>> {
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<FileEntry>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.path().symlink_metadata()?;
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap_or(&entry.path())
            .to_string_lossy()
            .replace('\\', "/");
        if rel.eq_ignore_ascii_case(".git") || rel.eq_ignore_ascii_case(ERRORS_LOG) {
            continue;
        }
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk(root, &entry.path(), out)?;
        } else if meta.is_file() {
            let modified = meta
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
                .unwrap_or_default();
            out.push(FileEntry {
                path: rel,
                size: meta.len(),
                modified,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize("./a//b\\c.css").unwrap(), "a/b/c.css");
        assert_eq!(normalize("index.html").unwrap(), "index.html");
    }

    #[test]
    fn rejects_escapes_and_reserved() {
        for bad in [
            "../x",
            "a/../../x",
            "/etc/passwd",
            "C:/Windows/x",
            "C:x",
            "file.txt:stream",
            ".git/config",
            ".GIT/HEAD",
            "runtime_errors.log",
            "con.txt",
            "a/NUL",
            "a/b.",
            "",
            "./",
            "a?b",
        ] {
            assert!(normalize(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn rejects_files_that_a_command_line_ai_would_obey() {
        for bad in [
            ".claude/settings.json",
            ".Claude/settings.local.json",
            ".mcp.json",
            "features/x/.claude/commands/y.md",
            ".gemini/settings.json",
            ".codex/config.toml",
            ".env",
            "CLAUDE.md",
            "features/x/Claude.md",
            "CLAUDE.local.md",
            "AGENTS.md",
            "AGENTS.override.md",
            "features/x/agents.OVERRIDE.md",
            "GEMINI.md",
            "opencode.json",
            "features/.git/config",
        ] {
            assert!(normalize(bad).is_err(), "{bad:?} should be rejected");
        }
        for fine in ["FEATURES.md", "vendor/LIBRARIES.md", "features/claude/claude.js", "a/agents.css"] {
            assert!(normalize(fine).is_ok(), "{fine:?} should be allowed");
        }
    }

    #[test]
    fn rejects_a_reserved_folder_reached_by_another_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/HEAD"), "x").unwrap();
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        // Windows short names, where the drive makes them.
        for (short, rest) in [("GIT~1", "HEAD"), ("CLAUDE~1", "settings.json")] {
            if !dir.path().join(short).exists() {
                eprintln!("skipping {short}: this drive makes no short names");
                continue;
            }
            let rel = format!("{short}/{rest}");
            assert!(resolve(dir.path(), &rel).is_err(), "{rel:?} should be rejected");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join(".claude"), dir.path().join("plain")).unwrap();
            assert!(resolve(dir.path(), "plain/settings.json").is_err());
        }
    }

    #[test]
    fn resolves_new_and_existing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "x").unwrap();
        let p = resolve(dir.path(), "index.html").unwrap();
        assert!(p.ends_with("index.html"));
        let new = resolve(dir.path(), "views/kanban/board.js").unwrap();
        assert!(new.starts_with(dunce::canonicalize(dir.path()).unwrap()));
    }

    #[test]
    fn rejects_symlink_escape() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "s").unwrap();
        let root = tempfile::tempdir().unwrap();
        let link = root.path().join("link");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(outside.path(), &link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
        if !made {
            eprintln!("skipping: cannot create symlink/junction here");
            return;
        }
        assert!(resolve(root.path(), "link/secret.txt").is_err());
        assert!(resolve(root.path(), "link/new.txt").is_err());
        assert!(list_files(root.path()).unwrap().is_empty());
    }

    #[test]
    fn lists_files_without_git_or_log() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/HEAD"), "x").unwrap();
        std::fs::write(dir.path().join(ERRORS_LOG), "x").unwrap();
        std::fs::create_dir_all(dir.path().join("vendor")).unwrap();
        std::fs::write(dir.path().join("vendor/a.js"), "abc").unwrap();
        let files = list_files(dir.path()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "vendor/a.js");
        assert_eq!(files[0].size, 3);
    }
}
