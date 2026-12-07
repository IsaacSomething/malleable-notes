//! Help, Keyboard Shortcuts…: what the shortcuts are, and the small dialog that shows them.
//!
//! The dialog is `shortcuts.js`. When the menu item is chosen the core fills the list in (from the
//! user's own `config.toml`, so a changed hotkey reads as changed) and runs the script in the main
//! window's page. That is how it works on every platform, the native menu as well as the Windows
//! title bar, and over any page, even when the AI-written one is blank or broken. The script draws
//! in a shadow root of its own and only shows text.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::config::Hotkeys;

const SCRIPT: &str = include_str!("shortcuts.js");
/// Where `shortcuts.js` expects its list.
const PLACEHOLDER: &str = "/*__SHORTCUTS__*/ []";

/// The key that "Ctrl" stands for in a shortcut: Cmd on a Mac.
const MOD: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

/// How a configured shortcut reads on screen: `CmdOrCtrl+K` is shown as `Ctrl+K` (`Cmd+K` on a Mac).
fn shown(spec: &str) -> String {
    spec.replace("CmdOrCtrl", MOD).replace("CommandOrControl", MOD)
}

/// The groups the dialog lists, each a title and rows of what a key does and the key itself.
/// `window_menus` is whether the menus are the in-window title bar's (Windows), which has keys of
/// its own.
pub fn groups(hotkeys: &Hotkeys, window_menus: bool) -> Value {
    let mut groups = vec![
        json!({
            "title": "Anywhere",
            "rows": [
                { "what": "Open or close the AI panel", "keys": shown(&hotkeys.command_bar) },
                { "what": "Undo the last interface change (not while typing)", "keys": shown(&hotkeys.revert) },
                { "what": "Reload the interface", "keys": shown(&hotkeys.reload) }
            ]
        }),
        // The notes view is the AI's to change, so this is only what the app starts with.
        json!({
            "title": "In the notes view",
            "rows": [
                { "what": "New note", "keys": format!("{}+N", MOD) }
            ],
            "note": "Your AI builds this view, so its shortcuts can change when it does."
        }),
        json!({
            "title": "In the AI panel",
            "rows": [
                { "what": "Send your message", "keys": "Enter" },
                { "what": "Start a new line", "keys": "Shift+Enter" },
                { "what": "Stop what the AI is doing, or close a dialog", "keys": "Esc" },
                { "what": "Paste a screenshot to show the AI", "keys": format!("{}+V", MOD) }
            ]
        }),
    ];
    if window_menus {
        groups.push(json!({
            "title": "Menus",
            "rows": [
                { "what": "Open the File, UI, AI or Help menu", "keys": "Alt+F / U / A / H" },
                { "what": "Move through a menu, choose, or close it", "keys": "Arrows, Enter, Esc" }
            ]
        }));
    }
    Value::Array(groups)
}

/// The script that shows the dialog.
pub fn script(hotkeys: &Hotkeys, window_menus: bool) -> String {
    SCRIPT.replace(PLACEHOLDER, &groups(hotkeys, window_menus).to_string())
}

/// Show the dialog over the main window's page.
pub fn show(app: &AppHandle, hotkeys: &Hotkeys) -> Result<()> {
    let page = app.get_webview("main").context("main page not found")?;
    page.eval(script(hotkeys, crate::CUSTOM_TITLEBAR)).context("showing the shortcuts")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_text(v: &Value) -> String {
        v.to_string()
    }

    #[test]
    fn the_script_has_its_placeholder_and_it_is_filled_in() {
        assert!(SCRIPT.contains(PLACEHOLDER), "shortcuts.js lost the place its list goes");
        let s = script(&Hotkeys::default(), true);
        assert!(!s.contains(PLACEHOLDER) && !s.contains("__SHORTCUTS__"));
        assert!(s.contains("Open or close the AI panel"));
    }

    #[test]
    fn changed_hotkeys_read_as_changed() {
        let mut keys = Hotkeys::default();
        keys.command_bar = "CmdOrCtrl+J".into();
        keys.reload = "CmdOrCtrl+Shift+R".into();
        let text = all_text(&groups(&keys, false));
        assert!(text.contains(&format!("{MOD}+J")));
        assert!(text.contains(&format!("{MOD}+Shift+R")));
        assert!(!text.contains("CmdOrCtrl") && !text.contains("CommandOrControl"), "{text}");
        // The default key for it is gone, not listed beside the new one.
        assert!(!text.contains(&format!("{MOD}+K")));
    }

    #[test]
    fn the_defaults_are_listed() {
        let text = all_text(&groups(&Hotkeys::default(), false));
        for key in ["+K", "+Shift+Z", "F5", "+N", "Shift+Enter"] {
            assert!(text.contains(key), "{key}");
        }
    }

    #[test]
    fn the_menu_keys_are_listed_only_where_the_menus_are_in_the_window() {
        assert!(all_text(&groups(&Hotkeys::default(), true)).contains("Alt+F"));
        assert!(!all_text(&groups(&Hotkeys::default(), false)).contains("Alt+F"));
    }

    #[test]
    fn every_group_has_a_title_and_rows_with_text() {
        for window_menus in [false, true] {
            for g in groups(&Hotkeys::default(), window_menus).as_array().unwrap() {
                assert!(g["title"].as_str().is_some_and(|t| !t.is_empty()));
                let rows = g["rows"].as_array().unwrap();
                assert!(!rows.is_empty());
                for r in rows {
                    assert!(r["what"].as_str().is_some_and(|t| !t.is_empty()));
                    assert!(r["keys"].as_str().is_some_and(|t| !t.is_empty()));
                }
            }
        }
    }

    #[test]
    fn the_text_has_no_emoji_or_decorative_symbols() {
        // Plain text only (the app's style): letters, digits and ordinary punctuation.
        for c in all_text(&groups(&Hotkeys::default(), true)).chars() {
            assert!(
                c.is_alphanumeric() || c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '’' | '“' | '”' | '…'),
                "unexpected character {c:?}"
            );
        }
    }
}
