//! Putting an earlier copy of the database back (`crate::backup` says which copies there are).
//!
//! Its pages are copied into the open database with SQLite's backup API, so no file is swapped
//! under the app, no write-ahead log is left to be applied to the wrong database, and either all
//! of it happens or none of it does.

use std::path::Path;
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use super::{reminders::quiet_all_past, Db, DbError, DbResult};

/// What a copy holds, and what putting it back would change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Difference {
    /// Items in the copy.
    pub notes: u64,
    /// Items here now that the copy does not have: they would be gone.
    pub gone: u64,
    /// Items in the copy that are not here now: they would come back.
    pub back: u64,
    /// Items in both that differ: they would be as the copy has them.
    pub older: u64,
}

/// A few numbers that change whenever the notes do, to tell whether a copy is still current without
/// reading either side's text: how many notes, when the newest was changed, and how many are in the
/// Trash. Saving a note changes its time, adding or removing one changes the count, so no change to a note
/// or to what is in the Trash goes unseen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub notes: i64,
    pub newest: Option<String>,
    pub trashed: i64,
}

fn summarize(conn: &Connection) -> DbResult<Summary> {
    Ok(conn.query_row(
        "SELECT (SELECT COUNT(*) FROM items), (SELECT MAX(updated_at) FROM items), (SELECT COUNT(*) FROM trash)",
        [],
        |r| Ok(Summary { notes: r.get(0)?, newest: r.get(1)?, trashed: r.get(2)? }),
    )?)
}

fn damaged() -> DbError {
    DbError::Invalid("that copy is damaged, or is not a copy of your notes".into())
}

/// A copy opened to be read, once it is known to be a sound database of notes.
fn open_copy(path: &Path) -> DbResult<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let verdict: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    let items: i64 =
        conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'items'", [], |r| r.get(0))?;
    if verdict != "ok" || items == 0 {
        return Err(damaged());
    }
    Ok(conn)
}

/// Every page of `from` into `to`, in one step, waiting a little for a database that is busy.
fn copy_pages(from: &Connection, to: &mut Connection) -> DbResult<()> {
    let backup = Backup::new(from, to)?;
    for _ in 0..50 {
        if backup.step(-1)? == StepResult::Done {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(DbError::Invalid("the database is busy; try again".into()))
}

/// `main` is the notes now, `earlier` the copy.
const COMPARE: &str = "
SELECT
  (SELECT COUNT(*) FROM earlier.items),
  (SELECT COUNT(*) FROM main.items n WHERE NOT EXISTS (SELECT 1 FROM earlier.items e WHERE e.id = n.id)),
  (SELECT COUNT(*) FROM earlier.items e WHERE NOT EXISTS (SELECT 1 FROM main.items n WHERE n.id = e.id)),
  (SELECT COUNT(*) FROM main.items n JOIN earlier.items e ON e.id = n.id
    WHERE n.kind IS NOT e.kind OR n.title IS NOT e.title OR n.body IS NOT e.body
       OR n.meta IS NOT e.meta OR n.pinned IS NOT e.pinned OR n.archived IS NOT e.archived)
";

impl Db {
    /// How the copy at `path` differs from the notes now. Changes neither.
    pub fn compare_with(&self, path: &Path) -> DbResult<Difference> {
        fn compare(conn: &Connection, path: &Path) -> DbResult<Difference> {
            conn.execute("ATTACH DATABASE ?1 AS earlier", [path.to_string_lossy()])?;
            let found = conn.query_row(COMPARE, [], |r| {
                let n = |i| r.get::<_, i64>(i).map(|v| v as u64);
                Ok(Difference { notes: n(0)?, gone: n(1)?, back: n(2)?, older: n(3)? })
            });
            conn.execute_batch("DETACH DATABASE earlier")?;
            Ok(found?)
        }
        open_copy(path)?; // attaching a missing file would make one
        match self.reader()? {
            Some(conn) => compare(&conn, path),
            None => compare(&self.conn(), path),
        }
    }

    /// What the notes hold now, in the terms of [`Summary`].
    pub fn summary(&self) -> DbResult<Summary> {
        summarize(&self.read())
    }

    /// The same for the copy at `path`, which is opened read-only and not checked any further (a
    /// copy that can't be read, or is from before the Trash, is an error).
    pub fn summary_of_copy(path: &Path) -> DbResult<Summary> {
        summarize(&Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?)
    }

    /// Whether the copy at `path` could be put back.
    pub fn check_copy(path: &Path) -> DbResult<()> {
        open_copy(path).map(|_| ())
    }

    /// Replace everything here (notes, Trash, history, the list of attached files) with what the
    /// copy at `path` holds.
    pub fn restore_from(&self, path: &Path) -> DbResult<()> {
        let source = open_copy(path)?;
        let mut conn = self.conn();
        copy_pages(&source, &mut conn)?;
        // Holding `conn` is fine: nothing takes the readers' lock and then waits for `conn`.
        self.forget_readers();
        Self::prepare(&conn)?; // tables added since the copy was made
        quiet_all_past(&conn)
    }

    /// A page-for-page copy into the new file `dest`, for a database too damaged for
    /// [`Db::backup_to`], which reads every row.
    pub fn copy_pages_to(&self, dest: &Path) -> DbResult<()> {
        let mut to = Connection::open(dest)?;
        copy_pages(&self.conn(), &mut to)
    }

    /// Whether there is neither a note nor anything in the Trash.
    pub fn holds_nothing(&self) -> DbResult<bool> {
        let n: i64 =
            self.conn().query_row("SELECT (SELECT COUNT(*) FROM items) + (SELECT COUNT(*) FROM trash)", [], |r| r.get(0))?;
        Ok(n == 0)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::db::ItemUpsertInput;

    fn save(db: &Db, id: &str, title: &str) {
        db.upsert(ItemUpsertInput { id: Some(id.into()), title: Some(title.into()), ..Default::default() }).unwrap();
    }

    fn titles(db: &Db) -> Vec<String> {
        let mut titles: Vec<String> = db.all_items().unwrap().into_iter().map(|i| i.title).collect();
        titles.sort();
        titles
    }

    #[test]
    fn a_copy_is_compared_and_then_put_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        save(&db, "a", "apples");
        save(&db, "b", "bread");
        save(&db, "t", "thrown away");
        db.delete("t").unwrap();
        let copy = dir.path().join("copy.db");
        db.backup_to(&copy).unwrap();

        save(&db, "a", "apricots"); // changed
        db.delete("b").unwrap(); // deleted
        save(&db, "c", "cheese"); // new
        db.empty_trash().unwrap();

        assert_eq!(db.compare_with(&copy).unwrap(), Difference { notes: 2, gone: 1, back: 1, older: 1 });
        assert_eq!(titles(&db), ["apricots", "cheese"], "comparing changes nothing");

        db.restore_from(&copy).unwrap();
        assert_eq!(titles(&db), ["apples", "bread"]);
        assert_eq!(db.trash().unwrap().total, 1, "the Trash goes back too");
        assert_eq!(db.search("bread").unwrap().len(), 1, "and the search index");
        assert!(db.search("cheese").unwrap().is_empty());
        assert_eq!(db.compare_with(&copy).unwrap(), Difference { notes: 2, ..Default::default() });
        // Still the same database: it saves, and another connection sees it.
        save(&db, "d", "dates");
        assert_eq!(titles(&Db::open(&dir.path().join("notes.db")).unwrap()), ["apples", "bread", "dates"]);
    }

    #[test]
    fn a_bad_copy_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        save(&db, "a", "apples");
        let junk = dir.path().join("junk.db");
        std::fs::write(&junk, "not a database, however long this line is made to be".repeat(100)).unwrap();
        let other = dir.path().join("other.db");
        Connection::open(&other).unwrap().execute_batch("CREATE TABLE pets (name TEXT)").unwrap();
        let missing = dir.path().join("missing.db");
        for path in [&junk, &other, &missing] {
            assert!(db.restore_from(path).is_err(), "{}", path.display());
            assert!(db.compare_with(path).is_err(), "{}", path.display());
        }
        assert!(!missing.exists());
        assert_eq!(titles(&db), ["apples"]);
    }

    #[test]
    fn a_copy_from_before_the_newer_tables_gets_them() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old.db");
        {
            let conn = Connection::open(&old).unwrap();
            conn.execute_batch(crate::db::SCHEMA).unwrap(); // no trash, history or attachments
            conn.execute_batch(
                "INSERT INTO items (id, title, created_at, updated_at)
                 VALUES ('a', 'apples', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
            )
            .unwrap();
        }
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        db.restore_from(&old).unwrap();
        assert_eq!(titles(&db), ["apples"]);
        db.delete("a").unwrap();
        assert_eq!(db.trash().unwrap().total, 1);
    }

    #[test]
    fn past_reminders_are_not_announced_again() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        for (id, at) in [("past", "2020-01-01T09:00:00Z"), ("later", "2999-01-01T09:00:00Z")] {
            db.upsert(ItemUpsertInput { id: Some(id.into()), meta: Some(json!({ "remind_at": at })), ..Default::default() })
                .unwrap();
        }
        let copy = dir.path().join("copy.db");
        db.backup_to(&copy).unwrap();
        db.restore_from(&copy).unwrap();
        let waiting: Vec<String> = db.unsent_reminders().unwrap().into_iter().map(|r| r.item_id).collect();
        assert_eq!(waiting, ["later"]);
    }

    #[test]
    fn nothing_here_means_no_notes_and_no_trash() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.holds_nothing().unwrap());
        save(&db, "a", "apples");
        db.delete("a").unwrap();
        assert!(!db.holds_nothing().unwrap());
    }
}
