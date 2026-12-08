//! The Trash and the history of each note: what keeps a deleted or overwritten note.
//!
//! The interface is AI-written and can delete and overwrite notes, so this lives below it. Its
//! `remove` only moves an item to the Trash, and its saves put earlier versions aside. Restoring,
//! and removing for good, are for the app's own screens (`setup_call`); no command the notes page
//! can call does either.
//!
//! A deleted item is moved out of `items` into `trash`, so nothing that reads `items` (search, the
//! AI's note tools, reminders, export) has to know about it.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::{now, row_to_item, Db, DbResult, Item, ITEM_COLS};

pub(super) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS trash (
    tid         INTEGER PRIMARY KEY,
    id          TEXT NOT NULL,       -- not unique: an id can be used again and deleted again
    kind        TEXT NOT NULL,
    title       TEXT NOT NULL,
    body        TEXT NOT NULL,
    meta        TEXT NOT NULL,
    position    REAL NOT NULL,
    pinned      INTEGER NOT NULL,
    archived    INTEGER NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    deleted_at  TEXT NOT NULL,
    reminded    TEXT                 -- reminders_sent.due, so restoring doesn't announce it again
);
CREATE INDEX IF NOT EXISTS idx_trash_id ON trash(id);

CREATE TABLE IF NOT EXISTS item_versions (
    vid         INTEGER PRIMARY KEY,
    item_id     TEXT NOT NULL,
    title       TEXT NOT NULL,
    body        TEXT NOT NULL,
    meta        TEXT NOT NULL,
    edited_at   TEXT NOT NULL,       -- when the item was last saved this way
    saved_at    TEXT NOT NULL        -- when this copy was put aside
);
CREATE INDEX IF NOT EXISTS idx_versions_item ON item_versions(item_id, vid);
"#;

/// The columns an item has in both `items` and `trash`, apart from `id`.
const MOVED_COLS: &str = "kind, title, body, meta, position, pinned, archived, created_at, updated_at";

/// While a note is being edited, a copy is put aside this often.
const VERSION_EVERY_MINUTES: i64 = 5;
/// A change that takes away this many bytes of text keeps a copy first, however recent the last one.
const BIG_LOSS_BYTES: usize = 100;
/// So does one that takes away at least this much, if it is also half of what was there.
const SMALL_LOSS_BYTES: usize = 10;
// Limits on what one note keeps. The daily one means a save running in a loop can fill up today's
// copies but never push out those of earlier days.
const MAX_VERSIONS_PER_DAY: i64 = 30;
const MAX_VERSIONS_PER_NOTE: i64 = 200;
const MAX_VERSION_BYTES: i64 = 20 * 1024 * 1024;
/// The newest copies are kept even if they are over [`MAX_VERSION_BYTES`].
const MIN_VERSIONS_KEPT: i64 = 5;
/// So is the first copy of each of this many days (the latest that have one): how the note was when
/// that day's changes began. Without this, a few copies of a big note would leave only today's.
const DAYS_KEPT: i64 = 7;

/// How much of an earlier version the history screen is given to show.
const PREVIEW_CHARS: usize = 4_000;
/// How many entries the Trash and history screens list.
const LIST_LIMIT: i64 = 500;

/// A deleted item, as the Trash screen lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Trashed {
    /// Names this entry (two entries can have the same item id).
    pub key: i64,
    pub kind: String,
    pub title: String,
    pub preview: String,
    pub deleted_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Trash {
    pub entries: Vec<Trashed>,
    /// How many there are, which can be more than are listed.
    pub total: i64,
}

/// A note that has earlier versions.
#[derive(Debug, Clone, Serialize)]
pub struct NoteWithHistory {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub versions: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub key: i64,
    pub title: String,
    /// The start of the text; `more` says there is further text.
    pub body: String,
    pub more: bool,
    /// The item's extra fields as JSON, empty when it had none.
    pub fields: String,
    pub edited_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteVersions {
    pub title: String,
    /// Newest first.
    pub versions: Vec<Version>,
}

/// How many bytes of `old` a change to `new` takes away: what is left of `old` after the start
/// and the end the two share. Adding text takes away nothing.
fn taken_away(old: &str, new: &str) -> usize {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    a.len() - start - end
}

fn loses_text(old: &str, new: &str) -> bool {
    let gone = taken_away(old, new);
    gone >= BIG_LOSS_BYTES || (gone >= SMALL_LOSS_BYTES && gone * 2 >= old.len())
}

fn loses_a_field(old: &Value, new: &Value) -> bool {
    old.as_object().is_some_and(|o| o.keys().any(|k| new.get(k).is_none()))
}

fn is_blank(item: &Item) -> bool {
    item.title.trim().is_empty() && item.body.trim().is_empty() && item.meta.as_object().is_none_or(|m| m.is_empty())
}

fn minutes_between(earlier: &str, later: &str) -> Option<i64> {
    let parse = |t| chrono::DateTime::parse_from_rfc3339(t).ok();
    Some((parse(later)? - parse(earlier)?).num_minutes())
}

fn find(conn: &Connection, id: &str) -> DbResult<Option<Item>> {
    Ok(conn
        .query_row(&format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"), [id], row_to_item)
        .optional()?)
}

/// Called with an item as it is, before an update gives it `title`, `body` and `meta`: keeps a
/// copy if the change takes something away, or if none has been kept for a while.
pub(super) fn before_update(conn: &Connection, old: &Item, title: &str, body: &str, meta: &str, at: &str) -> DbResult<()> {
    let meta: Value = serde_json::from_str(meta).unwrap_or_default();
    if old.title == title && old.body == body && old.meta == meta {
        return Ok(());
    }
    let due = || -> DbResult<bool> {
        let last: Option<String> = conn
            .query_row(
                "SELECT saved_at FROM item_versions WHERE item_id = ?1 ORDER BY vid DESC LIMIT 1",
                [&old.id],
                |r| r.get(0),
            )
            .optional()?;
        // With no copy yet, count from when the note was made, so a new note being typed does not
        // keep its first few letters.
        let since = last.as_deref().unwrap_or(&old.created_at);
        Ok(minutes_between(since, at).is_none_or(|m| m >= VERSION_EVERY_MINUTES))
    };
    if loses_text(&old.body, body) || loses_text(&old.title, title) || loses_a_field(&old.meta, &meta) || due()? {
        keep(conn, old, at)?;
    }
    Ok(())
}

/// Put a copy of `item` into its history.
fn keep(conn: &Connection, item: &Item, at: &str) -> DbResult<()> {
    if is_blank(item) {
        return Ok(());
    }
    let meta = item.meta.to_string();
    // The same text is kept once, as the newest.
    conn.execute(
        "DELETE FROM item_versions WHERE item_id = ?1 AND title = ?2 AND body = ?3 AND meta = ?4",
        params![item.id, item.title, item.body, meta],
    )?;
    let today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM item_versions WHERE item_id = ?1 AND substr(saved_at, 1, 10) = substr(?2, 1, 10)",
        params![item.id, at],
        |r| r.get(0),
    )?;
    if today >= MAX_VERSIONS_PER_DAY {
        conn.execute(
            "DELETE FROM item_versions WHERE vid = (SELECT MAX(vid) FROM item_versions WHERE item_id = ?1)",
            [&item.id],
        )?;
    }
    conn.execute(
        "INSERT INTO item_versions (item_id, title, body, meta, edited_at, saved_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![item.id, item.title, item.body, meta, item.updated_at, at],
    )?;
    conn.execute(
        "DELETE FROM item_versions WHERE vid IN (
             SELECT vid FROM (
                 SELECT vid,
                        ROW_NUMBER() OVER newest AS n,
                        SUM(length(CAST(body AS BLOB)) + length(CAST(meta AS BLOB))) OVER newest AS bytes,
                        vid = MIN(vid) OVER (PARTITION BY substr(saved_at, 1, 10)) AS first_of_day,
                        DENSE_RANK() OVER (ORDER BY substr(saved_at, 1, 10) DESC) AS days_back
                 FROM item_versions WHERE item_id = ?1
                 WINDOW newest AS (ORDER BY vid DESC)
             ) WHERE n > ?2 OR (bytes > ?3 AND n > ?4 AND NOT (first_of_day AND days_back <= ?5))
         )",
        params![item.id, MAX_VERSIONS_PER_NOTE, MAX_VERSION_BYTES, MIN_VERSIONS_KEPT, DAYS_KEPT],
    )?;
    Ok(())
}

/// Forget the history of ids that no item has any more, in the notes or in the Trash.
fn drop_orphaned_versions(conn: &Connection) -> DbResult<()> {
    conn.execute(
        "DELETE FROM item_versions
         WHERE item_id NOT IN (SELECT id FROM items) AND item_id NOT IN (SELECT id FROM trash)",
        [],
    )?;
    Ok(())
}

impl Db {
    /// Move an item to the Trash. `false` if there is no such item. An item with nothing in it
    /// (a new note nobody typed in or added a file to) is simply removed.
    pub fn delete(&self, id: &str) -> DbResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(item) = find(&tx, id)? else { return Ok(false) };
        let has_history_or_files: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM item_versions WHERE item_id = ?1)
                 OR EXISTS (SELECT 1 FROM attachments WHERE item_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if !is_blank(&item) || has_history_or_files {
            tx.execute(
                &format!(
                    "INSERT INTO trash (id, {MOVED_COLS}, deleted_at, reminded)
                     SELECT id, {MOVED_COLS}, ?2, (SELECT due FROM reminders_sent WHERE item_id = ?1)
                     FROM items WHERE id = ?1"
                ),
                params![id, now()],
            )?;
        }
        tx.execute("DELETE FROM items WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    /// What is in the Trash, most recently deleted first.
    pub fn trash(&self) -> DbResult<Trash> {
        let conn = self.conn();
        let total = conn.query_row("SELECT COUNT(*) FROM trash", [], |r| r.get(0))?;
        let mut stmt = conn.prepare(
            "SELECT tid, kind, title, substr(body, 1, 200), deleted_at FROM trash
             ORDER BY tid DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([LIST_LIMIT], |r| {
            Ok(Trashed { key: r.get(0)?, kind: r.get(1)?, title: r.get(2)?, preview: r.get(3)?, deleted_at: r.get(4)? })
        })?;
        Ok(Trash { entries: rows.collect::<Result<_, _>>()?, total })
    }

    /// Put an item back as it was when deleted. If its id has been taken since, it comes back
    /// under a new one. `None` if the Trash has no such entry.
    pub fn restore_from_trash(&self, key: i64) -> DbResult<Option<Item>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let entry: Option<(String, Option<String>)> = tx
            .query_row("SELECT id, reminded FROM trash WHERE tid = ?1", [key], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((old_id, reminded)) = entry else { return Ok(None) };
        let id = match find(&tx, &old_id)? {
            Some(_) => {
                // Its files go with it: those added before it was deleted.
                let id = uuid::Uuid::now_v7().to_string();
                tx.execute(
                    "UPDATE attachments SET item_id = ?1 WHERE item_id = ?2
                       AND created_at <= (SELECT deleted_at FROM trash WHERE tid = ?3)",
                    params![id, old_id, key],
                )?;
                id
            }
            None => old_id,
        };
        tx.execute(
            &format!("INSERT INTO items (id, {MOVED_COLS}) SELECT ?1, {MOVED_COLS} FROM trash WHERE tid = ?2"),
            params![id, key],
        )?;
        if let Some(due) = reminded {
            tx.execute("INSERT OR REPLACE INTO reminders_sent (item_id, due) VALUES (?1, ?2)", params![id, due])?;
        }
        tx.execute("DELETE FROM trash WHERE tid = ?1", [key])?;
        let item = find(&tx, &id)?;
        tx.commit()?;
        Ok(item)
    }

    /// Remove one entry of the Trash for good, with its history.
    pub fn remove_from_trash(&self, key: i64) -> DbResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let removed = tx.execute("DELETE FROM trash WHERE tid = ?1", [key])? > 0;
        drop_orphaned_versions(&tx)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Remove everything in the Trash for good; returns how many.
    pub fn empty_trash(&self) -> DbResult<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let removed = tx.execute("DELETE FROM trash", [])?;
        drop_orphaned_versions(&tx)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Notes that have earlier versions, most recently edited first.
    pub fn notes_with_history(&self) -> DbResult<Vec<NoteWithHistory>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT i.id, i.title, substr(i.body, 1, 200), COUNT(v.vid), i.updated_at
             FROM items i JOIN item_versions v ON v.item_id = i.id
             GROUP BY i.id ORDER BY i.updated_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([LIST_LIMIT], |r| {
            Ok(NoteWithHistory { id: r.get(0)?, title: r.get(1)?, preview: r.get(2)?, versions: r.get(3)?, updated_at: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The earlier versions of one note. `None` if there is no such note.
    pub fn versions(&self, id: &str) -> DbResult<Option<NoteVersions>> {
        let conn = self.conn();
        let Some(item) = find(&conn, id)? else { return Ok(None) };
        let mut stmt = conn.prepare(
            "SELECT vid, title, substr(body, 1, ?2), length(body) > ?2, meta, edited_at
             FROM item_versions WHERE item_id = ?1 ORDER BY vid DESC",
        )?;
        let rows = stmt.query_map(params![id, PREVIEW_CHARS as i64], |r| {
            let meta: String = r.get(4)?;
            Ok(Version {
                key: r.get(0)?,
                title: r.get(1)?,
                body: r.get(2)?,
                more: r.get(3)?,
                fields: if meta == "{}" { String::new() } else { meta.chars().take(300).collect() },
                edited_at: r.get(5)?,
            })
        })?;
        Ok(Some(NoteVersions { title: item.title, versions: rows.collect::<Result<_, _>>()? }))
    }

    /// Give a note the title, text and fields of an earlier version. What it holds now is kept as
    /// a version first, so this can be undone. `None` if the version or its note is gone.
    pub fn restore_version(&self, key: i64) -> DbResult<Option<Item>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let version: Option<(String, String, String, String)> = tx
            .query_row(
                "SELECT item_id, title, body, meta FROM item_versions WHERE vid = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((id, title, body, meta)) = version else { return Ok(None) };
        let Some(current) = find(&tx, &id)? else { return Ok(None) };
        let ts = now();
        keep(&tx, &current, &ts)?;
        tx.execute(
            "UPDATE items SET title = ?2, body = ?3, meta = ?4, updated_at = ?5 WHERE id = ?1",
            params![id, title, body, meta, ts],
        )?;
        let item = find(&tx, &id)?;
        tx.commit()?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::db::{ItemUpsertInput, ListFilter};

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    fn note(db: &Db, title: &str, body: &str) -> Item {
        db.upsert(ItemUpsertInput { title: Some(title.into()), body: Some(body.into()), ..Default::default() })
            .unwrap()
    }

    fn write(db: &Db, id: &str, body: &str) {
        db.upsert(ItemUpsertInput { id: Some(id.into()), body: Some(body.into()), ..Default::default() }).unwrap();
    }

    /// The texts kept for a note, newest first.
    fn kept(db: &Db, id: &str) -> Vec<String> {
        db.versions(id).unwrap().unwrap().versions.into_iter().map(|v| v.body).collect()
    }

    /// As if the note and its copies had been made long ago.
    fn age(db: &Db) {
        db.conn()
            .execute_batch(
                "UPDATE items SET created_at = '2000-01-01T00:00:00.000Z';
                 UPDATE item_versions SET saved_at = '2000-01-01T00:00:00.000Z';",
            )
            .unwrap();
    }

    #[test]
    fn typing_a_new_note_keeps_nothing() {
        let db = db();
        let n = note(&db, "", "");
        for body in ["m", "milk", "milk and eggs", "milk, bread and eggs"] {
            write(&db, &n.id, body);
        }
        assert_eq!(kept(&db, &n.id), Vec::<String>::new());
    }

    #[test]
    fn editing_an_older_note_keeps_it_as_it_was_and_then_not_at_every_save() {
        let db = db();
        let n = note(&db, "List", "milk");
        age(&db);
        write(&db, &n.id, "milk, eggs");
        write(&db, &n.id, "milk, eggs, bread");
        assert_eq!(kept(&db, &n.id), ["milk"]);
        age(&db);
        write(&db, &n.id, "milk, eggs, bread, jam");
        assert_eq!(kept(&db, &n.id), ["milk, eggs, bread", "milk"]);
    }

    #[test]
    fn a_change_that_wipes_text_keeps_it_however_new_it_is() {
        let db = db();
        let n = note(&db, "Plan", "a long and careful plan");
        write(&db, &n.id, "");
        assert_eq!(kept(&db, &n.id), ["a long and careful plan"]);
        // Replaced by something just as long is a loss too.
        write(&db, &n.id, "something else entirely!!");
        write(&db, &n.id, "zzzzzzzzzzzzzzzzzzzzzzzzz");
        assert_eq!(kept(&db, &n.id)[0], "something else entirely!!");
    }

    #[test]
    fn a_dropped_field_keeps_a_copy_and_a_pin_does_not() {
        let db = db();
        let n = note(&db, "Card", "text");
        let set = |meta| {
            db.upsert(ItemUpsertInput { id: Some(n.id.clone()), meta: Some(meta), ..Default::default() }).unwrap()
        };
        set(json!({ "status": "doing" }));
        db.upsert(ItemUpsertInput { id: Some(n.id.clone()), pinned: Some(true), ..Default::default() }).unwrap();
        assert_eq!(kept(&db, &n.id).len(), 0);
        set(json!({}));
        let v = db.versions(&n.id).unwrap().unwrap().versions;
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].fields, r#"{"status":"doing"}"#);
    }

    #[test]
    fn restoring_a_version_can_itself_be_undone() {
        let db = db();
        let n = note(&db, "Plan", "the first plan, in full");
        write(&db, &n.id, "oops");
        let first = db.versions(&n.id).unwrap().unwrap().versions[0].key;
        assert_eq!(db.restore_version(first).unwrap().unwrap().body, "the first plan, in full");
        assert_eq!(kept(&db, &n.id)[0], "oops");
    }

    #[test]
    fn a_save_in_a_loop_cannot_push_out_earlier_days() {
        let db = db();
        let n = note(&db, "Diary", "what was written long ago");
        write(&db, &n.id, "");
        age(&db);
        for i in 0..100 {
            write(&db, &n.id, &format!("noise number {i} noise"));
            write(&db, &n.id, "");
        }
        let all = kept(&db, &n.id);
        assert_eq!(all.len() as i64, MAX_VERSIONS_PER_DAY + 1);
        assert_eq!(all.last().unwrap(), "what was written long ago");
        // The newest copy is still the last thing that was there.
        assert_eq!(all[0], "noise number 99 noise");
    }

    /// A text of 4 MB, so that a few copies are over the byte limit.
    fn big(letter: char) -> String {
        letter.to_string().repeat(4 * 1024 * 1024)
    }

    /// As if the newest copy had been put aside on `day`.
    fn dated(db: &Db, day: &str) {
        db.conn()
            .execute(
                "UPDATE item_versions SET saved_at = ?1 WHERE vid = (SELECT MAX(vid) FROM item_versions)",
                [format!("{day}T12:00:00.000Z")],
            )
            .unwrap();
    }

    /// The copies kept of a note made of [`big`] texts, newest first, by letter.
    fn letters(db: &Db, id: &str) -> String {
        kept(db, id).iter().filter_map(|body| body.chars().next()).collect()
    }

    #[test]
    fn big_copies_do_not_push_out_earlier_days() {
        let db = db();
        let n = note(&db, "Big", &big('a'));
        write(&db, &n.id, &big('b'));
        dated(&db, "2000-01-01");
        write(&db, &n.id, &big('c'));
        dated(&db, "2000-01-02");
        for letter in "defghij".chars() {
            write(&db, &n.id, &big(letter));
        }
        // The newest five, how today began (c), and one from each earlier day (b, a).
        assert_eq!(letters(&db, &n.id), "ihgfecba");
    }

    #[test]
    fn big_copies_are_kept_for_so_many_days_and_no_more() {
        let db = db();
        let n = note(&db, "Big", &big('a'));
        for (day, letter) in "bcdefghijk".chars().enumerate() {
            write(&db, &n.id, &big(letter));
            dated(&db, &format!("2000-01-{:02}", day + 1));
        }
        write(&db, &n.id, &big('z'));
        // Today and the six days before it that have a copy.
        assert_eq!(letters(&db, &n.id), "kjihgfe");
    }

    #[test]
    fn deleting_moves_to_the_trash_and_restoring_brings_it_back_searchable() {
        let db = db();
        let n = note(&db, "Garage", "the code is on the shelf");
        assert!(db.delete(&n.id).unwrap());
        assert!(!db.delete(&n.id).unwrap());
        assert!(db.get(&n.id).unwrap().is_none());
        assert!(db.search("shelf").unwrap().is_empty());
        assert!(db.list(&ListFilter::default()).unwrap().is_empty());

        let trash = db.trash().unwrap();
        assert_eq!((trash.total, trash.entries[0].title.as_str()), (1, "Garage"));
        let back = db.restore_from_trash(trash.entries[0].key).unwrap().unwrap();
        assert_eq!(back, n);
        assert_eq!(db.search("shelf").unwrap().len(), 1);
        assert_eq!(db.trash().unwrap().total, 0);
    }

    #[test]
    fn an_id_taken_again_does_not_get_in_the_way_of_restoring() {
        let db = db();
        let n = note(&db, "Mine", "the original");
        db.delete(&n.id).unwrap();
        db.upsert(ItemUpsertInput { id: Some(n.id.clone()), body: Some("another".into()), ..Default::default() })
            .unwrap();
        let key = db.trash().unwrap().entries[0].key;
        let back = db.restore_from_trash(key).unwrap().unwrap();
        assert_ne!(back.id, n.id);
        assert_eq!(back.body, "the original");
        assert_eq!(db.get(&n.id).unwrap().unwrap().body, "another");
    }

    #[test]
    fn an_empty_note_is_not_worth_a_place_in_the_trash() {
        let db = db();
        let n = note(&db, "", "");
        assert!(db.delete(&n.id).unwrap());
        assert_eq!(db.trash().unwrap().total, 0);
        // But one that was emptied had something in it.
        let n = note(&db, "", "once there was text here");
        write(&db, &n.id, "");
        db.delete(&n.id).unwrap();
        assert_eq!(db.trash().unwrap().total, 1);
    }

    #[test]
    fn removing_for_good_takes_the_history_with_it() {
        let db = db();
        let count = |db: &Db| -> i64 {
            db.conn().query_row("SELECT COUNT(*) FROM item_versions", [], |r| r.get(0)).unwrap()
        };
        let gone = note(&db, "A", "text that gets wiped");
        write(&db, &gone.id, "");
        let stays = note(&db, "B", "more text that gets wiped");
        write(&db, &stays.id, "");
        db.delete(&gone.id).unwrap();
        assert_eq!(count(&db), 2);
        assert_eq!(db.empty_trash().unwrap(), 1);
        assert_eq!(count(&db), 1);

        db.delete(&stays.id).unwrap();
        assert!(db.remove_from_trash(db.trash().unwrap().entries[0].key).unwrap());
        assert_eq!(count(&db), 0);
    }

    #[test]
    fn erasing_everything_leaves_no_trash_and_no_history() {
        let db = db();
        let a = note(&db, "A", "text that gets wiped");
        write(&db, &a.id, "");
        let b = note(&db, "B", "text");
        db.delete(&b.id).unwrap();
        db.erase_all().unwrap();
        let left: i64 = db
            .conn()
            .query_row("SELECT (SELECT COUNT(*) FROM trash) + (SELECT COUNT(*) FROM item_versions)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}
