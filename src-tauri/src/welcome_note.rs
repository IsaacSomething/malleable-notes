//! The one note a new user finds after the welcome flow: an overview of what the app can do.
//!
//! The text is `welcome_note.txt`. Its `{app_name}` and key placeholders are filled in when the
//! note is made, so it carries the name the user just gave the app and their own shortcuts.

use anyhow::Result;

use crate::config::Hotkeys;
use crate::db::{Db, ItemUpsertInput};

/// A fixed id: finishing the welcome flow again (after Start Over) never adds a second copy
/// while the first still exists, even if it was archived or renamed.
pub const NOTE_ID: &str = "welcome-overview";

const TEXT: &str = include_str!("welcome_note.txt");

/// How a configured shortcut reads in text: `CmdOrCtrl+K` is shown as `Ctrl+K`.
fn shown(spec: &str) -> String {
    spec.replace("CmdOrCtrl", "Ctrl").replace("CommandOrControl", "Ctrl")
}

/// Title and body of the note, for an app called `app_name`.
pub fn compose(app_name: &str, hotkeys: &Hotkeys) -> (String, String) {
    // The file may have been checked out with Windows line endings.
    let body = TEXT
        .replace("\r\n", "\n")
        .replace("{app_name}", app_name)
        .replace("{ai_panel_key}", &shown(&hotkeys.command_bar))
        .replace("{undo_key}", &shown(&hotkeys.revert))
        .replace("{reload_key}", &shown(&hotkeys.reload));
    (format!("Welcome to {app_name}"), body)
}

/// Add the note unless it is already there. Returns whether it was added.
pub fn add_if_missing(db: &Db, app_name: &str, hotkeys: &Hotkeys) -> Result<bool> {
    if db.get(NOTE_ID)?.is_some() {
        return Ok(false);
    }
    let (title, body) = compose(app_name, hotkeys);
    db.upsert(ItemUpsertInput {
        id: Some(NOTE_ID.into()),
        kind: Some("note".into()),
        title: Some(title),
        body: Some(body),
        ..Default::default()
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_carries_the_name_and_the_shortcuts_and_no_loose_placeholders() {
        let mut keys = Hotkeys::default();
        keys.command_bar = "CmdOrCtrl+J".into();
        let (title, body) = compose("Last Note", &keys);
        assert_eq!(title, "Welcome to Last Note");
        assert!(body.contains("explains what Last Note can do"));
        assert!(body.contains("Press Ctrl+J"), "a changed shortcut is shown as set");
        assert!(body.contains("Ctrl+Shift+Z") && body.contains("F5"));
        assert!(!body.contains('{') && !body.contains('}'), "every placeholder is filled in");
        assert!(!body.contains('\r'));
    }

    #[test]
    fn the_text_has_no_emoji_or_decorative_symbols() {
        // Plain text only (the app's style): letters, digits and ordinary punctuation.
        for c in TEXT.chars() {
            assert!(
                c.is_alphanumeric() || c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '’' | '“' | '”' | '…'),
                "unexpected character {c:?}"
            );
        }
    }

    #[test]
    fn it_is_added_once_and_never_over_the_users_own_edits() {
        let db = Db::open_in_memory().unwrap();
        let keys = Hotkeys::default();
        assert!(add_if_missing(&db, "My Notes", &keys).unwrap());
        let note = db.get(NOTE_ID).unwrap().unwrap();
        assert_eq!(note.kind, "note");
        assert_eq!(note.title, "Welcome to My Notes");
        assert!(!note.archived && !note.pinned);
        assert_eq!(db.count().unwrap(), 1);

        // The user rewrites it; finishing the welcome flow again must not touch it.
        db.upsert(ItemUpsertInput { id: Some(NOTE_ID.into()), title: Some("Mine".into()), archived: Some(true), ..Default::default() }).unwrap();
        assert!(!add_if_missing(&db, "My Notes", &keys).unwrap());
        let note = db.get(NOTE_ID).unwrap().unwrap();
        assert_eq!(note.title, "Mine");
        assert_eq!(db.count().unwrap(), 1, "no second copy, even while archived");

        // Deleted (or the notes were erased): it can be made again.
        db.delete(NOTE_ID).unwrap();
        assert!(add_if_missing(&db, "My Notes", &keys).unwrap());
    }
}
