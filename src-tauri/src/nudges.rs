//! Housekeeping nudges appended to UI write results.
//!
//! An agent starts every session with no memory of the code it wrote last
//! time, so the app keeps the UI easy to re-learn: `index.html` stays a thin
//! shell, each feature lives in `features/<name>/`, files stay small, and
//! `FEATURES.md` is an up-to-date map. These checks tell the agent, in the
//! tool result it is already reading, when it is drifting from that.
//!
//! They are advice, not errors: nothing is rejected.

use std::path::Path;

/// Longest a JS/CSS/HTML file should get before it is worth splitting.
pub const MAX_LINES: usize = 300;
/// `index.html` is only a shell; it should stay far smaller than that.
pub const MAX_INDEX_LINES: usize = 60;
pub const MAX_INDEX_BYTES: usize = 6_000;
/// The map the agent maintains.
pub const MAP_FILE: &str = "FEATURES.md";
/// At most this many nudges per result, so the important ones aren't buried.
const MAX_NUDGES: usize = 4;

fn extension(path: &str) -> String {
    path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn split_hint(ext: &str) -> &'static str {
    match ext {
        "css" => "Move each feature's rules into features/<name>/<name>.css and keep shared design tokens in core/theme.css.",
        "js" | "mjs" => "Split it by responsibility, for example one file per feature in features/<name>/.",
        _ => "Move each feature's markup into that feature's own folder.",
    }
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        p.is_file() || (p.is_dir() && has_files(&p))
    })
}

/// Names of the `features/<name>/` folders that exist (and aren't empty).
fn feature_dirs(ui_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(ui_dir.join("features"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir() && has_files(&e.path()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// Feature names the map mentions as `features/<name>`.
fn mentioned_features(map: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, _) in map.match_indices("features/") {
        let name: String = map[i + "features/".len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Nudges for a UI file that was just written (or deleted) at `written`.
pub fn check(ui_dir: &Path, written: &str) -> Vec<String> {
    let mut out = Vec::new();
    let ext = extension(written);
    let is_code = matches!(ext.as_str(), "js" | "mjs" | "css" | "html" | "htm");
    let is_index = written.eq_ignore_ascii_case("index.html");

    if is_code && !written.starts_with("vendor/") {
        if let Ok(text) = std::fs::read_to_string(ui_dir.join(written)) {
            let lines = text.lines().count();
            if is_index {
                if lines > MAX_INDEX_LINES || text.len() > MAX_INDEX_BYTES {
                    out.push(format!(
                        "index.html is {lines} lines ({} KB). It should stay a thin shell of at most {MAX_INDEX_LINES} lines: move markup, styles and scripts into features/<name>/ and register them (see FEATURES.md).",
                        text.len() / 1024
                    ));
                }
            } else if lines > MAX_LINES {
                out.push(format!(
                    "{written} is {lines} lines (aim for under {MAX_LINES}). {}",
                    split_hint(&ext)
                ));
            }
        }
        if !written.contains('/') && !is_index && matches!(ext.as_str(), "js" | "mjs" | "css") {
            out.push(format!(
                "{written} is at the top level. Put feature code in features/<name>/ (shared code in core/) so index.html stays thin."
            ));
        }
    }

    // The map must describe the features that exist.
    let dirs = feature_dirs(ui_dir);
    match std::fs::read_to_string(ui_dir.join(MAP_FILE)) {
        Err(_) => out.push(format!(
            "{MAP_FILE} is missing. Create it: a short map of the features (files, slot, data fields, events). It is how you will find your way next session."
        )),
        Ok(map) => {
            let known = mentioned_features(&map);
            let missing: Vec<&String> = dirs.iter().filter(|d| !known.contains(d)).collect();
            if !missing.is_empty() {
                let list = missing.iter().take(3).map(|d| format!("features/{d}/")).collect::<Vec<_>>().join(", ");
                out.push(format!("{MAP_FILE} has no entry for {list}. Add one (update it once, at the end of your change)."));
            }
            let stale: Vec<&String> = known.iter().filter(|k| !dirs.contains(k)).collect();
            if !stale.is_empty() {
                let list = stale.iter().take(3).map(|d| format!("features/{d}/")).collect::<Vec<_>>().join(", ");
                out.push(format!("{MAP_FILE} still mentions {list}, which no longer exists. Remove or fix the entry."));
            }
        }
    }
    out.truncate(MAX_NUDGES);
    out
}

/// The text appended to a tool result, or an empty string.
pub fn render(nudges: &[String]) -> String {
    if nudges.is_empty() {
        return String::new();
    }
    let items: String = nudges.iter().map(|n| format!("\n- {n}")).collect();
    format!("\n\nHousekeeping (not errors, but please do these before you finish):{items}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feature folder with one file in it (empty folders don't count).
    fn feature(d: &tempfile::TempDir, name: &str) {
        std::fs::create_dir_all(d.path().join("features").join(name)).unwrap();
        std::fs::write(d.path().join("features").join(name).join("x.js"), "// x\n").unwrap();
    }

    fn ui() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(MAP_FILE), "# Map\n\n## features/notes/\nthe notes feature\n").unwrap();
        feature(&d, "notes");
        d
    }

    fn lines(n: usize) -> String {
        "x\n".repeat(n)
    }

    #[test]
    fn healthy_ui_gets_no_nudges() {
        let d = ui();
        std::fs::write(d.path().join("index.html"), lines(30)).unwrap();
        std::fs::write(d.path().join("features/notes/notes.js"), lines(120)).unwrap();
        assert!(check(d.path(), "index.html").is_empty());
        assert!(check(d.path(), "features/notes/notes.js").is_empty());
        assert_eq!(render(&[]), "");
    }

    #[test]
    fn big_files_are_flagged_with_a_way_out() {
        let d = ui();
        std::fs::write(d.path().join("features/notes/notes.css"), lines(MAX_LINES + 5)).unwrap();
        let n = check(d.path(), "features/notes/notes.css");
        assert_eq!(n.len(), 1);
        assert!(n[0].contains("305 lines") && n[0].contains("core/theme.css"), "{n:?}");

        // Exactly at the limit is fine.
        std::fs::write(d.path().join("features/notes/notes.js"), lines(MAX_LINES)).unwrap();
        assert!(check(d.path(), "features/notes/notes.js").is_empty());
    }

    #[test]
    fn index_html_must_stay_thin() {
        let d = ui();
        std::fs::write(d.path().join("index.html"), lines(MAX_INDEX_LINES + 1)).unwrap();
        let n = check(d.path(), "index.html");
        assert!(n[0].contains("thin shell"), "{n:?}");
        // Few but very long lines are also too much markup.
        std::fs::write(d.path().join("index.html"), format!("{}\n", "y".repeat(MAX_INDEX_BYTES + 1))).unwrap();
        assert!(check(d.path(), "index.html")[0].contains("thin shell"));
    }

    #[test]
    fn top_level_feature_files_are_flagged_but_vendor_is_not() {
        let d = ui();
        std::fs::write(d.path().join("kanban.js"), lines(10)).unwrap();
        let n = check(d.path(), "kanban.js");
        assert!(n[0].contains("top level"), "{n:?}");
        std::fs::create_dir_all(d.path().join("vendor")).unwrap();
        std::fs::write(d.path().join("vendor/alpine.min.js"), lines(5000)).unwrap();
        assert!(check(d.path(), "vendor/alpine.min.js").is_empty());
    }

    #[test]
    fn the_map_is_checked_against_the_folders() {
        let d = ui();
        // Missing map.
        std::fs::remove_file(d.path().join(MAP_FILE)).unwrap();
        assert!(check(d.path(), "features/notes/notes.js")[0].contains("FEATURES.md is missing"));
        // A new feature without an entry.
        std::fs::write(d.path().join(MAP_FILE), "see features/notes/\n").unwrap();
        feature(&d, "kanban");
        let n = check(d.path(), "features/kanban/kanban.js");
        assert_eq!(n.len(), 1);
        assert!(n[0].contains("no entry for features/kanban/"), "{n:?}");
        // Documented: quiet again. A placeholder like features/<name>/ is ignored.
        std::fs::write(d.path().join(MAP_FILE), "features/notes/ features/kanban/ and features/<name>/ in general").unwrap();
        assert!(check(d.path(), "features/kanban/kanban.js").is_empty());
        // A deleted feature that the map still lists (an emptied folder counts as gone).
        std::fs::remove_file(d.path().join("features/kanban/x.js")).unwrap();
        let n = check(d.path(), "features/kanban/kanban.js");
        assert!(n[0].contains("still mentions features/kanban/"), "{n:?}");
    }

    #[test]
    fn render_formats_a_block_that_is_clearly_not_an_error() {
        let text = render(&["one".into(), "two".into()]);
        assert!(text.starts_with("\n\nHousekeeping (not errors"));
        assert!(text.contains("\n- one\n- two"));
        assert!(!text.contains("ACTION REQUIRED"));
    }

    #[test]
    fn nudges_are_capped() {
        let d = ui();
        std::fs::write(d.path().join(MAP_FILE), "nothing").unwrap();
        for i in 0..10 {
            feature(&d, &format!("f{i}"));
        }
        std::fs::write(d.path().join("big.css"), lines(MAX_LINES + 1)).unwrap();
        assert!(check(d.path(), "big.css").len() <= MAX_NUDGES);
    }
}
