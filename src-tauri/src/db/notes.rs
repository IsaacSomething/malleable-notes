//! Read-only queries behind the AI's note tools (`data_search_notes`, `data_list_notes`,
//! `data_read_note`, see `mcp/tools.rs`).
//!
//! They answer "what do my notes say?", so they return small pieces: a snippet around the match,
//! a one-line preview, or a slice of one note's text that can be paged. Never a whole `Item`: a
//! small local model has a context window of a few thousand words, and a note body can be 5 MB.
//! Every filter value is bound as a parameter; the one thing put into the SQL text, a field name
//! in `meta`, is checked first.

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use rusqlite::types::Value as Sql;
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::{fts_query, valid_ident, Db, DbError, DbResult};

/// Longest snippet or preview text a result carries, in characters.
pub const SNIPPET_CHARS: usize = 300;
pub const PREVIEW_CHARS: usize = 100;
/// A note's `meta` is shown in full up to this many characters of JSON.
pub const META_CHARS: usize = 2_000;
pub const DEFAULT_READ_CHARS: usize = 4_000;
pub const MAX_READ_CHARS: usize = 8_000;
/// How many `meta` fields one query may test.
pub const MAX_META_FILTERS: usize = 3;

/// Words that say nothing about which note is meant. Dropped only when a search that needs
/// every word found nothing and is tried again with any of them, so a question typed as a
/// sentence ("what did I note about my car?") still reaches the note about the car.
const STOP_WORDS: &[&str] = &[
    "a", "an", "the", "of", "to", "in", "on", "at", "for", "and", "or", "is", "are", "was", "were", "be", "been", "did",
    "do", "does", "i", "me", "my", "we", "our", "you", "your", "it", "its", "what", "which", "who", "when", "where",
    "how", "about", "with", "that", "this", "from", "by", "as", "have", "has", "had", "any", "all", "note", "notes",
    "wrote", "write", "written", "said", "say",
];

/// What to keep out of a search or a list. Everything is optional; dates are `YYYY-MM-DD` or
/// RFC 3339, "after" includes the moment given and "before" does not.
#[derive(Debug, Clone, Default)]
pub struct NoteFilter {
    pub kind: Option<String>,
    pub created_after: Option<String>,
    pub created_before: Option<String>,
    pub updated_after: Option<String>,
    pub updated_before: Option<String>,
    pub pinned: Option<bool>,
    /// `None`: archived and not archived alike.
    pub archived: Option<bool>,
    /// Field of `meta` and the value it must have (a string, number or boolean).
    pub meta: Vec<(String, Value)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteSort {
    Updated,
    Created,
    Title,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Longest title a link carries, in characters. The title is already in the result next to it.
const LINK_LABEL_CHARS: usize = 80;

/// The Markdown for a link that opens a note: `[Title](note:<id>)`. Every result that names a note
/// carries one, ready-made, so an AI copies it into its answer instead of building one (a small model
/// gets that wrong, and a `]` in a title would end the link early). The AI panel draws it as a
/// button that opens the note in the notes view (`shell/markdown.js`, `command_bar::note_open`).
///
/// In the title, `[`, `]` and `\` are escaped and line breaks become spaces, and a long one is cut. An
/// id made of anything but letters, digits, `-` and `_` (a note imported or saved with an id of its
/// own) is percent-encoded, so it can't end the address early.
pub fn note_link(id: &str, title: &str) -> String {
    let mut label = String::new();
    for c in title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LINK_LABEL_CHARS) {
        if matches!(c, '[' | ']' | '\\') {
            label.push('\\');
        }
        label.push(c);
    }
    if label.is_empty() {
        label.push_str("Untitled");
    }
    let mut address = String::new();
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            address.push(b as char);
        } else {
            address.push_str(&format!("%{b:02X}"));
        }
    }
    format!("[{label}](note:{address})")
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteHit {
    pub id: String,
    pub title: String,
    /// Markdown that links to the note: put it in the answer as it is (see [`note_link`]).
    pub link: String,
    pub kind: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub archived: bool,
    /// Text around the match, the matched words in `[brackets]`.
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteBrief {
    pub id: String,
    pub title: String,
    /// Markdown that links to the note: put it in the answer as it is (see [`note_link`]).
    pub link: String,
    pub kind: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub archived: bool,
    /// The start of the text, on one line.
    pub preview: String,
}

/// A piece of one note's text, and where to ask for the next piece.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NoteSlice {
    pub id: String,
    pub title: String,
    /// Markdown that links to the note: put it in the answer as it is (see [`note_link`]).
    pub link: String,
    pub kind: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub archived: bool,
    pub meta: Value,
    /// The whole text's length, in characters.
    pub length: usize,
    pub offset: usize,
    pub body: String,
    /// Where the next piece starts (`offset` for `data_read_note`); absent when this reached the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOutcome {
    pub hits: Vec<NoteHit>,
    /// There were more matches than `hits` holds.
    pub more: bool,
    /// `"all words"`, or `"any word"` when no note had every word and the search was widened.
    pub matched: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteList {
    pub notes: Vec<NoteBrief>,
    pub total_matching: u64,
}

/// A time given as a date or RFC 3339, as the UTC text the database stores.
fn utc(input: &str, field: &str) -> DbResult<String> {
    let text = input.trim();
    if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Ok(format!("{}T00:00:00.000Z", day.format("%Y-%m-%d")));
    }
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
        .map_err(|_| DbError::Invalid(format!("{field} must be a date like 2026-12-01 or a time like 2026-12-01T09:30:00Z")))
}

/// The `AND …` conditions for a filter (on the table `items` as `i`) and what to bind to them.
fn filter_sql(f: &NoteFilter) -> DbResult<(String, Vec<Sql>)> {
    let mut sql = String::new();
    let mut args: Vec<Sql> = Vec::new();
    if let Some(kind) = &f.kind {
        if !valid_ident(kind, 32) {
            return Err(DbError::Invalid("kind can only hold letters, digits, - and _".into()));
        }
        sql.push_str(" AND i.kind = ? COLLATE NOCASE");
        args.push(kind.clone().into());
    }
    for (column, op, value, field) in [
        ("created_at", ">=", &f.created_after, "created_after"),
        ("created_at", "<", &f.created_before, "created_before"),
        ("updated_at", ">=", &f.updated_after, "updated_after"),
        ("updated_at", "<", &f.updated_before, "updated_before"),
    ] {
        if let Some(text) = value {
            sql.push_str(&format!(" AND i.{column} {op} ?"));
            args.push(utc(text, field)?.into());
        }
    }
    for (column, value) in [("pinned", f.pinned), ("archived", f.archived)] {
        if let Some(flag) = value {
            sql.push_str(&format!(" AND i.{column} = ?"));
            args.push(i64::from(flag).into());
        }
    }
    if f.meta.len() > MAX_META_FILTERS {
        return Err(DbError::Invalid(format!("meta can test at most {MAX_META_FILTERS} fields")));
    }
    for (key, value) in &f.meta {
        if !valid_ident(key, 32) {
            return Err(DbError::Invalid(format!("{key:?} is not a field name (letters, digits, - and _ only)")));
        }
        // The name was checked above, so it can sit in the path; the value is always bound.
        let field = format!("json_extract(i.meta, '$.\"{key}\"')");
        match value {
            Value::String(s) => {
                sql.push_str(&format!(" AND {field} = ? COLLATE NOCASE"));
                args.push(s.clone().into());
            }
            Value::Number(n) => {
                sql.push_str(&format!(" AND {field} = ?"));
                args.push(match n.as_i64() {
                    Some(i) => Sql::Integer(i),
                    None => Sql::Real(n.as_f64().unwrap_or(0.0)),
                });
            }
            // JSON true and false come back from json_extract as 1 and 0.
            Value::Bool(b) => {
                sql.push_str(&format!(" AND {field} = ?"));
                args.push(i64::from(*b).into());
            }
            _ => return Err(DbError::Invalid(format!("meta {key:?} must be tested against a string, a number or true/false"))),
        }
    }
    Ok((sql, args))
}

/// Text on one line, cut to `max` characters (with a `…` when it was cut).
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", flat[..cut].trim_end()),
        None => flat,
    }
}

/// The same terms as [`fts_query`], but any one of them will do. Words that say nothing are left
/// out (unless that would leave none). `None` when there are not at least two terms to choose from.
fn fts_any_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|t| t.replace('"', ""))
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .collect();
    if terms.len() < 2 {
        return None;
    }
    let useful: Vec<&String> = terms.iter().filter(|t| !STOP_WORDS.contains(&t.to_lowercase().as_str())).collect();
    let chosen: Vec<&String> = if useful.is_empty() { terms.iter().collect() } else { useful };
    Some(chosen.iter().map(|t| format!("\"{t}\"*")).collect::<Vec<_>>().join(" OR "))
}

fn run_search(conn: &Connection, fts: &str, extra: &str, extra_args: &[Sql], limit: usize) -> DbResult<Vec<NoteHit>> {
    let sql = format!(
        "SELECT i.id, i.title, i.kind, i.created_at, i.updated_at, i.pinned, i.archived,
                snippet(items_fts, 1, '[', ']', '…', 32)
         FROM items_fts f JOIN items i ON i.rid = f.rowid
         WHERE items_fts MATCH ?{extra}
         ORDER BY bm25(items_fts, 5.0, 1.0) LIMIT ?"
    );
    let mut args: Vec<Sql> = vec![fts.to_string().into()];
    args.extend(extra_args.iter().cloned());
    args.push((limit as i64).into());
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
        let id: String = r.get(0)?;
        let title: String = r.get(1)?;
        Ok(NoteHit {
            link: note_link(&id, &title),
            id,
            title,
            kind: r.get(2)?,
            created_at: r.get(3)?,
            updated_at: r.get(4)?,
            pinned: r.get::<_, i64>(5)? != 0,
            archived: r.get::<_, i64>(6)? != 0,
            snippet: one_line(&r.get::<_, String>(7)?, SNIPPET_CHARS),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Keep as many leading entries as fit in `budget` characters of JSON, so a result can never
/// outgrow what a small model can take in. Returns how many entries were left out.
pub fn fit<T: Serialize>(entries: &mut Vec<T>, budget: usize) -> usize {
    let mut used = 0;
    let mut keep = 0;
    for entry in entries.iter() {
        used += serde_json::to_string(entry).map_or(0, |s| s.len() + 1);
        // The first entry is always kept: an answer with nothing in it is no use.
        if used > budget && keep > 0 {
            break;
        }
        keep += 1;
    }
    let left_out = entries.len() - keep;
    entries.truncate(keep);
    left_out
}

impl Db {
    /// Search the text of the notes: ranked by relevance (a match in the title counts five times
    /// a match in the body), with a snippet of each. Every word has to be in the note (as the start
    /// of a word); when no note has them all and there are several words, any of them will do.
    pub fn search_notes(&self, query: &str, filter: &NoteFilter, limit: usize) -> DbResult<SearchOutcome> {
        let (extra, extra_args) = filter_sql(filter)?;
        let Some(all) = fts_query(query) else {
            return Err(DbError::Invalid("the search text has no words in it".into()));
        };
        let conn = self.read();
        let mut matched = "all words";
        let mut hits = run_search(&conn, &all, &extra, &extra_args, limit + 1)?;
        if hits.is_empty() {
            if let Some(any) = fts_any_query(query) {
                hits = run_search(&conn, &any, &extra, &extra_args, limit + 1)?;
                matched = "any word";
            }
        }
        let more = hits.len() > limit;
        hits.truncate(limit);
        Ok(SearchOutcome { hits, more, matched })
    }

    /// A page of notes matching a filter, in the order asked for, with how many match in all.
    pub fn list_notes(
        &self,
        filter: &NoteFilter,
        sort: NoteSort,
        descending: bool,
        limit: usize,
        offset: usize,
    ) -> DbResult<NoteList> {
        let (extra, extra_args) = filter_sql(filter)?;
        let column = match sort {
            NoteSort::Updated => "i.updated_at",
            NoteSort::Created => "i.created_at",
            NoteSort::Title => "i.title COLLATE NOCASE",
        };
        let direction = if descending { "DESC" } else { "ASC" };
        let conn = self.read();
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM items i WHERE 1=1{extra}"),
            params_from_iter(extra_args.iter()),
            |r| r.get(0),
        )?;
        let mut args = extra_args.clone();
        args.push((limit as i64).into());
        args.push((offset as i64).into());
        let mut stmt = conn.prepare(&format!(
            "SELECT i.id, i.title, i.kind, i.created_at, i.updated_at, i.pinned, i.archived, substr(i.body, 1, 400)
             FROM items i WHERE 1=1{extra}
             ORDER BY {column} {direction}, i.rid {direction} LIMIT ? OFFSET ?"
        ))?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
            let id: String = r.get(0)?;
            let title: String = r.get(1)?;
            Ok(NoteBrief {
                link: note_link(&id, &title),
                id,
                title,
                kind: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
                pinned: r.get::<_, i64>(5)? != 0,
                archived: r.get::<_, i64>(6)? != 0,
                preview: one_line(&r.get::<_, String>(7)?, PREVIEW_CHARS),
            })
        })?;
        Ok(NoteList { notes: rows.collect::<Result<_, _>>()?, total_matching: total.max(0) as u64 })
    }

    /// `max_chars` characters of one note's text starting at character `offset`. `None` when there is
    /// no such note.
    pub fn read_note(&self, id: &str, offset: usize, max_chars: usize) -> DbResult<Option<NoteSlice>> {
        let max_chars = max_chars.clamp(1, MAX_READ_CHARS);
        let conn = self.read();
        let found = conn
            .query_row(
                "SELECT id, title, kind, created_at, updated_at, pinned, archived, meta, length(body), substr(body, ?, ?)
                 FROM items WHERE id = ?",
                rusqlite::params![offset as i64 + 1, max_chars as i64, id],
                |r| {
                    let meta: String = r.get(7)?;
                    let id: String = r.get(0)?;
                    let title: String = r.get(1)?;
                    Ok((
                        NoteSlice {
                            link: note_link(&id, &title),
                            id,
                            title,
                            kind: r.get(2)?,
                            created_at: r.get(3)?,
                            updated_at: r.get(4)?,
                            pinned: r.get::<_, i64>(5)? != 0,
                            archived: r.get::<_, i64>(6)? != 0,
                            meta: Value::Null,
                            length: r.get::<_, i64>(8)?.max(0) as usize,
                            offset,
                            body: r.get(9)?,
                            next_offset: None,
                        },
                        meta,
                    ))
                },
            )
            .optional()?;
        Ok(found.map(|(mut note, meta)| {
            let taken = note.body.chars().count();
            if offset + taken < note.length {
                note.next_offset = Some(offset + taken);
            }
            note.meta = capped_meta(&meta);
            note
        }))
    }
}

/// The note's `meta` as JSON, or a cut-off piece of it (as text) when it is long.
fn capped_meta(text: &str) -> Value {
    if text.chars().count() <= META_CHARS {
        return serde_json::from_str(text).unwrap_or(Value::Null);
    }
    let cut: String = text.chars().take(META_CHARS).collect();
    Value::String(format!("{cut}… (cut: the field data is longer than {META_CHARS} characters)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ItemUpsertInput;
    use serde_json::json;

    fn add(db: &Db, title: &str, body: &str) -> String {
        db.upsert(ItemUpsertInput { title: Some(title.into()), body: Some(body.into()), ..Default::default() })
            .unwrap()
            .id
    }

    fn add_item(db: &Db, kind: &str, title: &str, body: &str, meta: Value) -> String {
        db.upsert(ItemUpsertInput {
            kind: Some(kind.into()),
            title: Some(title.into()),
            body: Some(body.into()),
            meta: Some(meta),
            ..Default::default()
        })
        .unwrap()
        .id
    }

    /// Set the stored dates (the database stamps "now", which tests can't aim).
    fn set_dates(db: &Db, id: &str, created: &str, updated: &str) {
        db.conn().execute("UPDATE items SET created_at = ?, updated_at = ? WHERE id = ?", [created, updated, id]).unwrap();
    }

    fn titles(hits: &[NoteHit]) -> Vec<&str> {
        hits.iter().map(|h| h.title.as_str()).collect()
    }

    #[test]
    fn a_note_link_is_markdown_the_panel_can_read_back() {
        let id = "01a1deec-9e0d-73d1-a1a8-b5b6d21e660c";
        assert_eq!(note_link(id, "Learning Spanish - vocab"), format!("[Learning Spanish - vocab](note:{id})"));
        // Brackets and backslashes are escaped, so a title can't end the link early; line breaks are spaces.
        assert_eq!(note_link("a", "Plan [draft] A\\B\nand  C"), "[Plan \\[draft\\] A\\\\B and C](note:a)");
        // No title: a name to click on all the same.
        assert_eq!(note_link("a", ""), "[Untitled](note:a)");
        assert_eq!(note_link("a", " \n "), "[Untitled](note:a)");
        // A long title is cut, by characters (not in the middle of one).
        let long = "é".repeat(300);
        assert_eq!(note_link("a", &long), format!("[{}](note:a)", "é".repeat(LINK_LABEL_CHARS)));
        // An id with anything out of the ordinary is percent-encoded, so `)` or a space can't end the address.
        assert_eq!(note_link("my note (1)", "T"), "[T](note:my%20note%20%281%29)");
        assert_eq!(note_link("é", "T"), "[T](note:%C3%A9)");
    }

    #[test]
    fn every_kind_of_result_carries_the_link() {
        let db = Db::open_in_memory().unwrap();
        let id = add(&db, "Car [old]", "The Honda brakes squeak.");
        let want = note_link(&id, "Car [old]");
        let found = db.search_notes("brakes", &NoteFilter::default(), 5).unwrap();
        assert_eq!(found.hits[0].link, want);
        let listed = db.list_notes(&NoteFilter::default(), NoteSort::Updated, true, 5, 0).unwrap();
        assert_eq!(listed.notes[0].link, want);
        assert_eq!(db.read_note(&id, 0, 100).unwrap().unwrap().link, want);
    }

    #[test]
    fn search_ranks_by_relevance_and_shows_where_it_matched() {
        let db = Db::open_in_memory().unwrap();
        add(&db, "Groceries", "milk, eggs and bread");
        add(&db, "Car", "The Honda needs new brake pads before winter. Brakes squeak when cold.");
        add(&db, "Brakes", "see the garage");
        let found = db.search_notes("brakes", &NoteFilter::default(), 8).unwrap();
        assert_eq!(found.matched, "all words");
        // The title match outranks the one in the body.
        assert_eq!(titles(&found.hits), ["Brakes", "Car"]);
        let car = &found.hits[1];
        assert!(car.snippet.contains("[Brakes]") || car.snippet.contains("[brakes]"), "{}", car.snippet);
        assert!(!found.more);
        assert!(!car.archived && !car.pinned);
    }

    #[test]
    fn a_question_typed_as_a_sentence_still_finds_the_note() {
        let db = Db::open_in_memory().unwrap();
        add(&db, "Car", "The Honda needs new brake pads before winter");
        add(&db, "Garden", "tomatoes need staking");
        // No note has every word of the question...
        let found = db.search_notes("what did I note about my car brakes", &NoteFilter::default(), 8).unwrap();
        // ...so the search is widened to any word, without the words that say nothing.
        assert_eq!(found.matched, "any word");
        assert_eq!(titles(&found.hits), ["Car"]);
        // A single word is never widened.
        let none = db.search_notes("zebra", &NoteFilter::default(), 8).unwrap();
        assert!(none.hits.is_empty());
        assert_eq!(none.matched, "all words");
        // Only stop words, and no note has both: they are tried as they are rather than with nothing.
        add(&db, "Ideas", "what to do");
        add(&db, "Town", "about the town");
        let only_stop = db.search_notes("what about", &NoteFilter::default(), 8).unwrap();
        assert_eq!(only_stop.matched, "any word");
        let mut found = titles(&only_stop.hits);
        found.sort_unstable();
        assert_eq!(found, ["Ideas", "Town"]);
    }

    #[test]
    fn search_text_is_never_query_syntax() {
        let db = Db::open_in_memory().unwrap();
        add(&db, "Quote", "she said \"hello\" OR goodbye");
        for evil in ["\" OR 1=1 --", "hello* AND NOT x", "NEAR(a b)", "title:secret", "'; DROP TABLE items; --"] {
            assert!(db.search_notes(evil, &NoteFilter::default(), 8).is_ok(), "{evil}");
        }
        assert_eq!(db.count().unwrap(), 1);
        assert!(db.search_notes("   ", &NoteFilter::default(), 8).is_err(), "no words is an error, not everything");
        assert!(db.search_notes("!!! ???", &NoteFilter::default(), 8).is_err());
    }

    #[test]
    fn search_limit_says_when_there_is_more() {
        let db = Db::open_in_memory().unwrap();
        for n in 0..5 {
            add(&db, &format!("Trip {n}"), "packing list for the trip");
        }
        let few = db.search_notes("trip", &NoteFilter::default(), 3).unwrap();
        assert_eq!(few.hits.len(), 3);
        assert!(few.more);
        let all = db.search_notes("trip", &NoteFilter::default(), 5).unwrap();
        assert_eq!(all.hits.len(), 5);
        assert!(!all.more);
    }

    #[test]
    fn filters_narrow_by_kind_dates_flags_and_meta() {
        let db = Db::open_in_memory().unwrap();
        let todo = add_item(&db, "task", "Pay rent", "due friday", json!({"status": "todo", "points": 3, "urgent": true}));
        let doing = add_item(&db, "task", "Fix bike", "chain is loose", json!({"status": "Doing", "points": 5, "urgent": false}));
        let note = add_item(&db, "note", "Bike ideas", "a new bike would help", json!({}));
        set_dates(&db, &todo, "2026-01-05T10:00:00.000Z", "2026-01-06T10:00:00.000Z");
        set_dates(&db, &doing, "2026-02-05T10:00:00.000Z", "2026-02-06T10:00:00.000Z");
        set_dates(&db, &note, "2026-03-05T10:00:00.000Z", "2026-03-06T10:00:00.000Z");
        db.upsert(ItemUpsertInput { id: Some(note.clone()), archived: Some(true), ..Default::default() }).unwrap();

        let list = |f: NoteFilter| -> Vec<String> {
            db.list_notes(&f, NoteSort::Title, false, 30, 0).unwrap().notes.into_iter().map(|n| n.title).collect()
        };
        assert_eq!(list(NoteFilter { kind: Some("TASK".into()), ..Default::default() }), ["Fix bike", "Pay rent"]);
        assert_eq!(list(NoteFilter { archived: Some(true), ..Default::default() }), ["Bike ideas"]);
        assert_eq!(list(NoteFilter { archived: Some(false), ..Default::default() }), ["Fix bike", "Pay rent"]);
        // On or after / before, as dates and as times in another zone.
        assert_eq!(list(NoteFilter { updated_after: Some("2026-02-01".into()), ..Default::default() }), ["Bike ideas", "Fix bike"]);
        assert_eq!(list(NoteFilter { updated_before: Some("2026-02-06".into()), ..Default::default() }), ["Pay rent"]);
        assert_eq!(
            list(NoteFilter { created_after: Some("2026-02-05T12:00:00+02:00".into()), created_before: Some("2026-03-01".into()), ..Default::default() }),
            ["Fix bike"]
        );
        // meta: text ignores case, numbers and true/false compare as themselves.
        let by = |key: &str, value: Value| list(NoteFilter { meta: vec![(key.into(), value)], ..Default::default() });
        assert_eq!(by("status", json!("doing")), ["Fix bike"]);
        assert_eq!(by("status", json!("todo")), ["Pay rent"]);
        assert_eq!(by("points", json!(5)), ["Fix bike"]);
        assert_eq!(by("urgent", json!(true)), ["Pay rent"]);
        assert_eq!(by("urgent", json!(false)), ["Fix bike"]);
        assert!(by("status", json!("nope")).is_empty());
        // The same filters work on a search.
        let in_tasks = NoteFilter { kind: Some("task".into()), ..Default::default() };
        assert_eq!(titles(&db.search_notes("bike", &in_tasks, 8).unwrap().hits), ["Fix bike"]);
        let found = db.search_notes("bike", &NoteFilter::default(), 8).unwrap();
        assert_eq!(found.hits.len(), 2, "archived notes are found unless they are filtered out");
        assert!(found.hits.iter().any(|h| h.archived));
    }

    #[test]
    fn bad_filters_are_refused_not_passed_to_sql() {
        let db = Db::open_in_memory().unwrap();
        add(&db, "A", "b");
        let list = |f: NoteFilter| db.list_notes(&f, NoteSort::Updated, true, 10, 0);
        let too_long = "k".repeat(33);
        for key in ["a\"b", "a.b", "a b", "x') OR 1=1 --", "", too_long.as_str(), "$.x"] {
            let f = NoteFilter { meta: vec![(key.into(), json!("x"))], ..Default::default() };
            assert!(list(f).is_err(), "{key:?}");
        }
        let too_many = NoteFilter { meta: (0..4).map(|i| (format!("k{i}"), json!("x"))).collect(), ..Default::default() };
        assert!(list(too_many).is_err());
        assert!(list(NoteFilter { meta: vec![("k".into(), json!({"a": 1}))], ..Default::default() }).is_err());
        assert!(list(NoteFilter { meta: vec![("k".into(), json!(null))], ..Default::default() }).is_err());
        assert!(list(NoteFilter { kind: Some("a b".into()), ..Default::default() }).is_err());
        for date in ["yesterday", "2026-13-40", "12/01/2026", ""] {
            assert!(list(NoteFilter { updated_after: Some(date.into()), ..Default::default() }).is_err(), "{date:?}");
        }
        // A value with quotes is only ever data.
        let nasty = NoteFilter { meta: vec![("status".into(), json!("x' OR '1'='1"))], ..Default::default() };
        assert!(list(nasty).unwrap().notes.is_empty());
    }

    #[test]
    fn lists_come_in_the_order_asked_for_with_a_total_and_a_one_line_preview() {
        let db = Db::open_in_memory().unwrap();
        let ids: Vec<String> = ["banana", "Apple", "cherry"].iter().map(|t| add(&db, t, "line one\n\n   line   two\tend")).collect();
        for (n, id) in ids.iter().enumerate() {
            set_dates(&db, id, &format!("2026-01-0{}T00:00:00.000Z", n + 1), &format!("2026-02-0{}T00:00:00.000Z", n + 1));
        }
        let page = |sort, desc, limit, offset| {
            let l = db.list_notes(&NoteFilter::default(), sort, desc, limit, offset).unwrap();
            (l.notes.into_iter().map(|n| n.title).collect::<Vec<_>>(), l.total_matching)
        };
        assert_eq!(page(NoteSort::Updated, true, 10, 0), (vec!["cherry".into(), "Apple".into(), "banana".into()], 3));
        assert_eq!(page(NoteSort::Created, false, 10, 0).0, ["banana", "Apple", "cherry"]);
        assert_eq!(page(NoteSort::Title, false, 10, 0).0, ["Apple", "banana", "cherry"], "titles sort without regard to case");
        // Paging: the total stays the whole count.
        assert_eq!(page(NoteSort::Title, false, 2, 0), (vec!["Apple".into(), "banana".into()], 3));
        assert_eq!(page(NoteSort::Title, false, 2, 2), (vec!["cherry".into()], 3));
        let first = &db.list_notes(&NoteFilter::default(), NoteSort::Title, false, 1, 0).unwrap().notes[0];
        assert_eq!(first.preview, "line one line two end");
    }

    #[test]
    fn previews_and_snippets_are_cut_to_size() {
        let db = Db::open_in_memory().unwrap();
        add(&db, "Long", &"word ".repeat(500));
        let brief = &db.list_notes(&NoteFilter::default(), NoteSort::Updated, true, 1, 0).unwrap().notes[0];
        // (Trimmed at a space, it can be a character shorter.)
        assert!(brief.preview.chars().count() <= PREVIEW_CHARS + 1, "{}", brief.preview.chars().count());
        assert!(brief.preview.chars().count() >= PREVIEW_CHARS - 5);
        assert!(brief.preview.ends_with('…'));
        let hit = &db.search_notes("word", &NoteFilter::default(), 1).unwrap().hits[0];
        assert!(hit.snippet.chars().count() <= SNIPPET_CHARS + 1, "{}", hit.snippet.chars().count());
        assert!(!hit.snippet.contains('\n'));
    }

    #[test]
    fn a_long_note_is_read_in_pieces_by_character() {
        let db = Db::open_in_memory().unwrap();
        // Two-byte characters, so a byte offset would land in the middle of one.
        let text = "é".repeat(25);
        let id = add_item(&db, "note", "Long one", &text, json!({"a": 1}));
        let first = db.read_note(&id, 0, 10).unwrap().unwrap();
        assert_eq!((first.body.chars().count(), first.length, first.next_offset), (10, 25, Some(10)));
        assert_eq!(first.meta, json!({"a": 1}));
        let second = db.read_note(&id, 10, 10).unwrap().unwrap();
        assert_eq!((second.body.chars().count(), second.next_offset), (10, Some(20)));
        let last = db.read_note(&id, 20, 10).unwrap().unwrap();
        assert_eq!((last.body.chars().count(), last.next_offset), (5, None));
        assert_eq!(format!("{}{}{}", first.body, second.body, last.body), text);
        // Past the end: nothing, and no next piece. A whole short note comes back at once.
        let past = db.read_note(&id, 99, 10).unwrap().unwrap();
        assert_eq!((past.body.as_str(), past.next_offset), ("", None));
        let short = add(&db, "Short", "hello");
        let whole = db.read_note(&short, 0, DEFAULT_READ_CHARS).unwrap().unwrap();
        assert_eq!((whole.body.as_str(), whole.next_offset), ("hello", None));
        // Unknown ids are no note; a piece is never longer than the most that may be asked for.
        assert!(db.read_note("no-such-id", 0, 10).unwrap().is_none());
        let big = add(&db, "Big", &"x".repeat(MAX_READ_CHARS * 2));
        assert_eq!(db.read_note(&big, 0, usize::MAX).unwrap().unwrap().body.chars().count(), MAX_READ_CHARS);
        assert_eq!(db.read_note(&big, 0, 0).unwrap().unwrap().body.chars().count(), 1);
    }

    #[test]
    fn long_meta_is_cut_and_says_so() {
        let db = Db::open_in_memory().unwrap();
        let id = add_item(&db, "note", "Meta", "x", json!({"blob": "y".repeat(5_000)}));
        let note = db.read_note(&id, 0, 10).unwrap().unwrap();
        let Value::String(text) = &note.meta else { panic!("expected a cut string, got {:?}", note.meta) };
        assert!(text.contains("(cut"), "{text}");
        assert!(text.chars().count() < META_CHARS + 100);
    }

    #[test]
    fn a_result_is_trimmed_to_a_budget_but_never_empty() {
        let mut entries: Vec<String> = (0..10).map(|n| format!("{n}").repeat(100)).collect();
        let left_out = fit(&mut entries, 350);
        assert_eq!(entries.len(), 3);
        assert_eq!(left_out, 7);
        // One entry bigger than the whole budget is still returned.
        let mut one = vec!["z".repeat(1_000)];
        assert_eq!(fit(&mut one, 10), 0);
        assert_eq!(one.len(), 1);
        let mut none: Vec<String> = Vec::new();
        assert_eq!(fit(&mut none, 10), 0);
    }
}
