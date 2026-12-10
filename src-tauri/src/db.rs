//! SQLite persistence: hybrid relational + JSON `meta` schema with FTS5 search.
//!
//! UI rewrites never touch this schema; features keep their extra fields in
//! `items.meta`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension, Row};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

mod notes;
pub use notes::{
    fit, NoteBrief, NoteFilter, NoteHit, NoteList, NoteSlice, NoteSort, SearchOutcome, DEFAULT_READ_CHARS,
    MAX_READ_CHARS,
};
mod reminders;
pub use reminders::Reminder;
mod history;
pub use history::{NoteVersions, NoteWithHistory, Trash};
mod attachments;
pub use attachments::Attachment;
mod import;
pub use import::{Incoming, ImportCounts};
mod restore;
pub use restore::{Difference, Summary};

pub const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_META_BYTES: usize = 256 * 1024;
pub const MAX_TITLE_CHARS: usize = 2_000;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the file could not be saved: {0}")]
    File(std::io::Error),
}

pub type DbResult<T> = Result<T, DbError>;

impl DbError {
    /// Whether SQLite says the file itself is bad, not that it is busy, unreadable or full.
    pub fn is_damage(&self) -> bool {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        matches!(self, Self::Sqlite(e) if matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)))
    }
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS items (
    rid         INTEGER PRIMARY KEY,           -- stable rowid for FTS (VACUUM-safe)
    id          TEXT NOT NULL UNIQUE,          -- UUIDv7: chronological, client-visible
    kind        TEXT NOT NULL DEFAULT 'note',
    title       TEXT NOT NULL DEFAULT '',
    body        TEXT NOT NULL DEFAULT '',
    meta        TEXT NOT NULL DEFAULT '{}',
    position    REAL NOT NULL DEFAULT 0.0,
    pinned      INTEGER NOT NULL DEFAULT 0,
    archived    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_items_kind_archived ON items(kind, archived, position);
CREATE INDEX IF NOT EXISTS idx_items_updated ON items(updated_at);

CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
    title,
    body,
    content='items',
    content_rowid='rid',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
    INSERT INTO items_fts(rowid, title, body) VALUES (new.rid, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, body) VALUES ('delete', old.rid, old.title, old.body);
END;
-- `UPDATE OF` fires for every update that lists the columns, changed or not, so pinning or
-- moving a note would index its whole text again; the WHEN keeps it to real changes.
-- (Earlier versions made this trigger without the WHEN: `init` replaces that one.)
CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE OF title, body ON items
WHEN old.title IS NOT new.title OR old.body IS NOT new.body BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, body) VALUES ('delete', old.rid, old.title, old.body);
    INSERT INTO items_fts(rowid, title, body) VALUES (new.rid, new.title, new.body);
END;

-- The reminder time already announced for an item (see reminders.rs). One row per item, so a new
-- time is announced again. Kept outside `items`, so announcing a reminder never edits a note.
CREATE TABLE IF NOT EXISTS reminders_sent (
    item_id TEXT PRIMARY KEY,
    due     TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS items_reminder_ad AFTER DELETE ON items BEGIN
    DELETE FROM reminders_sent WHERE item_id = old.id;
END;
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Set when `body` is only the start of the text, because a list or search asked for
    /// `body_chars`. Such an item must not be saved back as it is: see [`check`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub body_truncated: bool,
    pub meta: Value,
    pub position: f64,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Input for `items_upsert`. Every field except `id` is optional; on update,
/// omitted fields keep their stored values. `meta` replaces the stored object.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemUpsertInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub meta: Option<Value>,
    #[serde(default)]
    pub position: Option<f64>,
    #[serde(default, deserialize_with = "flexible_bool")]
    pub pinned: Option<bool>,
    #[serde(default, deserialize_with = "flexible_bool")]
    pub archived: Option<bool>,
    /// Only to catch a mistake: set on an item that came from a list or search with `body_chars`.
    #[serde(default, deserialize_with = "flexible_bool")]
    pub body_truncated: Option<bool>,
    // Accepted and ignored so a whole item can be passed back unchanged.
    #[serde(default)]
    pub created_at: Option<Value>,
    #[serde(default)]
    pub updated_at: Option<Value>,
}

/// Accept `true/false`, `0/1` and `null` for boolean flags.
fn flexible_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(b),
        Some(Value::Number(n)) => Some(n.as_f64().unwrap_or(0.0) != 0.0),
        Some(Value::String(s)) => Some(matches!(s.as_str(), "true" | "1")),
        Some(_) => None,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum KindFilter {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Deserialize)]
pub struct ListFilter {
    #[serde(default)]
    pub kind: Option<KindFilter>,
    /// Absent → only non-archived items. `null` → archived and non-archived.
    #[serde(default = "default_archived", deserialize_with = "flexible_bool")]
    pub archived: Option<bool>,
    #[serde(default, deserialize_with = "flexible_bool")]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub order_by: Option<String>,
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    /// Cut each item's `body` to this many characters (and mark it `body_truncated`), so a list of
    /// thousands of long notes is not sent whole. Absent: the whole text.
    #[serde(default)]
    pub body_chars: Option<u32>,
}

/// What `items_search` may be asked besides the words.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchOptions {
    /// Also find notes marked archived, which are otherwise left out.
    #[serde(default)]
    pub include_archived: bool,
    /// As in [`ListFilter`].
    #[serde(default)]
    pub body_chars: Option<u32>,
}

fn default_archived() -> Option<bool> {
    Some(false)
}

impl Default for ListFilter {
    fn default() -> Self {
        Self {
            kind: None,
            archived: Some(false),
            pinned: None,
            order_by: None,
            order: None,
            limit: None,
            offset: None,
            body_chars: None,
        }
    }
}

pub struct Db {
    /// The connection everything is written through (and read through, where there is no file: see
    /// [`Db::read`]).
    conn: Mutex<Connection>,
    /// The database file (`None` for an in-memory one), so a long read can use a connection of
    /// its own instead of holding up `conn`. See [`Db::reader`].
    path: Option<PathBuf>,
    /// Read-only connections that are not in use at the moment, for [`Db::read`] to lend.
    readers: Mutex<Vec<Connection>>,
}

/// How many idle read-only connections are kept. More can be open at once (one per read going on); the
/// ones beyond these are closed when their read is done.
const KEPT_READERS: usize = 4;

/// A connection for reading, from [`Db::read`]: one of the pool's read-only connections, which goes back
/// to the pool when this is dropped, or (an in-memory database has no second connection to open) the
/// shared one.
enum Reading<'a> {
    Pooled { db: &'a Db, conn: Option<Connection> },
    Shared(std::sync::MutexGuard<'a, Connection>),
}

impl std::ops::Deref for Reading<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Reading::Pooled { conn, .. } => conn.as_ref().expect("the connection is only taken when it is dropped"),
            Reading::Shared(guard) => guard,
        }
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if let Reading::Pooled { db, conn } = self {
            if let Some(conn) = conn.take() {
                let mut idle = db.readers.lock().unwrap_or_else(|e| e.into_inner());
                if idle.len() < KEPT_READERS {
                    idle.push(conn);
                }
            }
        }
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

const ITEM_COLS: &str =
    "id, kind, title, body, meta, position, pinned, archived, created_at, updated_at";

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<Item> {
    let meta_text: String = row.get(4)?;
    Ok(Item {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
        body_truncated: false,
        meta: serde_json::from_str(&meta_text).unwrap_or_else(|_| Value::Object(Map::new())),
        position: row.get(5)?,
        pinned: row.get::<_, i64>(6)? != 0,
        archived: row.get::<_, i64>(7)? != 0,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

/// The columns of an item. With `body_chars`, the text is cut in SQL to one character more than
/// that, so a long note is not read into memory whole, and one more than asked for tells a text that
/// was cut from one that just fits (see [`row_to_item_cut`]). `prefix` is a table alias with its dot.
fn item_cols(prefix: &str, body_chars: Option<u32>) -> String {
    ITEM_COLS
        .split(", ")
        .map(|col| match (col, body_chars) {
            ("body", Some(n)) => format!("substr({prefix}body, 1, {}) AS body", u64::from(n) + 1),
            _ => format!("{prefix}{col}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// [`row_to_item`] for columns made by [`item_cols`] with the same `body_chars`.
fn row_to_item_cut(row: &Row<'_>, body_chars: Option<u32>) -> rusqlite::Result<Item> {
    let mut item = row_to_item(row)?;
    if let Some(n) = body_chars {
        if let Some((at, _)) = item.body.char_indices().nth(n as usize) {
            item.body.truncate(at);
            item.body_truncated = true;
        }
    }
    Ok(item)
}

fn valid_ident(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The limits on what an item may hold, whichever way it comes in. Returns `meta` as it is stored
/// (`None`: none was given).
fn check(input: &ItemUpsertInput) -> DbResult<Option<String>> {
    if let Some(kind) = &input.kind {
        if !valid_ident(kind, 32) {
            return Err(DbError::Invalid(
                "kind must be 1-32 chars of letters, digits, '-' or '_'".into(),
            ));
        }
    }
    if let Some(id) = &input.id {
        if !valid_ident(id, 64) {
            return Err(DbError::Invalid(
                "id must be 1-64 chars of letters, digits, '-' or '_'".into(),
            ));
        }
    }
    if let Some(t) = &input.title {
        if t.chars().count() > MAX_TITLE_CHARS {
            return Err(DbError::Invalid(format!("title longer than {MAX_TITLE_CHARS} chars")));
        }
    }
    if let Some(b) = &input.body {
        if b.len() > MAX_BODY_BYTES {
            return Err(DbError::Invalid("body larger than 5 MB".into()));
        }
        if input.body_truncated == Some(true) {
            return Err(DbError::Invalid(
                "this item's text was cut short by body_chars, so saving it would replace the note with the cut text: \
                 read the whole note with notesApi.get(id) first, or leave `body` out to keep the stored text"
                    .into(),
            ));
        }
    }
    let meta_text = match &input.meta {
        None | Some(Value::Null) => None,
        Some(Value::Object(_)) => {
            let text = serde_json::to_string(input.meta.as_ref().unwrap()).unwrap();
            if text.len() > MAX_META_BYTES {
                return Err(DbError::Invalid("meta larger than 256 KB".into()));
            }
            Some(text)
        }
        Some(_) => return Err(DbError::Invalid("meta must be a JSON object".into())),
    };
    if let Some(p) = input.position {
        if !p.is_finite() {
            return Err(DbError::Invalid("position must be a finite number".into()));
        }
    }
    Ok(meta_text)
}

impl Db {
    pub fn open(path: &Path) -> DbResult<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    pub fn open_in_memory() -> DbResult<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> DbResult<Self> {
        Self::prepare(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
            readers: Mutex::new(Vec::new()),
        })
    }

    /// Settings and tables, for a database just opened or just put back from an earlier copy.
    fn prepare(conn: &Connection) -> DbResult<()> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // A database made before the update trigger had its WHEN clause: drop that one so the
        // schema below makes the new one. Only then, so nothing is rewritten on every start.
        let old_trigger: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'items_au' AND sql NOT LIKE '%WHEN%'",
            [],
            |r| r.get(0),
        )?;
        if old_trigger > 0 {
            conn.execute_batch("DROP TRIGGER items_au")?;
        }
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(&reminders::index_sql())?;
        conn.execute_batch(history::SCHEMA)?;
        conn.execute_batch(attachments::SCHEMA)?;
        Ok(())
    }

    /// A read-only connection of its own, for work that reads the whole database (backups,
    /// export). The notes are in write-ahead mode, where a reader never holds up the writer, so
    /// the app stays responsive however long this takes; going through `conn` instead would
    /// make every other operation wait for it. `None` for an in-memory database, which has no
    /// file to open a second time (callers then use `conn`).
    fn reader(&self) -> DbResult<Option<Connection>> {
        let Some(path) = &self.path else { return Ok(None) };
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Some(conn))
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the connection usable.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A connection to read through, for a query that changes nothing: listing, searching, opening a
    /// note, counting. `conn` is one connection that every write and every read waited for in turn, so a
    /// save, an import or the first read after a restore held up the page's list, the AI's note tools and
    /// the reminder check. In write-ahead mode a reader never waits for the writer and sees what was
    /// committed when it began, which is everything this program has finished writing: a read that
    /// starts after `upsert` returned finds the note.
    ///
    /// The connections are kept for the next read (a new one has to learn the schema and has an empty
    /// cache). Anything that attaches a database, or reads for as long as a backup does, uses
    /// [`Db::reader`] and a connection of its own instead. If a read-only connection can't be had the shared
    /// one is used, as before.
    fn read(&self) -> Reading<'_> {
        let Some(path) = &self.path else { return Reading::Shared(self.conn()) };
        let idle = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let conn = match idle {
            Some(conn) => conn,
            None => match self.reader() {
                Ok(Some(conn)) => conn,
                Ok(None) => return Reading::Shared(self.conn()),
                Err(e) => {
                    tracing::warn!("could not open {} to read: {e}; using the writing connection", path.display());
                    return Reading::Shared(self.conn());
                }
            },
        };
        Reading::Pooled { db: self, conn: Some(conn) }
    }

    /// Close the idle read connections, after the whole database was replaced under them (see
    /// `restore_from`). They would carry on correctly (SQLite notices a changed file), but there is
    /// no reason to rely on that for the one operation that rewrites every page.
    fn forget_readers(&self) {
        self.readers.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn list(&self, filter: &ListFilter) -> DbResult<Vec<Item>> {
        let mut sql = format!("SELECT {} FROM items WHERE 1=1", item_cols("", filter.body_chars));
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        match &filter.kind {
            Some(KindFilter::One(k)) => {
                sql.push_str(" AND kind = ?");
                args.push(k.clone().into());
            }
            Some(KindFilter::Many(ks)) if !ks.is_empty() => {
                sql.push_str(" AND kind IN (");
                sql.push_str(&vec!["?"; ks.len()].join(","));
                sql.push(')');
                args.extend(ks.iter().cloned().map(Into::into));
            }
            _ => {}
        }
        if let Some(a) = filter.archived {
            sql.push_str(" AND archived = ?");
            args.push((a as i64).into());
        }
        if let Some(p) = filter.pinned {
            sql.push_str(" AND pinned = ?");
            args.push((p as i64).into());
        }
        let col = match filter.order_by.as_deref().unwrap_or("updated_at") {
            "position" => "position",
            "created_at" => "created_at",
            "title" => "title COLLATE NOCASE",
            "updated_at" => "updated_at",
            other => {
                return Err(DbError::Invalid(format!(
                    "order_by must be one of position, created_at, updated_at, title (got {other:?})"
                )))
            }
        };
        let default_dir = if col == "position" || col.starts_with("title") {
            "ASC"
        } else {
            "DESC"
        };
        let dir = match filter.order.as_deref() {
            None => default_dir,
            Some(o) if o.eq_ignore_ascii_case("asc") => "ASC",
            Some(o) if o.eq_ignore_ascii_case("desc") => "DESC",
            Some(o) => return Err(DbError::Invalid(format!("order must be asc or desc (got {o:?})"))),
        };
        let limit = filter.limit.unwrap_or(1000).min(10_000);
        let offset = filter.offset.unwrap_or(0);
        sql.push_str(&format!(" ORDER BY {col} {dir}, rid {dir} LIMIT {limit} OFFSET {offset}"));
        let conn = self.read();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| row_to_item_cut(r, filter.body_chars))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Item>> {
        let conn = self.read();
        Ok(conn
            .query_row(
                &format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"),
                [id],
                row_to_item,
            )
            .optional()?)
    }

    pub fn upsert(&self, input: ItemUpsertInput) -> DbResult<Item> {
        let meta_text = check(&input)?;

        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ts = now();
        let existing = match &input.id {
            Some(id) => tx
                .query_row(
                    &format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"),
                    [id],
                    row_to_item,
                )
                .optional()?,
            None => None,
        };
        let id = match existing {
            Some(old) => {
                let title = input.title.unwrap_or_else(|| old.title.clone());
                let body = input.body.unwrap_or_else(|| old.body.clone());
                let meta = meta_text.unwrap_or_else(|| old.meta.to_string());
                // A copy of what this replaces, if it is worth keeping (see history.rs).
                history::before_update(&tx, &old, &title, &body, &meta, &ts)?;
                tx.execute(
                    "UPDATE items SET kind=?2, title=?3, body=?4, meta=?5, position=?6,
                       pinned=?7, archived=?8, updated_at=?9 WHERE id=?1",
                    params![
                        old.id,
                        input.kind.unwrap_or(old.kind),
                        title,
                        body,
                        meta,
                        input.position.unwrap_or(old.position),
                        input.pinned.unwrap_or(old.pinned) as i64,
                        input.archived.unwrap_or(old.archived) as i64,
                        ts,
                    ],
                )?;
                old.id
            }
            None => {
                let id = input
                    .id
                    .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
                let kind = input.kind.unwrap_or_else(|| "note".into());
                let position = match input.position {
                    Some(p) => p,
                    None => tx.query_row(
                        "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE kind = ?1",
                        [&kind],
                        |r| r.get::<_, f64>(0),
                    )?,
                };
                tx.execute(
                    "INSERT INTO items (id, kind, title, body, meta, position, pinned, archived,
                       created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)",
                    params![
                        id,
                        kind,
                        input.title.unwrap_or_default(),
                        input.body.unwrap_or_default(),
                        meta_text.unwrap_or_else(|| "{}".into()),
                        position,
                        input.pinned.unwrap_or(false) as i64,
                        input.archived.unwrap_or(false) as i64,
                        ts,
                    ],
                )?;
                id
            }
        };
        let item = tx.query_row(
            &format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"),
            [&id],
            row_to_item,
        )?;
        tx.commit()?;
        Ok(item)
    }

    /// How many items are stored, of every kind (what "Start over" would erase).
    pub fn count(&self) -> DbResult<u64> {
        let n: i64 = self.read().query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// Every item of every kind, archived or not, oldest first (for export).
    pub fn all_items(&self) -> DbResult<Vec<Item>> {
        fn read(conn: &Connection) -> DbResult<Vec<Item>> {
            let mut stmt = conn.prepare(&format!(
                "SELECT {ITEM_COLS} FROM items ORDER BY created_at ASC, rid ASC"
            ))?;
            let rows = stmt.query_map([], row_to_item)?;
            Ok(rows.collect::<Result<_, _>>()?)
        }
        match self.reader()? {
            Some(conn) => read(&conn),
            None => read(&self.conn()),
        }
    }

    /// Write a compact, consistent copy of the whole database to `dest`, which must not exist
    /// yet. Safe while the app is running: it reads one snapshot on a connection of its own, and
    /// notes keep being saved and searched meanwhile (they are not in the copy if made after it
    /// started).
    pub fn backup_to(&self, dest: &Path) -> DbResult<()> {
        let dest = dest.to_string_lossy().into_owned();
        match self.reader()? {
            // VACUUM INTO only writes the new file, so a read-only connection may run it.
            Some(conn) => conn.execute("VACUUM INTO ?1", [dest])?,
            None => self.conn().execute("VACUUM INTO ?1", [dest])?,
        };
        Ok(())
    }

    /// Permanently delete every item, its search index, the Trash, the history and the
    /// record of attached files (the files are `crate::attachments`' to remove); returns how many items. It all commits together or not at all. Afterwards
    /// the file is compacted and the write-ahead log emptied (best effort), so
    /// the old text is not left lying in the database files.
    pub fn erase_all(&self) -> DbResult<u64> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let removed = tx.execute("DELETE FROM items", [])?;
        tx.execute("DELETE FROM trash", [])?;
        tx.execute("DELETE FROM item_versions", [])?;
        tx.execute("DELETE FROM attachments", [])?;
        // The index mirrors an external table; its own delete markers would
        // otherwise keep the old words until a later merge.
        tx.execute("INSERT INTO items_fts(items_fts) VALUES('delete-all')", [])?;
        tx.commit()?;
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        let _ = conn.execute_batch("VACUUM");
        Ok(removed as u64)
    }

    /// Full-text search over title and body. User text is turned into quoted
    /// prefix terms, so FTS5 syntax characters can never cause an error.
    pub fn search(&self, query: &str) -> DbResult<Vec<Item>> {
        self.search_with(query, &SearchOptions::default())
    }

    /// [`search`](Self::search) with the choices of [`SearchOptions`].
    pub fn search_with(&self, query: &str, options: &SearchOptions) -> DbResult<Vec<Item>> {
        let Some(fts) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let archived = if options.include_archived { "" } else { " AND i.archived = 0" };
        let conn = self.read();
        let mut stmt = conn.prepare(&format!(
            "SELECT {cols} FROM items_fts f JOIN items i ON i.rid = f.rowid
             WHERE items_fts MATCH ?1{archived}
             ORDER BY bm25(items_fts, 5.0, 1.0) LIMIT 200",
            cols = item_cols("i.", options.body_chars)
        ))?;
        let rows = stmt.query_map([fts], |r| row_to_item_cut(r, options.body_chars))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Structural summary of the data for AI agents, with note text redacted.
    pub fn inspect_shape(&self, share_enum_values: bool) -> DbResult<Value> {
        let conn = self.read();
        let mut stmt = conn.prepare(
            "SELECT kind, meta, length(title), length(body), pinned, archived FROM items
             ORDER BY updated_at DESC",
        )?;
        struct Row {
            kind: String,
            meta: Value,
            title_len: i64,
            body_len: i64,
            pinned: bool,
            archived: bool,
        }
        let rows: Vec<Row> = stmt
            .query_map([], |r| {
                let meta: String = r.get(1)?;
                Ok(Row {
                    kind: r.get(0)?,
                    meta: serde_json::from_str(&meta).unwrap_or(Value::Null),
                    title_len: r.get(2)?,
                    body_len: r.get(3)?,
                    pinned: r.get::<_, i64>(4)? != 0,
                    archived: r.get::<_, i64>(5)? != 0,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut kinds: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        #[derive(Default)]
        struct KeyStats {
            count: u64,
            types: BTreeMap<&'static str, u64>,
            strings: BTreeSet<String>,
            too_many: bool,
        }
        let mut keys: BTreeMap<String, KeyStats> = BTreeMap::new();
        let visit = |path: String, v: &Value, keys: &mut BTreeMap<String, KeyStats>| {
            let st = keys.entry(path).or_default();
            st.count += 1;
            *st.types.entry(type_name(v)).or_default() += 1;
            if let Value::String(s) = v {
                if s.chars().count() <= 24 && !st.too_many {
                    st.strings.insert(s.clone());
                    if st.strings.len() > 8 {
                        st.too_many = true;
                        st.strings.clear();
                    }
                } else {
                    st.too_many = true;
                    st.strings.clear();
                }
            }
        };
        for r in &rows {
            let e = kinds.entry(r.kind.clone()).or_default();
            e.0 += 1;
            if r.archived {
                e.1 += 1;
            }
            if let Value::Object(m) = &r.meta {
                for (k, v) in m {
                    visit(k.clone(), v, &mut keys);
                    if let Value::Object(inner) = v {
                        for (k2, v2) in inner {
                            visit(format!("{k}.{k2}"), v2, &mut keys);
                        }
                    }
                }
            }
        }

        let enum_values: HashMap<&str, Vec<&String>> = keys
            .iter()
            .filter(|(_, st)| share_enum_values && !st.too_many && !st.strings.is_empty())
            .map(|(k, st)| (k.as_str(), st.strings.iter().collect()))
            .collect();

        let meta_keys: Map<String, Value> = keys
            .iter()
            .map(|(k, st)| {
                let mut o = Map::new();
                o.insert("count".into(), st.count.into());
                o.insert(
                    "types".into(),
                    Value::Object(st.types.iter().map(|(t, n)| (t.to_string(), (*n).into())).collect()),
                );
                if let Some(vals) = enum_values.get(k.as_str()) {
                    o.insert("values".into(), serde_json::json!(vals));
                }
                (k.clone(), Value::Object(o))
            })
            .collect();

        let redact_meta = |v: &Value, prefix: &str| -> Value {
            fn go(v: &Value, path: &str, enums: &HashMap<&str, Vec<&String>>) -> Value {
                match v {
                    Value::Object(m) => Value::Object(
                        m.iter()
                            .map(|(k, v)| {
                                let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                                (k.clone(), go(v, &p, enums))
                            })
                            .collect(),
                    ),
                    Value::String(s) if enums.get(path).is_some_and(|vals| vals.contains(&s)) => {
                        Value::String(s.clone())
                    }
                    Value::Array(a) => Value::String(format!("<array of {}>", a.len())),
                    other => Value::String(format!("<{}>", type_name(other))),
                }
            }
            go(v, prefix, &enum_values)
        };

        let samples: Vec<Value> = rows
            .iter()
            .take(3)
            .map(|r| {
                serde_json::json!({
                    "kind": r.kind,
                    "title": format!("<redacted {} chars>", r.title_len),
                    "body": format!("<redacted {} chars>", r.body_len),
                    "meta": redact_meta(&r.meta, ""),
                    "pinned": r.pinned,
                    "archived": r.archived,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "total_items": rows.len(),
            "kinds": kinds.iter().map(|(k, (n, a))| (k.clone(), serde_json::json!({"count": n, "archived": a}))).collect::<Map<_, _>>(),
            "meta_keys": meta_keys,
            "samples": samples,
            "note": "Titles and bodies are redacted. 'values' lists short, low-cardinality strings seen for a key."
        }))
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Turn free text into a safe FTS5 query: every term quoted, prefix-matched,
/// implicitly AND-ed. Returns `None` for an empty query.
pub fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|t| t.replace('"', ""))
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .map(|t| format!("\"{t}\"*"))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn note(title: &str, body: &str) -> ItemUpsertInput {
        ItemUpsertInput {
            title: Some(title.into()),
            body: Some(body.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_list_can_ask_for_the_start_of_each_text_and_is_told_which_were_cut() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("long", &"word ".repeat(1000))).unwrap();
        db.upsert(note("exact", "12345")).unwrap();
        db.upsert(note("short", "abc")).unwrap();
        db.upsert(note("accents", "éééééééééé")).unwrap();
        let by_title = |cut| {
            let filter = ListFilter { body_chars: cut, ..Default::default() };
            let mut items = db.list(&filter).unwrap();
            items.sort_by(|a, b| a.title.cmp(&b.title));
            items
        };

        let whole = by_title(None);
        assert!(whole.iter().all(|i| !i.body_truncated));
        assert_eq!(whole.iter().find(|i| i.title == "long").unwrap().body.len(), 5000);

        let cut = by_title(Some(5));
        let get = |title: &str| cut.iter().find(|i| i.title == title).unwrap().clone();
        assert_eq!((get("long").body.as_str(), get("long").body_truncated), ("word ", true));
        assert_eq!((get("exact").body.as_str(), get("exact").body_truncated), ("12345", false), "a text that just fits is not cut");
        assert_eq!((get("short").body.as_str(), get("short").body_truncated), ("abc", false));
        // Characters, not bytes: never in the middle of one.
        assert_eq!((get("accents").body.as_str(), get("accents").body_truncated), ("ééééé", true));

        let none = by_title(Some(0));
        assert!(none.iter().all(|i| i.body.is_empty()));
        assert_eq!(none.iter().filter(|i| i.body_truncated).count(), 4, "all have text, so all are cut");
        // Everything but the text is as it was.
        assert_eq!(none[0].title, whole[0].title);
        assert_eq!(none[0].meta, whole[0].meta);
    }

    #[test]
    fn a_cut_item_is_not_serialised_with_a_flag_unless_cut() {
        let db = Db::open_in_memory().unwrap();
        let saved = db.upsert(note("a", "short")).unwrap();
        assert!(serde_json::to_value(&saved).unwrap().get("body_truncated").is_none());
        let cut = db.list(&ListFilter { body_chars: Some(2), ..Default::default() }).unwrap();
        assert_eq!(serde_json::to_value(&cut[0]).unwrap()["body_truncated"], true);
    }

    #[test]
    fn a_cut_text_cannot_be_saved_over_the_whole_one() {
        let db = Db::open_in_memory().unwrap();
        let whole = "line\n".repeat(500);
        let saved = db.upsert(note("long", &whole)).unwrap();
        let cut = db.list(&ListFilter { body_chars: Some(10), ..Default::default() }).unwrap().remove(0);
        assert!(cut.body_truncated);

        // What a page does to "pass a whole item back": sent as JSON, flag and all.
        let back: ItemUpsertInput = serde_json::from_value(serde_json::to_value(&cut).unwrap()).unwrap();
        let err = db.upsert(back).unwrap_err().to_string();
        assert!(err.contains("body_chars") && err.contains("notesApi.get"), "{err}");
        assert_eq!(db.get(&saved.id).unwrap().unwrap().body, whole, "the stored text is as it was");

        // Without the text, the other fields can still be changed.
        let mut without = serde_json::to_value(&cut).unwrap();
        without.as_object_mut().unwrap().remove("body");
        let pinned: ItemUpsertInput = serde_json::from_value(without).unwrap();
        db.upsert(ItemUpsertInput { pinned: Some(true), ..pinned }).unwrap();
        let after = db.get(&saved.id).unwrap().unwrap();
        assert!(after.pinned);
        assert_eq!(after.body, whole);
    }

    #[test]
    fn a_search_can_include_archived_notes_and_cut_the_text() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("fence", &format!("paint the fence {}", "x".repeat(300)))).unwrap();
        let old = db.upsert(note("old fence", "rotten")).unwrap();
        db.upsert(ItemUpsertInput { id: Some(old.id.clone()), archived: Some(true), ..Default::default() }).unwrap();

        assert_eq!(db.search("fence").unwrap().len(), 1, "archived notes are left out unless asked for");
        let options = SearchOptions { include_archived: true, body_chars: Some(20) };
        let found = db.search_with("fence", &options).unwrap();
        assert_eq!(found.len(), 2);
        let live = found.iter().find(|i| i.title == "fence").unwrap();
        assert_eq!(live.body, "paint the fence xxxx");
        assert!(live.body_truncated);
        assert!(!found.iter().find(|i| i.id == old.id).unwrap().body_truncated);
    }

    /// What the search index holds, as bytes: it changes whenever anything is (re)indexed.
    fn index_state(db: &Db) -> Vec<(i64, Vec<u8>)> {
        let conn = db.conn();
        let mut stmt = conn.prepare("SELECT id, block FROM items_fts_data ORDER BY id").unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    }

    #[test]
    fn a_change_that_is_not_to_the_text_does_not_reindex_it() {
        let db = Db::open_in_memory().unwrap();
        let first = db.upsert(note("Groceries", "milk and eggs")).unwrap();
        let before = index_state(&db);

        // Pinning, archiving and moving change no text.
        let id = Some(first.id.clone());
        db.upsert(ItemUpsertInput { id: id.clone(), pinned: Some(true), ..Default::default() }).unwrap();
        db.upsert(ItemUpsertInput { id: id.clone(), archived: Some(true), position: Some(9.0), ..Default::default() })
            .unwrap();
        // A whole item passed back as it was is no change either.
        db.upsert(ItemUpsertInput { id: id.clone(), ..note("Groceries", "milk and eggs") }).unwrap();
        assert_eq!(index_state(&db), before, "the text was indexed again though it did not change");

        // Changed text is indexed: the new words are found and the old ones are gone.
        db.upsert(ItemUpsertInput { id, body: Some("bread and jam".into()), archived: Some(false), ..Default::default() })
            .unwrap();
        assert_ne!(index_state(&db), before);
        assert_eq!(db.search("bread").unwrap().len(), 1);
        assert!(db.search("milk").unwrap().is_empty());
        assert_eq!(db.search("groceries").unwrap().len(), 1);
    }

    #[test]
    fn a_database_from_before_the_fix_gets_the_new_trigger() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        let id = {
            let db = Db::open(&path).unwrap();
            let id = db.upsert(note("Groceries", "milk and eggs")).unwrap().id;
            // Put the trigger back the way earlier versions made it.
            let conn = db.conn();
            conn.execute_batch(
                "DROP TRIGGER items_au;
                 CREATE TRIGGER items_au AFTER UPDATE OF title, body ON items BEGIN
                     INSERT INTO items_fts(items_fts, rowid, title, body) VALUES ('delete', old.rid, old.title, old.body);
                     INSERT INTO items_fts(rowid, title, body) VALUES (new.rid, new.title, new.body);
                 END;",
            )
            .unwrap();
            id
        };
        let db = Db::open(&path).unwrap();
        let before = index_state(&db);
        db.upsert(ItemUpsertInput { id: Some(id), pinned: Some(true), ..Default::default() }).unwrap();
        assert_eq!(index_state(&db), before);
        assert_eq!(db.search("milk").unwrap().len(), 1);
    }

    #[test]
    fn crud_and_partial_update() {
        let db = Db::open_in_memory().unwrap();
        let a = db.upsert(note("Groceries", "milk and eggs")).unwrap();
        assert_eq!(a.kind, "note");
        assert_eq!(a.meta, json!({}));
        assert_eq!(a.position, 1.0);

        let b = db
            .upsert(ItemUpsertInput {
                id: Some(a.id.clone()),
                meta: Some(json!({"status": "todo"})),
                pinned: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(b.title, "Groceries", "omitted fields keep their values");
        assert_eq!(b.meta, json!({"status": "todo"}));
        assert!(b.pinned);
        assert_eq!(b.created_at, a.created_at);

        assert_eq!(db.get(&a.id).unwrap().unwrap(), b);
        assert!(db.delete(&a.id).unwrap());
        assert!(db.get(&a.id).unwrap().is_none());
        assert!(!db.delete(&a.id).unwrap());
    }

    #[test]
    fn erase_all_clears_items_and_the_search_index() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("Groceries", "milk and eggs")).unwrap();
        db.upsert(note("Plans", "paint the fence")).unwrap();
        assert_eq!(db.count().unwrap(), 2);
        assert_eq!(db.search("milk").unwrap().len(), 1);

        assert_eq!(db.erase_all().unwrap(), 2);
        assert_eq!(db.count().unwrap(), 0);
        assert!(db.search("milk").unwrap().is_empty());
        // Still usable afterwards, and nothing from before leaks into new notes.
        let fresh = db.upsert(note("Fresh start", "hello")).unwrap();
        assert_eq!(db.count().unwrap(), 1);
        assert_eq!(db.search("hello").unwrap()[0].id, fresh.id);
        assert!(db.search("fence").unwrap().is_empty());
        assert_eq!(db.erase_all().unwrap(), 1);
        assert_eq!(db.erase_all().unwrap(), 0, "erasing an empty database is fine");
    }

    #[test]
    fn list_filters() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("one", "")).unwrap();
        let t = db
            .upsert(ItemUpsertInput {
                kind: Some("todo".into()),
                title: Some("two".into()),
                ..Default::default()
            })
            .unwrap();
        db.upsert(ItemUpsertInput {
            id: Some(t.id.clone()),
            archived: Some(true),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(db.list(&ListFilter::default()).unwrap().len(), 1);
        let all: ListFilter = serde_json::from_value(json!({"archived": null})).unwrap();
        assert_eq!(db.list(&all).unwrap().len(), 2);
        let todos: ListFilter = serde_json::from_value(json!({"kind": ["todo"], "archived": true})).unwrap();
        assert_eq!(db.list(&todos).unwrap()[0].title, "two");
        let bad: ListFilter = serde_json::from_value(json!({"order_by": "rid; DROP TABLE items"})).unwrap();
        assert!(db.list(&bad).is_err());
    }

    #[test]
    fn fts_tracks_updates_and_deletes() {
        let db = Db::open_in_memory().unwrap();
        let a = db.upsert(note("Kanban ideas", "columns and swimlanes")).unwrap();
        assert_eq!(db.search("swim").unwrap().len(), 1);
        db.upsert(ItemUpsertInput {
            id: Some(a.id.clone()),
            body: Some("habit tracker".into()),
            ..Default::default()
        })
        .unwrap();
        assert!(db.search("swimlanes").unwrap().is_empty());
        assert_eq!(db.search("habit").unwrap().len(), 1);
        assert_eq!(db.search("kanban HABIT").unwrap().len(), 1);
        db.delete(&a.id).unwrap();
        assert!(db.search("habit").unwrap().is_empty());
    }

    #[test]
    fn search_is_injection_safe() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("quote \"test\"", "a OR b NEAR(c)")).unwrap();
        for q in ["\"", "a OR", "NEAR(", "*", "title:x", "-", "(((", ""] {
            db.search(q).unwrap();
        }
        assert_eq!(fts_query("foo \"bar"), Some("\"foo\"* \"bar\"*".into()));
        assert_eq!(fts_query("  ** "), None);
    }

    #[test]
    fn validation() {
        let db = Db::open_in_memory().unwrap();
        let bad_meta = ItemUpsertInput { meta: Some(json!([1, 2])), ..Default::default() };
        assert!(db.upsert(bad_meta).is_err());
        let bad_kind = ItemUpsertInput { kind: Some("no spaces".into()), ..Default::default() };
        assert!(db.upsert(bad_kind).is_err());
        let input: ItemUpsertInput =
            serde_json::from_value(json!({"title": "x", "pinned": 1, "created_at": "whatever"})).unwrap();
        assert!(db.upsert(input).unwrap().pinned);
    }

    #[test]
    fn inspect_shape_redacts() {
        let db = Db::open_in_memory().unwrap();
        for (i, status) in ["todo", "doing", "done"].iter().enumerate() {
            db.upsert(ItemUpsertInput {
                kind: Some("task".into()),
                title: Some(format!("secret title {i}")),
                body: Some("very private body".into()),
                meta: Some(json!({"status": status, "priority": i, "notes": "a long free-text field that is private"})),
                ..Default::default()
            })
            .unwrap();
        }
        let shape = db.inspect_shape(true).unwrap();
        let text = shape.to_string();
        assert!(!text.contains("secret"));
        assert!(!text.contains("private"));
        assert_eq!(shape["kinds"]["task"]["count"], 3);
        assert_eq!(shape["meta_keys"]["status"]["values"], json!(["doing", "done", "todo"]));
        assert!(shape["meta_keys"]["notes"].get("values").is_none());
        assert_eq!(shape["samples"][0]["meta"]["priority"], "<number>");
        let hidden = db.inspect_shape(false).unwrap();
        assert!(hidden["meta_keys"]["status"].get("values").is_none());
    }

    #[test]
    fn a_backup_and_an_export_do_not_wait_for_the_notes_connection() {
        let dir = tempfile::tempdir().unwrap();
        let db = std::sync::Arc::new(Db::open(&dir.path().join("n.db")).unwrap());
        db.upsert(note("kept", "text")).unwrap(); // still in the write-ahead log, not the main file
        let copy = dir.path().join("copy.db");

        // The notes connection is busy, as it is during any other long operation.
        let busy = db.conn();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = db.clone();
        let target = copy.clone();
        std::thread::spawn(move || {
            let made = worker.backup_to(&target).and_then(|()| worker.all_items().map(|items| items.len()));
            let _ = tx.send(made.map_err(|e| e.to_string()));
        });
        let exported = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the backup and export waited for the notes connection")
            .expect("the backup and export failed");
        drop(busy);

        assert_eq!(exported, 1);
        assert_eq!(Db::open(&copy).unwrap().count().unwrap(), 1, "the copy has the note");
    }

    #[test]
    fn reading_the_notes_does_not_wait_for_the_writing_connection() {
        let dir = tempfile::tempdir().unwrap();
        let db = std::sync::Arc::new(Db::open(&dir.path().join("n.db")).unwrap());
        let saved = db.upsert(note("kept", "some text about gardens")).unwrap();

        // A long write (an import, the first save after a restore) has the notes connection.
        let busy = db.conn();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = db.clone();
        let id = saved.id.clone();
        std::thread::spawn(move || {
            let read = || -> DbResult<_> {
                let listed = worker.list(&ListFilter::default())?.len();
                let got = worker.get(&id)?.is_some();
                let found = worker.search("garden")?.len();
                let counted = worker.count()?;
                worker.inspect_shape(false)?;
                let brief = worker.list_notes(&NoteFilter::default(), NoteSort::Updated, true, 10, 0)?.total_matching;
                let hits = worker.search_notes("gardens", &NoteFilter::default(), 5)?.hits.len();
                let slice = worker.read_note(&id, 0, 100)?.is_some();
                let reminders = worker.unsent_reminders()?.len();
                Ok((listed, got, found, counted, brief, hits, slice, reminders))
            };
            let _ = tx.send(read().map_err(|e| e.to_string()));
        });
        let read = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a read waited for the notes connection")
            .expect("a read failed");
        drop(busy);
        assert_eq!(read, (1, true, 1, 1, 1, 1, true, 0));
    }

    #[test]
    fn a_read_after_a_write_has_finished_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("n.db")).unwrap();
        for round in 0..30 {
            let saved = db.upsert(note(&format!("note {round}"), "first text")).unwrap();
            assert_eq!(db.list(&ListFilter::default()).unwrap().len(), round + 1);
            assert_eq!(db.get(&saved.id).unwrap().unwrap().body, "first text");
            db.upsert(ItemUpsertInput { id: Some(saved.id.clone()), body: Some("second text".into()), ..Default::default() })
                .unwrap();
            assert_eq!(db.get(&saved.id).unwrap().unwrap().body, "second text", "round {round}");
            assert_eq!(db.search("second").unwrap().len(), round + 1);
            assert_eq!(db.search("first").unwrap().len(), 0, "the old text is not found any more");
        }
        let one = db.list(&ListFilter::default()).unwrap().remove(0);
        db.delete(&one.id).unwrap();
        assert!(db.get(&one.id).unwrap().is_none(), "a deleted note is gone at once");
        assert_eq!(db.count().unwrap(), 29);
    }

    #[test]
    fn read_connections_are_reused_and_not_hoarded() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("n.db")).unwrap();
        db.upsert(note("a", "b")).unwrap();
        let idle = |db: &Db| db.readers.lock().unwrap().len();
        assert_eq!(idle(&db), 0, "none is opened before it is needed");
        db.get("x").unwrap();
        db.list(&ListFilter::default()).unwrap();
        assert_eq!(idle(&db), 1, "the same connection serves one read after another");

        // Many reads at once: each has a connection, and only a few are kept afterwards.
        let lent: Vec<_> = (0..KEPT_READERS + 3).map(|_| db.read()).collect();
        assert!(lent.iter().all(|c| c.query_row("SELECT COUNT(*) FROM items", [], |r| r.get::<_, i64>(0)).unwrap() == 1));
        drop(lent);
        assert_eq!(idle(&db), KEPT_READERS);
        db.forget_readers();
        assert_eq!(idle(&db), 0);
        assert_eq!(db.count().unwrap(), 1, "and they are opened again as needed");
    }

    #[test]
    fn an_in_memory_database_reads_through_its_only_connection() {
        let db = Db::open_in_memory().unwrap();
        db.upsert(note("a", "b")).unwrap();
        assert_eq!(db.list(&ListFilter::default()).unwrap().len(), 1);
        assert_eq!(db.readers.lock().unwrap().len(), 0);
    }

    #[test]
    fn fts5_available_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("n.db")).unwrap();
        db.upsert(note("persisted", "")).unwrap();
        drop(db);
        let db = Db::open(&dir.path().join("n.db")).unwrap();
        assert_eq!(db.search("persist").unwrap().len(), 1);
    }
}
