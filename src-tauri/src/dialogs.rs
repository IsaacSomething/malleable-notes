//! The Help menu's small dialogs, Keyboard Shortcuts and About, and the read-only view of a note.
//!
//! All are drawn by `dialog.js`. When the menu item is chosen the core fills in what it shows and
//! runs the script in the main window's page. That is how they work on every platform, the native
//! menu as well as the Windows title bar, and over any page, even when the AI-written one is blank
//! or broken. The script draws in a shadow root of its own and only shows text.
//!
//! The note view is for a click on a note's name in the AI panel when the interface can't show the note
//! itself (`command_bar::note_open`), so such a link always does something.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::config::{Hotkeys, DEFAULT_APP_NAME};

const SCRIPT: &str = include_str!("dialog.js");
/// Where `dialog.js` expects what to show.
const PLACEHOLDER: &str = "/*__DIALOG__*/ {}";

/// The key that "Ctrl" stands for in a shortcut: Cmd on a Mac.
const MOD: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

/// How a configured shortcut reads on screen: `CmdOrCtrl+K` is shown as `Ctrl+K` (`Cmd+K` on a Mac).
fn shown(spec: &str) -> String {
    spec.replace("CmdOrCtrl", MOD).replace("CommandOrControl", MOD)
}

/// Help, Keyboard Shortcuts: groups of what a key does and the key itself, from the user's own
/// `config.toml`, so a changed hotkey reads as changed. `window_menus` is whether the menus are the
/// in-window title bar's (Windows), which has keys of its own.
pub fn shortcuts(hotkeys: &Hotkeys, window_menus: bool) -> Value {
    let mut groups = vec![
        json!({
            "title": "Anywhere",
            "rows": [
                { "what": "Open or close the AI panel", "value": shown(&hotkeys.command_bar) },
                { "what": "Undo the last interface change (not while typing)", "value": shown(&hotkeys.revert) },
                { "what": "Reload the interface", "value": shown(&hotkeys.reload) }
            ]
        }),
        // The notes view is the AI's to change, so this is only what the app starts with.
        json!({
            "title": "In the notes view",
            "rows": [
                { "what": "New note", "value": format!("{}+N", MOD) }
            ],
            "note": "Your AI builds this view, so its shortcuts can change when it does."
        }),
        json!({
            "title": "In the AI panel",
            "rows": [
                { "what": "Send your message", "value": "Enter" },
                { "what": "Start a new line", "value": "Shift+Enter" },
                { "what": "Stop what the AI is doing, or close a dialog", "value": "Esc" },
                { "what": "Paste a screenshot to show the AI", "value": format!("{}+V", MOD) }
            ]
        }),
    ];
    if window_menus {
        groups.push(json!({
            "title": "Menus",
            "rows": [
                { "what": "Open the File, UI, AI or Help menu", "value": "Alt+F / U / A / H" },
                { "what": "Move through a menu, choose, or close it", "value": "Arrows, Enter, Esc" }
            ]
        }));
    }
    json!({ "name": "shortcuts", "title": "Keyboard shortcuts", "sections": groups })
}

/// Help, About: what the app is and which version. `app_name` is what it is called now, and
/// `renamed` whether that name is the user's own.
pub fn about(app_name: &str, renamed: bool, version: &str, hotkeys: &Hotkeys) -> Value {
    let mut facts = vec![json!({ "what": "Version", "value": version })];
    if renamed {
        // Still say what it is made from.
        facts.push(json!({ "what": "Made with", "value": DEFAULT_APP_NAME }));
    }
    json!({
        "name": "about",
        "title": app_name,
        "lead": "A local-first note app whose look and features are rewritten, while you watch, by an AI that you connect.",
        "sections": [
            { "rows": facts },
            {
                "title": "Your notes stay on this computer",
                "note": "They live in a database on this machine, and File, Open Data Folder shows where. There is no account, and nothing leaves the computer unless you ask an online AI about your notes. You are asked first, and AI settings lets you allow every AI or none."
            },
            {
                "title": "Every change can be undone",
                "note": format!("Each change to the interface is saved as a version. UI, Restore Version brings any of them back, and {} undoes the last one.", shown(&hotkeys.revert))
            },
            { "title": "Built with", "note": "Rust and Tauri for the app, and Alpine.js in the default interface." }
        ]
    })
}

/// How much of a note the view shows. A note is far longer than this only in unusual cases, and the
/// whole text goes through a script, so it is cut.
const NOTE_VIEW_CHARS: usize = 30_000;

/// A note, read-only: its title, the day it was last changed and its text as it is (line breaks kept),
/// and a Go to note button that opens it for editing. The name holds the id, so a second note replaces the
/// one on screen while the same note again does not draw it twice.
pub fn note(id: &str, title: &str, updated_at: &str, body: &str) -> Value {
    let title = title.trim();
    let title = if title.is_empty() { "Untitled" } else { title };
    let mut sections = Vec::new();
    if body.trim().is_empty() {
        sections.push(json!({ "note": "This note has no text." }));
    } else {
        match body.char_indices().nth(NOTE_VIEW_CHARS) {
            Some((end, _)) => {
                sections.push(json!({ "text": &body[..end] }));
                sections.push(json!({ "note": "This is the start of a long note. The rest is in the note itself." }));
            }
            None => sections.push(json!({ "text": body })),
        }
    }
    // `noteId` gives the dialog its Go to note button, which opens the note for editing (dialog.js).
    let mut dialog = json!({ "name": format!("note:{id}"), "title": title, "wide": true, "noteId": id, "sections": sections });
    // The stored time starts with the day (2026-12-10T09:30:00Z).
    if let Some(day) = updated_at.get(..10).filter(|d| d.bytes().all(|b| b.is_ascii_digit() || b == b'-')) {
        dialog["lead"] = json!(format!("Last changed {day}"));
    }
    dialog
}

/// The script that shows a dialog.
fn script(dialog: &Value) -> String {
    SCRIPT.replace(PLACEHOLDER, &dialog.to_string())
}

/// Show a dialog over the main window's page.
pub fn show(app: &AppHandle, dialog: &Value) -> Result<()> {
    let page = app.get_webview("main").context("main page not found")?;
    page.eval(script(dialog)).context("showing a dialog")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_text(v: &Value) -> String {
        v.to_string()
    }

    /// Both dialogs, with everything either can show.
    fn every_dialog() -> [Value; 3] {
        let keys = Hotkeys::default();
        [shortcuts(&keys, false), shortcuts(&keys, true), about("My Notes", true, "1.2.3", &keys)]
    }

    #[test]
    fn only_a_note_has_a_go_to_note_button() {
        for dialog in every_dialog() {
            assert!(dialog.get("noteId").is_none(), "{}", dialog["name"]);
        }
    }

    #[test]
    fn the_script_has_its_placeholder_and_it_is_filled_in() {
        assert!(SCRIPT.contains(PLACEHOLDER), "dialog.js lost the place its content goes");
        let s = script(&shortcuts(&Hotkeys::default(), true));
        assert!(!s.contains(PLACEHOLDER) && !s.contains("__DIALOG__"));
        assert!(s.contains("Open or close the AI panel"));
    }

    #[test]
    fn changed_hotkeys_read_as_changed() {
        let mut keys = Hotkeys::default();
        keys.command_bar = "CmdOrCtrl+J".into();
        keys.reload = "CmdOrCtrl+Shift+R".into();
        keys.revert = "CmdOrCtrl+Alt+Z".into();
        let text = all_text(&shortcuts(&keys, false));
        assert!(text.contains(&format!("{MOD}+J")));
        assert!(text.contains(&format!("{MOD}+Shift+R")));
        assert!(!text.contains("CmdOrCtrl") && !text.contains("CommandOrControl"), "{text}");
        // The default key for it is gone, not listed beside the new one.
        assert!(!text.contains(&format!("{MOD}+K")));
        // About names the undo key too.
        assert!(all_text(&about("My Notes", false, "1.2.3", &keys)).contains(&format!("{MOD}+Alt+Z")));
    }

    #[test]
    fn the_defaults_are_listed() {
        let text = all_text(&shortcuts(&Hotkeys::default(), false));
        for key in ["+K", "+Shift+Z", "F5", "+N", "Shift+Enter"] {
            assert!(text.contains(key), "{key}");
        }
    }

    #[test]
    fn the_menu_keys_are_listed_only_where_the_menus_are_in_the_window() {
        assert!(all_text(&shortcuts(&Hotkeys::default(), true)).contains("Alt+F"));
        assert!(!all_text(&shortcuts(&Hotkeys::default(), false)).contains("Alt+F"));
    }

    #[test]
    fn about_gives_the_name_and_version_and_what_a_renamed_app_is_made_with() {
        let renamed = about("My Notes", true, "1.2.3", &Hotkeys::default());
        assert_eq!(renamed["title"], "My Notes");
        assert!(all_text(&renamed).contains("1.2.3"));
        assert!(all_text(&renamed).contains(DEFAULT_APP_NAME));
        let plain = about(DEFAULT_APP_NAME, false, "1.2.3", &Hotkeys::default());
        assert!(!all_text(&plain).contains("Made with"));
    }

    #[test]
    fn every_dialog_has_a_name_a_title_and_no_empty_text() {
        for dialog in every_dialog() {
            assert!(dialog["name"].as_str().is_some_and(|t| !t.is_empty()));
            assert!(dialog["title"].as_str().is_some_and(|t| !t.is_empty()));
            for section in dialog["sections"].as_array().unwrap() {
                let rows = section["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
                assert!(!rows.is_empty() || section["note"].as_str().is_some_and(|t| !t.is_empty()));
                for r in rows {
                    assert!(r["what"].as_str().is_some_and(|t| !t.is_empty()));
                    assert!(r["value"].as_str().is_some_and(|t| !t.is_empty()));
                }
            }
        }
    }

    #[test]
    fn a_note_is_shown_with_its_title_its_day_and_its_text_as_written() {
        let d = note("abc-1", "  Learning Spanish ", "2026-12-10T09:30:00Z", "uno\ndos\n\n  tres");
        assert_eq!(d["name"], "note:abc-1");
        assert_eq!(d["noteId"], "abc-1"); // what the Go to note button opens
        assert_eq!(d["title"], "Learning Spanish");
        assert_eq!(d["lead"], "Last changed 2026-12-10");
        assert_eq!(d["wide"], true);
        // The text is passed on untouched, line breaks and indentation included.
        assert_eq!(d["sections"][0]["text"], "uno\ndos\n\n  tres");
        assert_eq!(d["sections"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_note_without_a_title_or_text_or_a_readable_day_still_shows() {
        let d = note("x", "   ", "not a time", " \n ");
        assert_eq!(d["title"], "Untitled");
        assert!(d.get("lead").is_none());
        assert_eq!(d["sections"][0]["note"], "This note has no text.");
        assert!(d["sections"][0].get("text").is_none());
        // A short or odd stored time does not panic.
        assert!(note("x", "T", "", "b").get("lead").is_none());
        assert!(note("x", "T", "20é", "b").get("lead").is_none());
    }

    #[test]
    fn a_very_long_note_is_cut_on_a_character_and_says_so() {
        let body = "é".repeat(NOTE_VIEW_CHARS + 5);
        let d = note("x", "Long", "2026-01-01", &body);
        assert_eq!(d["sections"][0]["text"].as_str().unwrap().chars().count(), NOTE_VIEW_CHARS);
        assert!(d["sections"][1]["note"].as_str().unwrap().contains("The rest is in the note itself"));
        // Exactly the limit is shown whole.
        let whole = note("x", "Long", "2026-01-01", &"é".repeat(NOTE_VIEW_CHARS));
        assert_eq!(whole["sections"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_note_goes_into_the_script_as_data_whatever_it_says() {
        let tricky = "*/ }; alert(1); /*__DIALOG__*/ {} `${x}` </script> \"quoted\"";
        let s = script(&note("id", tricky, "2026-01-01", tricky));
        // The placeholder is filled in once, in the script's own text: the two left are the note's.
        assert_eq!(s.matches(PLACEHOLDER).count(), 2);
        // The note's text sits inside JSON strings, with its quotes escaped.
        assert!(s.contains(r#""title":"*/ }; alert(1); /*__DIALOG__*/ {} `${x}` </script> \"quoted\"""#), "{s}");
    }

    #[test]
    fn the_text_has_no_emoji_or_decorative_symbols() {
        // Plain text only (the app's style): letters, digits and ordinary punctuation.
        for dialog in every_dialog() {
            for c in all_text(&dialog).chars() {
                assert!(
                    c.is_alphanumeric() || c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '’' | '“' | '”' | '…'),
                    "unexpected character {c:?}"
                );
            }
        }
    }
}
