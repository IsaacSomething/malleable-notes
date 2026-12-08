//! The data side of reminders (see `crate::reminders`): which items ask for one, and which
//! times have been announced.

use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::Value;

use super::{Db, DbResult};

/// The field of an item's `meta` that asks for a reminder.
const REMINDER_FIELD: &str = "remind_at";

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
        let conn = self.conn();
        // `instr` keeps this cheap: only the few items that mention the field are parsed.
        let mut stmt = conn.prepare(
            "SELECT i.id, i.title, substr(i.body, 1, 400), i.meta, s.due
             FROM items i LEFT JOIN reminders_sent s ON s.item_id = i.id
             WHERE i.archived = 0 AND instr(i.meta, ?1) > 0",
        )?;
        let rows = stmt.query_map([format!("\"{REMINDER_FIELD}\"")], |r| {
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
