//! Notes brought in from outside (`crate::import`). Only ever an addition: nothing here changes or
//! replaces a note that is already in the app, so bringing the same thing in twice adds it once.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{check, now, reminders::quiet_if_past, row_to_item, Db, DbResult, Item, ItemUpsertInput, ITEM_COLS};

/// A note as it was read from a file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Incoming {
    /// The id it had where it came from. A text file from elsewhere has none.
    pub id: Option<String>,
    /// `None` is a note.
    pub kind: Option<String>,
    pub title: String,
    pub body: String,
    pub meta: Value,
    pub position: Option<f64>,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl Incoming {
    fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("note")
    }

    fn fields(&self) -> Value {
        match &self.meta {
            Value::Null => Value::Object(Map::new()),
            other => other.clone(),
        }
    }

    fn as_input(&self) -> ItemUpsertInput {
        ItemUpsertInput {
            id: self.id.clone(),
            kind: self.kind.clone(),
            title: Some(self.title.clone()),
            body: Some(self.body.clone()),
            meta: Some(self.fields()),
            position: self.position,
            ..Default::default()
        }
    }

    /// Why the app can't hold this, if it can't.
    pub fn problem(&self) -> Option<String> {
        check(&self.as_input()).err().map(|e| e.to_string())
    }
}

/// What bringing some notes in does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ImportCounts {
    /// Added, the next ones included.
    pub added: usize,
    /// Added beside a note that has the same id and holds something else.
    pub beside: usize,
    /// Left out because they are here already.
    pub already: usize,
}

#[derive(Debug, PartialEq)]
enum Fate {
    /// It is here, under this id.
    Already(String),
    /// Add it under this id.
    Add { id: String, beside: bool },
}

/// A time as the app writes it (the notes are sorted by these as text).
fn stamp(time: &Option<String>) -> Option<String> {
    let parsed = DateTime::parse_from_rfc3339(time.as_deref()?).ok()?;
    Some(parsed.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn fresh_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// What happens to each of `incoming`, given the notes already `here`.
fn decide(here: &[Item], incoming: &[Incoming]) -> Vec<Fate> {
    let by_id: HashMap<&str, &Item> = here.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut by_text: HashMap<(&str, &str), Vec<&Item>> = HashMap::new();
    for item in here {
        by_text.entry((&item.title, &item.body)).or_default().push(item);
    }
    let mut taken: HashSet<String> = here.iter().map(|i| i.id.clone()).collect();
    incoming
        .iter()
        .map(|n| {
            let like = by_text.get(&(n.title.as_str(), n.body.as_str()));
            let Some(id) = &n.id else {
                // A file with no id of its own: the same title and text is the same note.
                return match like.and_then(|all| all.first()) {
                    Some(found) => Fate::Already(found.id.clone()),
                    None => Fate::Add { id: fresh_id(), beside: false },
                };
            };
            let fields = n.fields();
            let same = |i: &Item| i.kind == n.kind() && i.title == n.title && i.body == n.body && i.meta == fields;
            if by_id.get(id.as_str()).is_some_and(|i| same(i)) {
                return Fate::Already(id.clone());
            }
            // Added under another id by an earlier import.
            let made = stamp(&n.created_at);
            if let Some(found) = like.and_then(|all| all.iter().find(|i| same(i) && Some(&i.created_at) == made.as_ref())) {
                return Fate::Already(found.id.clone());
            }
            if taken.insert(id.clone()) {
                Fate::Add { id: id.clone(), beside: false }
            } else {
                Fate::Add { id: fresh_id(), beside: true }
            }
        })
        .collect()
}

fn count(fates: &[Fate]) -> ImportCounts {
    let mut counts = ImportCounts::default();
    for fate in fates {
        match fate {
            Fate::Already(_) => counts.already += 1,
            Fate::Add { beside, .. } => {
                counts.added += 1;
                counts.beside += usize::from(*beside);
            }
        }
    }
    counts
}

fn every_item(conn: &Connection) -> DbResult<Vec<Item>> {
    let mut stmt = conn.prepare(&format!("SELECT {ITEM_COLS} FROM items"))?;
    let rows = stmt.query_map([], row_to_item)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn insert(conn: &Connection, id: &str, n: &Incoming) -> DbResult<()> {
    let meta = check(&n.as_input())?.unwrap_or_else(|| "{}".into());
    let position = match n.position {
        Some(p) => p,
        None => conn.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE kind = ?1",
            [n.kind()],
            |r| r.get::<_, f64>(0),
        )?,
    };
    let created = stamp(&n.created_at).unwrap_or_else(now);
    let updated = stamp(&n.updated_at).unwrap_or_else(|| created.clone());
    conn.execute(
        &format!("INSERT INTO items ({ITEM_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)"),
        params![id, n.kind(), n.title, n.body, meta, position, n.pinned as i64, n.archived as i64, created, updated],
    )?;
    // A reminder whose time is past is not news: don't announce it because it was brought in.
    quiet_if_past(conn, id, &n.meta)
}

impl Db {
    /// What [`Db::import`] would do now. Changes nothing.
    pub fn preview_import(&self, notes: &[Incoming]) -> DbResult<ImportCounts> {
        let here = every_item(&self.conn())?;
        Ok(count(&decide(&here, notes)))
    }

    /// Add the notes that are not here yet, all or none. Also returns, for each of `notes`, the id
    /// it has here.
    pub fn import(&self, notes: &[Incoming]) -> DbResult<(ImportCounts, Vec<String>)> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let fates = decide(&every_item(&tx)?, notes);
        for (n, fate) in notes.iter().zip(&fates) {
            if let Fate::Add { id, .. } = fate {
                insert(&tx, id, n)?;
            }
        }
        tx.commit()?;
        let counts = count(&fates);
        let ids = fates
            .into_iter()
            .map(|f| match f {
                Fate::Already(id) | Fate::Add { id, .. } => id,
            })
            .collect();
        Ok((counts, ids))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    fn incoming(id: Option<&str>, title: &str, body: &str) -> Incoming {
        Incoming {
            id: id.map(str::to_string),
            title: title.into(),
            body: body.into(),
            created_at: Some("2020-03-01T10:00:00.000Z".into()),
            ..Default::default()
        }
    }

    fn counts(added: usize, beside: usize, already: usize) -> ImportCounts {
        ImportCounts { added, beside, already }
    }

    #[test]
    fn a_note_comes_in_with_everything_it_had_and_only_once() {
        let db = db();
        let note = Incoming {
            kind: Some("todo".into()),
            meta: json!({ "status": "doing" }),
            position: Some(7.5),
            pinned: true,
            archived: true,
            updated_at: Some("2021-04-02T11:30:00+02:00".into()),
            ..incoming(Some("abc"), "Paint", "the fence")
        };
        let notes = [note];
        assert_eq!(db.preview_import(&notes).unwrap(), counts(1, 0, 0));
        assert_eq!(db.count().unwrap(), 0, "a preview adds nothing");

        assert_eq!(db.import(&notes).unwrap().0, counts(1, 0, 0));
        let back = db.get("abc").unwrap().unwrap();
        assert_eq!((back.kind.as_str(), back.position, back.pinned, back.archived), ("todo", 7.5, true, true));
        assert_eq!(back.meta, json!({ "status": "doing" }));
        assert_eq!(back.created_at, "2020-03-01T10:00:00.000Z");
        assert_eq!(back.updated_at, "2021-04-02T09:30:00.000Z", "written the app's way");
        assert_eq!(db.search("fence").unwrap().len(), 0, "archived");

        assert_eq!(db.import(&notes).unwrap(), (counts(0, 0, 1), vec!["abc".to_string()]));
        assert_eq!(db.count().unwrap(), 1);
    }

    #[test]
    fn a_note_that_has_changed_since_is_added_beside_it_and_not_again() {
        let db = db();
        let notes = [incoming(Some("abc"), "Plan", "the old plan")];
        db.import(&notes).unwrap();
        db.upsert(ItemUpsertInput { id: Some("abc".into()), body: Some("a new plan".into()), ..Default::default() })
            .unwrap();

        let (done, ids) = db.import(&notes).unwrap();
        assert_eq!(done, counts(1, 1, 0));
        assert_ne!(ids[0], "abc");
        assert_eq!(db.get("abc").unwrap().unwrap().body, "a new plan", "what is here is left alone");
        assert_eq!(db.get(&ids[0]).unwrap().unwrap().body, "the old plan");

        assert_eq!(db.import(&notes).unwrap(), (counts(0, 0, 1), ids));
        assert_eq!(db.count().unwrap(), 2);
    }

    #[test]
    fn a_text_file_is_here_already_if_a_note_says_the_same() {
        let db = db();
        db.upsert(ItemUpsertInput { title: Some("Milk".into()), body: Some("and eggs".into()), ..Default::default() })
            .unwrap();
        let notes = [incoming(None, "Milk", "and eggs"), incoming(None, "Milk", "and bread")];
        assert_eq!(db.import(&notes).unwrap().0, counts(1, 0, 1));
        assert_eq!(db.import(&notes).unwrap().0, counts(0, 0, 2));
    }

    #[test]
    fn one_id_twice_in_what_comes_in_loses_neither() {
        let db = db();
        let notes = [incoming(Some("abc"), "One", ""), incoming(Some("abc"), "Two", "")];
        assert_eq!(db.import(&notes).unwrap().0, counts(2, 1, 0));
        assert_eq!(db.count().unwrap(), 2);
    }

    #[test]
    fn what_could_not_be_saved_by_the_interface_cannot_be_brought_in() {
        let bad = |n: Incoming| assert!(n.problem().is_some(), "{n:?}");
        bad(Incoming { id: Some("../x".into()), ..Default::default() });
        bad(Incoming { kind: Some("no spaces".into()), ..Default::default() });
        bad(Incoming { meta: json!([1]), ..Default::default() });
        bad(Incoming { title: "x".repeat(super::super::MAX_TITLE_CHARS + 1), ..Default::default() });
        assert_eq!(Incoming::default().problem(), None);

        let db = db();
        let notes = [incoming(None, "fine", ""), Incoming { meta: json!("text"), ..Default::default() }];
        assert!(db.import(&notes).is_err());
        assert_eq!(db.count().unwrap(), 0, "all or none");
    }

    #[test]
    fn a_reminder_already_past_is_not_announced_but_a_coming_one_is() {
        let db = db();
        let with = |title: &str, at: &str| Incoming { meta: json!({ "remind_at": at }), ..incoming(None, title, "") };
        db.import(&[with("past", "2001-01-01T00:00:00Z"), with("coming", "2999-01-01T00:00:00Z")]).unwrap();
        let waiting: Vec<String> = db.unsent_reminders().unwrap().into_iter().map(|r| r.title).collect();
        assert_eq!(waiting, ["coming"]);
    }
}
