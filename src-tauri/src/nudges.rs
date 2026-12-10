//! Housekeeping nudges appended to UI write results.
//!
//! An agent starts every session with no memory of the code it wrote last
//! time, so the app keeps the UI easy to re-learn: `index.html` stays a thin
//! shell, each feature lives in `features/<name>/`, files stay small, and
//! `FEATURES.md` is an up-to-date map. These checks tell the agent, in the
//! tool result it is already reading, when it is drifting from that.
//!
//! The same channel warns about layout that hides the status bar (the user's way back to
//! the AI panel): a solid `position: fixed; inset: 0` box, or `100vh` / `100vw` sizes. And it
//! warns when a restyle would leave out one of the three themes (light, dark, reading): a token
//! file without the reading theme or without dark values, hard-coded colours in a feature's CSS,
//! or `prefers-color-scheme` in a feature. And when a page reads aloud or listens with the browser's own
//! engines (`speechSynthesis`, `SpeechRecognition`) instead of the models the user attached
//! (`notesApi.speak`, `notesApi.transcribe`); that nudge says what is attached right now.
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

/// `text` lower-cased with all white space removed, for crude pattern checks.
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase()
}

/// The declarations of every rule in `text` (a stylesheet, a `<style>` block or markup with
/// inline `style="…"`), lower-cased with all white space removed: `position:fixed`. Crude on
/// purpose; it only has to recognise a few patterns.
fn rules(text: &str) -> Vec<Vec<String>> {
    squash(text)
        .split('}')
        .map(|rule| {
            rule.split(|c: char| matches!(c, '{' | ';' | '"' | '\''))
                .map(str::to_string)
                .collect::<Vec<String>>()
        })
        .collect()
}

/// A solid box pinned to all four sides of the window. Fixed positioning is measured from the
/// window, not from the page area (below the title bar, beside the AI panel, above the status
/// bar), so a full-page view built this way hides the status bar and slides under the title bar.
/// A translucent backdrop behind a dialog, or a drawer pinned to three sides, is not this.
fn covers_the_window(rule: &[String]) -> bool {
    let has = |d: &str| rule.iter().any(|x| x == d);
    let pinned = has("position:fixed")
        && (has("inset:0") || has("inset:0px") || (has("top:0") && has("right:0") && has("bottom:0") && has("left:0")));
    let solid = rule.iter().any(|d| {
        d.strip_prefix("background:")
            .or_else(|| d.strip_prefix("background-color:"))
            .is_some_and(|v| !["rgba(", "hsla(", "transparent", "color-mix(", "none"].iter().any(|clear| v.contains(clear)))
    });
    pinned && solid
}

/// Sized as tall or wide as the window itself, which is more than the page area.
fn sized_to_the_window(rule: &[String]) -> bool {
    rule.iter().any(|d| matches!(d.as_str(), "height:100vh" | "min-height:100vh" | "width:100vw" | "min-width:100vw"))
}

/// Layout mistakes that hide the status bar or push the page out of its area. Listed first in
/// the nudges so the cap never drops them.
fn layout_nudges(written: &str, text: &str) -> Vec<String> {
    let rules = rules(text);
    let mut out = Vec::new();
    if rules.iter().any(|r| covers_the_window(r)) {
        out.push(format!(
            "{written} pins a solid box to the whole window (position: fixed; inset: 0). Fixed positioning is measured from the window, not the page area, so it covers the status bar (where the user gets back to the AI panel) and slides under the title bar and the AI panel. Put a full-page view in the `content` slot instead and keep the `overlay` slot for small floating things (a translucent dialog backdrop is fine). Never hide or cover the status bar."
        ));
    }
    if rules.iter().any(|r| sized_to_the_window(r)) {
        out.push(format!(
            "{written} sizes something with 100vh or 100vw. The app draws a title bar above the page and the AI panel beside it, so the page area is smaller than the window. Use height: 100% (or flex: 1; min-height: 0) and width: 100% instead; otherwise the page scrolls and the status bar is pushed out of sight."
        ));
    }
    out
}

/// The file that holds the design tokens (`core/theme.css` in the seed UI).
const THEME_FILE: &str = "core/theme.css";

/// A colour written out in a CSS value (already squashed and lower-cased), other than plain
/// black or white, which read the same in every theme. Values that use a token (`var(…)`,
/// even with a fallback) or a `url(…)` are not colours of their own.
fn hard_coded_color(value: &str) -> Option<String> {
    if value.contains("var(") || value.contains("url(") {
        return None;
    }
    for (i, _) in value.match_indices('#') {
        let hex: String = value[i + 1..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        if matches!(hex.len(), 3 | 4 | 6 | 8) && !matches!(hex.as_str(), "000" | "fff" | "000000" | "ffffff") {
            return Some(format!("#{hex}"));
        }
    }
    for func in ["rgb(", "rgba(", "hsl(", "hsla("] {
        if let Some(i) = value.find(func) {
            let rest = &value[i..];
            if rest.starts_with("rgba(0,0,0,")
                || rest.starts_with("rgb(0,0,0)")
                || rest.starts_with("rgba(255,255,255,")
                || rest.starts_with("rgb(255,255,255)")
            {
                continue;
            }
            let end = rest.find(')').map_or(rest.len(), |n| n + 1);
            return Some(rest[..end].to_string());
        }
    }
    None
}

/// The user switches between three themes (light, dark, reading), so a restyle has to cover all
/// of them. These catch the usual ways of not doing that: a token file with no reading theme or
/// no dark values, colours written straight into a feature's CSS, and `prefers-color-scheme` in a
/// feature (it ignores the theme the user picked).
fn theme_nudges(written: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    if extension(written) != "css" {
        return out;
    }
    if written == THEME_FILE {
        // Quotes dropped, so `[data-appearance="reading"]` and `[data-appearance=reading]` both match.
        let flat: String = squash(text).chars().filter(|c| *c != '"' && *c != '\'').collect();
        if !flat.contains("data-appearance=reading") {
            out.push(format!(
                "{written} has no :root[data-appearance=\"reading\"] block. The user switches between three themes (light, dark and reading), so give the reading theme its own values for every color token (a warm, light palette), not just light and dark."
            ));
        }
        let own_dark_rule = flat
            .split('}')
            .any(|rule| rule.contains("data-appearance=dark") && (rule.contains("{--") || rule.contains(";--")));
        if !(flat.contains("light-dark(") || flat.contains("prefers-color-scheme") || own_dark_rule) {
            out.push(format!(
                "{written} gives every color a single value, so light and dark look the same. The user switches between three themes: write each color token as light-dark(<light>, <dark>) and give the reading theme its values in :root[data-appearance=\"reading\"]."
            ));
        }
        return out;
    }
    if squash(text).contains("prefers-color-scheme") {
        out.push(format!(
            "{written} uses @media (prefers-color-scheme). That follows the operating system and ignores the theme the user picked in the UI menu. Use the tokens from {THEME_FILE} (they already follow the chosen theme) and put any per-theme values there."
        ));
    }
    let hard_coded = rules(text).iter().flatten().find_map(|decl| {
        let (property, value) = decl.split_once(':')?;
        if property.starts_with("--") || property.contains("shadow") || property.contains("filter") {
            return None; // a token being defined, or a shadow
        }
        hard_coded_color(value)
    });
    if let Some(color) = hard_coded {
        out.push(format!(
            "{written} hard-codes a color ({color}). It will look the same in all three themes (light, dark and reading). Use a token from {THEME_FILE} instead, and add a token there, with values for all three themes, if none fits."
        ));
    }
    out
}

/// The web's own notification API is not how this app notifies (see `reminders.rs`).
fn notification_nudges(written: &str, text: &str) -> Vec<String> {
    let flat = squash(text);
    if extension(written) == "css" || !(flat.contains("newnotification(") || flat.contains("notification.requestpermission")) {
        return Vec::new();
    }
    vec![format!(
        "{written} uses the web Notification API, which is not how this app notifies. Store the time in the item's meta.remind_at instead (notesApi.upsert): the app shows the desktop notification itself, even after a reload."
    )]
}

/// The speech models the user has attached on this computer (AI, Local Models), as far as a page's
/// code has to know: what to call each, or `None` while there is none.
#[derive(Debug, Clone, Default)]
pub struct Attached {
    /// The voice that reads aloud, such as "Kokoro, voice af_heart".
    pub speech: Option<String>,
    /// The speech-to-text model, such as "faster-whisper · medium".
    pub voice: Option<String>,
}

impl Attached {
    /// What is saved right now (the user can add or remove a model at any time, so this is read again for each use).
    pub fn of(ai: &crate::ai::AiSettings) -> Self {
        Attached {
            speech: crate::speech::status(&ai.speech()).map(|s| match s.voice {
                Some(voice) => format!("{}, voice {voice}", s.label),
                None => s.label,
            }),
            voice: crate::voice::status(&ai.voice()).map(|v| v.label),
        }
    }
}

/// A page that speaks or listens with the browser's own engines instead of the models the app offers.
///
/// An AI that is asked for a "read aloud" button reaches for `speechSynthesis` unless it was told otherwise,
/// and the rules that tell it (the guidelines' "Reading aloud" and "Speech to text") are far down a long
/// document that some agents cut off after about 2,000 characters. So the check is made here, on what
/// it wrote, and says what is attached right now. A file that also calls the app's own `notesApi.speak`
/// or `notesApi.transcribe` is left alone.
fn speech_nudges(written: &str, text: &str, attached: &Attached) -> Vec<String> {
    if extension(written) == "css" {
        return Vec::new();
    }
    let flat = squash(text);
    let mut out = Vec::new();
    if (flat.contains("speechsynthesis.speak(") || flat.contains("newspeechsynthesisutterance(")) && !flat.contains("notesapi.speak(") {
        let now = match &attached.speech {
            Some(what) => format!("The user has a voice attached on this computer ({what}): use it."),
            None => "The user can attach a voice that runs on this computer (AI, Local Models), and has none yet: build for it.".to_string(),
        };
        out.push(format!(
            "{written} reads aloud with the browser's own voice (speechSynthesis), the robotic system default. {now} Check `(await appStatus.get()).speech` when the page loads: when it is not null, speak with `notesApi.speak(text)`, which resolves to a WAV Blob to play with `new Audio(URL.createObjectURL(blob))` from the user's click (at most 5,000 characters a call: a paragraph at a time, the first one short, one call at a time). While it is null, draw the button disabled with a hint that a voice can be added under AI, Local Models, so it works as soon as one is added; don't fall back to speechSynthesis. Details: \"Reading aloud\" in the ui://guidelines resource."
        ));
    }
    if (flat.contains("newspeechrecognition(") || flat.contains("newwebkitspeechrecognition(")) && !flat.contains("notesapi.transcribe(") {
        let now = match &attached.voice {
            Some(what) => format!("The user has a speech-to-text model attached on this computer ({what}): use it."),
            None => "The user can attach a speech-to-text model that runs on this computer (AI, Local Models), and has none yet: build for it.".to_string(),
        };
        out.push(format!(
            "{written} listens with the browser's own speech recognition, which sends sound to an online service and does not work in this app. {now} Check `(await appStatus.get()).voice` when the page loads: when it is not null, record with getUserMedia, make a WAV and call `notesApi.transcribe(wavBlob)`, which resolves to the text. While it is null, draw the button disabled with a hint that a model can be added under AI, Local Models. Details: \"Speech to text\" in the ui://guidelines resource."
        ));
    }
    out
}

/// Nudges for a UI file that was just written (or deleted) at `written`, when no speech model is attached.
pub fn check(ui_dir: &Path, written: &str) -> Vec<String> {
    check_with(ui_dir, written, &Attached::default())
}

/// Nudges for a UI file that was just written (or deleted) at `written`, given what the user has attached.
pub fn check_with(ui_dir: &Path, written: &str, attached: &Attached) -> Vec<String> {
    let mut out = Vec::new();
    let ext = extension(written);
    let is_code = matches!(ext.as_str(), "js" | "mjs" | "css" | "html" | "htm");
    let is_index = written.eq_ignore_ascii_case("index.html");

    if is_code && !written.starts_with("vendor/") {
        if let Ok(text) = std::fs::read_to_string(ui_dir.join(written)) {
            out.extend(layout_nudges(written, &text));
            out.extend(speech_nudges(written, &text, attached));
            out.extend(theme_nudges(written, &text));
            out.extend(notification_nudges(written, &text));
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
    fn a_solid_full_window_box_is_flagged() {
        let d = ui();
        // The shape that hid the status bar: a "full-window board" in the overlay slot.
        let board = ".k-board {\n  position: fixed;\n  inset: 0;\n  display: flex;\n  background: var(--bg-primary);\n}\n";
        std::fs::write(d.path().join("features/notes/notes.css"), board).unwrap();
        let n = check(d.path(), "features/notes/notes.css");
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("pins a solid box to the whole window") && n[0].contains("status bar"), "{n:?}");

        // The same, spelled with four sides, in an inline style of a template.
        let inline = "html: `<div style=\"position:fixed; top:0; right:0; bottom:0; left:0; background:var(--bg-primary)\"></div>`\n";
        std::fs::write(d.path().join("features/notes/notes.js"), inline).unwrap();
        assert!(check(d.path(), "features/notes/notes.js")[0].contains("whole window"));
    }

    #[test]
    fn dialog_backdrops_drawers_and_the_seed_overlay_slot_are_not_flagged() {
        let d = ui();
        for css in [
            // A translucent backdrop behind a dialog.
            ".scrim { position: fixed; inset: 0; background: rgba(0, 0, 0, 0.4); }",
            ".scrim { position: fixed; inset: 0; background: color-mix(in srgb, black 40%, transparent); }",
            // A drawer pinned to three sides.
            ".drawer { position: fixed; top: 0; right: 0; bottom: 0; width: 360px; background: var(--bg-surface); }",
            // Solid, but not pinned to the window.
            ".board { position: absolute; inset: 0; background: var(--bg-primary); }",
            // The seed's own overlay slot (nothing painted).
            "#slot-overlay { position: fixed; inset: 0; z-index: 50; pointer-events: none; }",
            // A comment that merely mentions the rule.
            "/* height: 100%, not 100vh: the title bar takes space */\n#app { height: 100%; }",
        ] {
            std::fs::write(d.path().join("features/notes/notes.css"), css).unwrap();
            assert!(check(d.path(), "features/notes/notes.css").is_empty(), "{css}");
        }
    }

    #[test]
    fn sizing_to_the_window_is_flagged() {
        let d = ui();
        for css in ["#app { height: 100vh; }", ".x { min-height: 100VH }", ".x { width: 100vw; }"] {
            std::fs::write(d.path().join("features/notes/notes.css"), css).unwrap();
            let n = check(d.path(), "features/notes/notes.css");
            assert_eq!(n.len(), 1, "{css}: {n:?}");
            assert!(n[0].contains("100vh or 100vw"), "{n:?}");
        }
        // Partial uses (a dialog capped at 90vh, a calc) are fine.
        std::fs::write(d.path().join("features/notes/notes.css"), ".dlg { max-height: 90vh; } .y { height: calc(100vh - 40px); }").unwrap();
        assert!(check(d.path(), "features/notes/notes.css").is_empty());
    }

    #[test]
    fn layout_nudges_come_first_so_the_cap_keeps_them() {
        let d = ui();
        std::fs::write(d.path().join(MAP_FILE), "nothing").unwrap();
        for i in 0..6 {
            feature(&d, &format!("f{i}"));
        }
        let css = format!("#a {{ position: fixed; inset: 0; background: var(--bg-primary); }}\n{}", lines(MAX_LINES + 1));
        std::fs::write(d.path().join("big.css"), css).unwrap();
        let n = check(d.path(), "big.css");
        assert!(n.len() <= MAX_NUDGES);
        assert!(n[0].contains("whole window"), "{n:?}");
    }

    #[test]
    fn the_shipped_theme_file_passes_its_own_checks() {
        let d = ui();
        std::fs::create_dir_all(d.path().join("core")).unwrap();
        std::fs::write(d.path().join("core/theme.css"), include_str!("../../default-ui/core/theme.css")).unwrap();
        assert!(check(d.path(), "core/theme.css").is_empty());
    }

    #[test]
    fn a_token_file_without_the_three_themes_is_flagged() {
        let d = ui();
        std::fs::create_dir_all(d.path().join("core")).unwrap();
        let theme = d.path().join("core/theme.css");

        // One palette only: no dark values and no reading theme.
        std::fs::write(&theme, ":root { --bg-primary: #ffffff; --text-primary: #111111; }").unwrap();
        let n = check(d.path(), "core/theme.css");
        assert_eq!(n.len(), 2, "{n:?}");
        assert!(n[0].contains("no :root[data-appearance=\"reading\"] block"), "{n:?}");
        assert!(n[1].contains("single value"), "{n:?}");

        // Light and dark, but no reading theme.
        std::fs::write(&theme, ":root { --bg-primary: light-dark(#fff, #222); }").unwrap();
        let n = check(d.path(), "core/theme.css");
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("reading"), "{n:?}");

        // Dark written as its own rule instead of light-dark(), reading present: fine, in any quote style.
        std::fs::write(
            &theme,
            ":root { --a: #fff; } :root[data-appearance='dark'] { --a: #222; } :root[data-appearance=reading] { --a: #f5f0e6; }",
        )
        .unwrap();
        assert!(check(d.path(), "core/theme.css").is_empty());
    }

    #[test]
    fn colors_written_into_a_feature_are_flagged_but_tokens_shadows_and_black_and_white_are_not() {
        let d = ui();
        let css = |text: &str| {
            std::fs::write(d.path().join("features/notes/notes.css"), text).unwrap();
            check(d.path(), "features/notes/notes.css")
        };
        let n = css(".card { background: #ff6600; }");
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("hard-codes a color (#ff6600)") && n[0].contains("three themes"), "{n:?}");
        assert!(css(".card { border: 1px solid rgb(10, 20, 30); }")[0].contains("rgb(10,20,30)"));
        for ok in [
            ".card { background: var(--bg-surface); color: var(--text-primary); }",
            ".card { color: var(--text, #333); }",
            ".card { box-shadow: 0 2px 8px rgba(40, 40, 90, 0.3); }",
            ".card { color: #fff; background: #000000; }",
            ".scrim { background: rgba(0, 0, 0, 0.4); }",
            ".card { --local: #ff6600; }",
            ".icon { background: url(#abc); }",
            "#slot-header:hover { color: red; }",
        ] {
            assert!(css(ok).is_empty(), "{ok}");
        }
    }

    #[test]
    fn prefers_color_scheme_in_a_feature_is_flagged() {
        let d = ui();
        std::fs::write(
            d.path().join("features/notes/notes.css"),
            "@media (prefers-color-scheme: dark) { .a { color: var(--text-primary); } }",
        )
        .unwrap();
        let n = check(d.path(), "features/notes/notes.css");
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("ignores the theme the user picked"), "{n:?}");
    }

    #[test]
    fn the_web_notification_api_is_flagged() {
        let d = ui();
        let js = |text: &str| {
            std::fs::write(d.path().join("features/notes/notes.js"), text).unwrap();
            check(d.path(), "features/notes/notes.js")
        };
        assert!(js("new Notification('hi')")[0].contains("meta.remind_at"));
        assert!(js("await Notification.requestPermission()")[0].contains("meta.remind_at"));
        assert!(js("const n = new NotificationBanner(); // notification").is_empty());
    }

    #[test]
    fn reading_aloud_with_the_browsers_voice_points_at_the_voice_that_is_attached() {
        let d = ui();
        let js = |text: &str, attached: &Attached| {
            std::fs::write(d.path().join("features/notes/speak.js"), text).unwrap();
            check_with(d.path(), "features/notes/speak.js", attached)
        };
        let kokoro = Attached { speech: Some("Kokoro, voice af_heart".into()), voice: None };
        let say = "const u = new SpeechSynthesisUtterance(text); window.speechSynthesis.speak(u);";

        let n = js(say, &kokoro);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("Kokoro, voice af_heart") && n[0].contains("notesApi.speak(text)"), "{n:?}");
        assert!(n[0].contains("appStatus.get()).speech"), "the page must check at run time too: {n:?}");

        // Nothing attached yet: the same fault, told so the button works once one is added.
        let n = js(say, &Attached::default());
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("has none yet") && n[0].contains("AI, Local Models"), "{n:?}");

        // A file that calls the app's own voice, a comment that names the API, and a stylesheet are fine.
        assert!(js("const blob = await notesApi.speak(text); new Audio(URL.createObjectURL(blob)).play();", &kokoro).is_empty());
        assert!(js("// not speechSynthesis: that is the robotic one\nconst x = 1;", &kokoro).is_empty());
        assert!(js("const u = new SpeechSynthesisUtterance(t); speechSynthesis.speak(u); notesApi.speak(t)", &kokoro).is_empty());
        std::fs::write(d.path().join("features/notes/speak.css"), ".speechSynthesis.speak( {}").unwrap();
        assert!(check_with(d.path(), "features/notes/speak.css", &kokoro).is_empty());
        // `check` is the same with nothing attached.
        std::fs::write(d.path().join("features/notes/speak.js"), say).unwrap();
        assert!(check(d.path(), "features/notes/speak.js")[0].contains("has none yet"));
    }

    #[test]
    fn listening_with_the_browsers_recognition_points_at_the_model_that_is_attached() {
        let d = ui();
        let js = |text: &str, attached: &Attached| {
            std::fs::write(d.path().join("features/notes/dictate.js"), text).unwrap();
            check_with(d.path(), "features/notes/dictate.js", attached)
        };
        let whisper = Attached { speech: None, voice: Some("faster-whisper · medium".into()) };
        let n = js("const r = new webkitSpeechRecognition(); r.start();", &whisper);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("faster-whisper · medium") && n[0].contains("notesApi.transcribe(wavBlob)"), "{n:?}");
        let n = js("const r = new SpeechRecognition(); r.start();", &Attached::default());
        assert!(n[0].contains("has none yet"), "{n:?}");
        assert!(js("const text = await notesApi.transcribe(wav); // not SpeechRecognition()", &whisper).is_empty());
        // Reading aloud is not dictation: a voice that reads does not hide a recogniser.
        let both = Attached { speech: Some("Kokoro".into()), voice: None };
        assert_eq!(js("new SpeechRecognition()", &both).len(), 1);
    }

    #[test]
    fn the_voice_nudge_survives_the_cap_behind_layout_nudges_only() {
        let d = ui();
        std::fs::write(d.path().join(MAP_FILE), "nothing").unwrap();
        for i in 0..10 {
            feature(&d, &format!("f{i}"));
        }
        std::fs::write(d.path().join("features/notes/speak.js"), "speechSynthesis.speak(new SpeechSynthesisUtterance(t));").unwrap();
        let n = check_with(d.path(), "features/notes/speak.js", &Attached::default());
        assert!(n.len() <= MAX_NUDGES && n[0].contains("speechSynthesis"), "{n:?}");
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
