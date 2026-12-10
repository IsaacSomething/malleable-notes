//! The data side of reminders (see `crate::reminders`): which items ask for one, and which
//! times have been announced.

use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::Value;

use super::{Db, DbResult};

/// The field of an item's `meta` that asks for a reminder.
const REMINDER_FIELD: &str = "remind_at";

/// `meta.remind_at` as SQL, `NULL` for an item with none. `table` is an alias with its dot, or empty.
/// `json_valid` comes first so that a `meta` that is not JSON (a hand-edited database) is no reason
/// for a statement that writes an item, or reads through the index, to fail.
fn remind_at(table: &str) -> String {
    format!("CASE WHEN json_valid({table}meta) THEN json_extract({table}meta, '$.{REMINDER_FIELD}') END")
}

/// An index of just the items that ask for a reminder, so finding them is not a read of every note.
/// The check runs every 5 seconds, and `meta` is stored after `body`, so without the index each
/// check read the whole text of every note (about 50 ms for 5,000 notes of 20 KB, with the one
/// database connection held the while). With it, the time does not depend on how many notes there are.
/// It is made by `Db::prepare`, so also in a database made before it, and in one put back from a copy.
pub(super) fn index_sql() -> String {
    let at = remind_at("");
    format!("CREATE INDEX IF NOT EXISTS idx_items_remind ON items(({at})) WHERE ({at}) IS NOT NULL")
}

/// The items asking for a reminder, with the time last announced for each. It names the index's
/// own expression and condition: the planner uses the index only for that text (a test checks it does).
fn unsent_sql() -> String {
    format!(
        "SELECT i.id, i.title, substr(i.body, 1, 400), i.meta, s.due
         FROM items i LEFT JOIN reminders_sent s ON s.item_id = i.id
         WHERE i.archived = 0 AND ({}) IS NOT NULL",
        remind_at("i.")
    )
}

/// Record the item's reminder as announced if its time is past: it is not news when a note is
/// brought in or put back from an earlier copy.
pub(super) fn quiet_if_past(conn: &Connection, item_id: &str, meta: &Value) -> DbResult<()> {
    let Some(due) = meta.get(REMINDER_FIELD).and_then(Value::as_str) else { return Ok(()) };
    if crate::reminders::parse_time(due).is_some_and(|time| time <= Utc::now()) {
        conn.execute("INSERT OR REPLACE INTO reminders_sent (item_id, due) VALUES (?1, ?2)", params![item_id, due])?;
    }
    Ok(())
}

/// [`quiet_if_past`] for every item there is.
pub(super) fn quiet_all_past(conn: &Connection) -> DbResult<()> {
    let mut stmt = conn.prepare("SELECT id, meta FROM items WHERE instr(meta, ?1) > 0")?;
    let rows = stmt
        .query_map([format!("\"{REMINDER_FIELD}\"")], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, meta) in rows {
        quiet_if_past(conn, &id, &serde_json::from_str(&meta).unwrap_or_default())?;
    }
    Ok(())
}

/// An item asking for a reminder that has not been announced.
#[derive(Debug, Clone)]
pub struct Reminder {
    pub item_id: String,
    pub title: String,
    /// The start of the item's text.
    pub body: String,
    /// `meta.remind_at`, as written.
    pub due: String,
}

impl Db {
    /// Items, not archived, whose `meta.remind_at` is a text other than the one last announced
    /// for them. Whether its time has come is for the caller to say.
    pub fn unsent_reminders(&self) -> DbResult<Vec<Reminder>> {
        let conn = self.read();
        // Through `idx_items_remind`: only the few items that ask for a reminder are read.
        let mut stmt = conn.prepare(&unsent_sql())?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (item_id, title, body, meta, sent) = row?;
            let meta: Value = serde_json::from_str(&meta).unwrap_or_default();
            let Some(due) = meta.get(REMINDER_FIELD).and_then(Value::as_str) else { continue };
            if sent.as_deref() != Some(due) {
                out.push(Reminder { item_id, title, body, due: due.to_string() });
            }
        }
        Ok(out)
    }

    /// Record that the item's reminder for the time `due` was announced.
    pub fn mark_reminder_sent(&self, item_id: &str, due: &str) -> DbResult<()> {
        self.conn().execute(
            "INSERT INTO reminders_sent (item_id, due) VALUES (?1, ?2)
             ON CONFLICT(item_id) DO UPDATE SET due = excluded.due",
            params![item_id, due],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::db::ItemUpsertInput;

    fn item(db: &Db, title: &str, meta: Value) -> String {
        db.upsert(ItemUpsertInput { title: Some(title.into()), meta: Some(meta), ..Default::default() })
            .unwrap()
            .id
    }

    fn titles(db: &Db) -> Vec<String> {
        let mut t: Vec<String> = db.unsent_reminders().unwrap().into_iter().map(|r| r.title).collect();
        t.sort();
        t
    }

    #[test]
    fn the_check_reads_the_index_not_every_note() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", unsent_sql()))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|step| step.contains("idx_items_remind")),
            "the check must go through the index, not scan the notes: {plan:?}"
        );
    }

    #[test]
    fn only_items_that_ask_for_a_reminder_are_found() {
        let db = Db::open_in_memory().unwrap();
        item(&db, "asks", json!({ "remind_at": "2030-01-01T09:00" }));
        item(&db, "plain", json!({ "status": "todo" }));
        // The words in another field's value, or inside a nested object, are not a request.
        item(&db, "mentions", json!({ "note": "the \"remind_at\" field" }));
        item(&db, "nested", json!({ "other": { "remind_at": "2030-01-01T09:00" } }));
        let archived = item(&db, "archived", json!({ "remind_at": "2030-01-01T09:00" }));
        db.upsert(ItemUpsertInput { id: Some(archived), archived: Some(true), ..Default::default() }).unwrap();
        assert_eq!(titles(&db), ["asks"]);
    }

    #[test]
    fn a_new_time_and_a_removed_field_follow_the_index() {
        let db = Db::open_in_memory().unwrap();
        let id = item(&db, "call", json!({ "remind_at": "2030-01-01T09:00" }));
        db.mark_reminder_sent(&id, "2030-01-01T09:00").unwrap();
        assert!(titles(&db).is_empty(), "announced");
        db.upsert(ItemUpsertInput { id: Some(id.clone()), meta: Some(json!({ "remind_at": "2030-02-01T09:00" })), ..Default::default() })
            .unwrap();
        assert_eq!(titles(&db), ["call"], "a new time is announced again");
        db.upsert(ItemUpsertInput { id: Some(id), meta: Some(json!({})), ..Default::default() }).unwrap();
        assert!(titles(&db).is_empty(), "removing the field cancels it");
    }

    #[test]
    fn a_meta_that_is_not_json_breaks_neither_writes_nor_the_check() {
        let db = Db::open_in_memory().unwrap();
        item(&db, "asks", json!({ "remind_at": "2030-01-01T09:00" }));
        let other = item(&db, "other", json!({}));
        // What a hand-edited database can hold: the index must not turn it into an error.
        db.conn().execute("UPDATE items SET meta = '{not json' WHERE id = ?1", [&other]).unwrap();
        db.conn().execute("UPDATE items SET title = 'renamed' WHERE id = ?1", [&other]).unwrap();
        assert_eq!(titles(&db), ["asks"]);
    }

    #[test]
    fn a_database_from_before_the_index_gets_it_at_open() {
        let db = Db::open_in_memory().unwrap();
        item(&db, "asks", json!({ "remind_at": "2030-01-01T09:00" }));
        db.conn().execute_batch("DROP INDEX idx_items_remind").unwrap();
        Db::prepare(&db.conn()).unwrap();
        let there: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'idx_items_remind'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(there, 1);
        assert_eq!(titles(&db), ["asks"], "and it holds what was already there");
    }
}
