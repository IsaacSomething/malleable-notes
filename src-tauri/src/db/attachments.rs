//! The table of attached files: which note each was added to, and the file on disk that holds it.
//! The files themselves are `crate::attachments`' business.
//!
//! Nothing here is removed because an interface said so. A file goes only when the note it was added
//! to has been removed for good and nothing else (a note, the Trash, an earlier version) mentions it.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde::Serialize;

use super::{now, valid_ident, Db, DbError, DbResult};

pub(super) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS attachments (
    id          TEXT PRIMARY KEY,
    item_id     TEXT NOT NULL,       -- the note it was added to
    sha256      TEXT NOT NULL,       -- names the file; the same file added twice is kept once
    name        TEXT NOT NULL,
    mime        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_attachments_item ON attachments(item_id);
CREATE INDEX IF NOT EXISTS idx_attachments_sha ON attachments(sha256);
"#;

const COLS: &str = "id, item_id, sha256, name, mime, size, created_at";

#[derive(Debug, Clone, Serialize)]
pub struct Attachment {
    pub id: String,
    pub item_id: String,
    #[serde(skip)]
    pub sha256: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub created_at: String,
    /// Where the interface loads it from: `<img src>`, `fetch`.
    pub url: String,
    /// How a note's text refers to it: `![name](attachment:<id>)`.
    #[serde(rename = "ref")]
    pub reference: String,
}

fn row_to_attachment(row: &Row<'_>) -> rusqlite::Result<Attachment> {
    let id: String = row.get(0)?;
    Ok(Attachment {
        url: format!("/{}{id}", crate::attachments::URL_PREFIX),
        reference: format!("attachment:{id}"),
        id,
        item_id: row.get(1)?,
        sha256: row.get(2)?,
        name: row.get(3)?,
        mime: row.get(4)?,
        size: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn select(conn: &Connection, rest: &str, args: impl rusqlite::Params) -> DbResult<Vec<Attachment>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM attachments a {rest}"))?;
    let rows = stmt.query_map(args, row_to_attachment)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn hashes(conn: &Connection) -> DbResult<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT sha256 FROM attachments")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

impl Db {
    /// Record a file attached to the note `item_id`. `place` puts the file where it belongs; it runs
    /// while nothing else can remove files, so the row and the file appear together.
    pub fn add_attachment(
        &self,
        item_id: &str,
        name: &str,
        mime: &str,
        size: usize,
        sha256: &str,
        place: impl FnOnce() -> std::io::Result<()>,
    ) -> DbResult<Attachment> {
        let conn = self.conn();
        let exists: bool =
            conn.query_row("SELECT EXISTS (SELECT 1 FROM items WHERE id = ?1)", [item_id], |r| r.get(0))?;
        if !exists {
            return Err(DbError::Invalid("there is no such note to attach a file to".into()));
        }
        place().map_err(DbError::File)?;
        let id = uuid::Uuid::now_v7().simple().to_string();
        conn.execute(
            &format!("INSERT INTO attachments ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"),
            params![id, item_id, sha256, name, mime, size as i64, now()],
        )?;
        Ok(conn.query_row(&format!("SELECT {COLS} FROM attachments WHERE id = ?1"), [&id], row_to_attachment)?)
    }

    /// Record a file brought in with an export, under the id the notes' text knows it by. A record
    /// already there is left as it is; `place` then only puts the same file back if it went missing.
    pub fn import_attachment(
        &self,
        id: &str,
        item_id: &str,
        name: &str,
        mime: &str,
        size: usize,
        sha256: &str,
        place: impl FnOnce() -> std::io::Result<()>,
    ) -> DbResult<()> {
        if !valid_ident(id, 64) || !valid_ident(item_id, 64) {
            return Err(DbError::Invalid("its id is not one the app can use".into()));
        }
        let conn = self.conn();
        let have: Option<String> = conn
            .query_row("SELECT sha256 FROM attachments WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        if have.is_some_and(|other| other != sha256) {
            return Err(DbError::Invalid("the app has a different file under its id".into()));
        }
        place().map_err(DbError::File)?;
        conn.execute(
            &format!("INSERT OR IGNORE INTO attachments ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"),
            params![id, item_id, sha256, name, mime, size as i64, now()],
        )?;
        Ok(())
    }

    pub fn attachment(&self, id: &str) -> DbResult<Option<Attachment>> {
        let conn = self.read();
        Ok(conn
            .query_row(&format!("SELECT {COLS} FROM attachments WHERE id = ?1"), [id], row_to_attachment)
            .optional()?)
    }

    /// The files added to one note, oldest first.
    pub fn attachments_of(&self, item_id: &str) -> DbResult<Vec<Attachment>> {
        select(&self.read(), "WHERE item_id = ?1 ORDER BY id", [item_id])
    }

    /// The files an export of the notes takes: those added to a note, or mentioned in one.
    pub fn attachments_in_notes(&self) -> DbResult<Vec<Attachment>> {
        select(
            &self.conn(),
            "WHERE EXISTS (SELECT 1 FROM items WHERE id = a.item_id)
                OR EXISTS (SELECT 1 FROM items WHERE instr(body, a.id) > 0 OR instr(meta, a.id) > 0)
             ORDER BY id",
            [],
        )
    }

    /// The names of the files that are in use.
    pub fn attachment_hashes(&self) -> DbResult<HashSet<String>> {
        hashes(&self.conn())
    }

    /// The same, for a backup of the database. One made before there were attachments has none.
    pub fn attachment_hashes_in(backup: &Path) -> DbResult<HashSet<String>> {
        let conn = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let has_table: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'attachments')",
            [],
            |r| r.get(0),
        )?;
        if has_table {
            hashes(&conn)
        } else {
            Ok(HashSet::new())
        }
    }

    /// Forget the files nothing can lead back to: their note is neither among the notes nor in the
    /// Trash, and no note, Trash entry or earlier version mentions them. `remove` is called for each,
    /// with whether another attachment still uses the same file on disk. Returns how many.
    pub fn drop_unused_attachments(&self, mut remove: impl FnMut(&Attachment, bool)) -> DbResult<usize> {
        let conn = self.conn();
        let unused = select(
            &conn,
            "WHERE NOT EXISTS (SELECT 1 FROM items WHERE id = a.item_id)
               AND NOT EXISTS (SELECT 1 FROM trash WHERE id = a.item_id)
               AND NOT EXISTS (SELECT 1 FROM items WHERE instr(body, a.id) > 0 OR instr(meta, a.id) > 0)
               AND NOT EXISTS (SELECT 1 FROM trash WHERE instr(body, a.id) > 0 OR instr(meta, a.id) > 0)
               AND NOT EXISTS (SELECT 1 FROM item_versions WHERE instr(body, a.id) > 0 OR instr(meta, a.id) > 0)",
            [],
        )?;
        for a in &unused {
            conn.execute("DELETE FROM attachments WHERE id = ?1", [&a.id])?;
            let shared: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM attachments WHERE sha256 = ?1)",
                [&a.sha256],
                |r| r.get(0),
            )?;
            remove(a, shared);
        }
        Ok(unused.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ItemUpsertInput;

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    fn note(db: &Db, body: &str) -> String {
        db.upsert(ItemUpsertInput { body: Some(body.into()), ..Default::default() }).unwrap().id
    }

    fn write(db: &Db, id: &str, body: &str) {
        db.upsert(ItemUpsertInput { id: Some(id.into()), body: Some(body.into()), ..Default::default() }).unwrap();
    }

    fn attach(db: &Db, item: &str) -> Attachment {
        db.add_attachment(item, "a.png", "image/png", 3, "abc", || Ok(())).unwrap()
    }

    fn unused(db: &Db) -> usize {
        db.drop_unused_attachments(|_, _| {}).unwrap()
    }

    fn empty(db: &Db) {
        db.empty_trash().unwrap();
    }

    #[test]
    fn a_file_needs_a_note_and_a_failure_to_save_it_records_nothing() {
        let db = db();
        assert!(db.add_attachment("nowhere", "a", "b", 1, "c", || Ok(())).is_err());
        let id = note(&db, "text");
        let full = || Err(std::io::Error::other("disk full"));
        assert!(db.add_attachment(&id, "a", "b", 1, "c", full).is_err());
        assert!(db.attachments_of(&id).unwrap().is_empty());
        let a = attach(&db, &id);
        assert_eq!(a.url, format!("/_attachments/{}", a.id));
        assert_eq!(a.reference, format!("attachment:{}", a.id));
        assert_eq!(db.attachments_of(&id).unwrap().len(), 1);
    }

    #[test]
    fn a_file_stays_while_its_note_is_there_or_in_the_trash() {
        let db = db();
        let id = note(&db, "text");
        attach(&db, &id);
        // Not mentioned anywhere, but the note is there.
        assert_eq!(unused(&db), 0);
        db.delete(&id).unwrap();
        assert_eq!(unused(&db), 0, "it is in the Trash");
        empty(&db);
        assert_eq!(unused(&db), 1);
    }

    #[test]
    fn a_file_mentioned_elsewhere_outlives_its_note() {
        let db = db();
        let first = note(&db, "text");
        let a = attach(&db, &first);
        let second = note(&db, &format!("see ![photo](attachment:{})", a.id));
        db.delete(&first).unwrap();
        empty(&db);
        assert_eq!(unused(&db), 0);
        // Taken out of the second note, it is still in that note's history.
        write(&db, &second, "nothing now");
        assert_eq!(unused(&db), 0);
        db.delete(&second).unwrap();
        empty(&db);
        assert_eq!(unused(&db), 1);
    }

    #[test]
    fn a_note_holding_only_a_file_goes_to_the_trash_and_comes_back_with_it() {
        let db = db();
        let id = note(&db, "");
        let a = attach(&db, &id);
        db.delete(&id).unwrap();
        assert_eq!(db.trash().unwrap().total, 1);

        // Its id taken since: the restored note keeps its own file.
        db.upsert(ItemUpsertInput { id: Some(id.clone()), body: Some("another".into()), ..Default::default() }).unwrap();
        let back = db.restore_from_trash(db.trash().unwrap().entries[0].key).unwrap().unwrap();
        assert_ne!(back.id, id);
        assert_eq!(db.attachments_of(&back.id).unwrap()[0].id, a.id);
        assert!(db.attachments_of(&id).unwrap().is_empty());
    }

    #[test]
    fn a_file_used_twice_is_only_removed_with_the_last_use() {
        let db = db();
        let keep = note(&db, "kept");
        let gone = note(&db, "gone");
        attach(&db, &keep);
        attach(&db, &gone);
        db.delete(&gone).unwrap();
        empty(&db);
        let mut seen = Vec::new();
        db.drop_unused_attachments(|a, shared| seen.push((a.item_id.clone(), shared))).unwrap();
        assert_eq!(seen, [(gone, true)]);
    }
}
