//! Safety copies of the user's notes, made by the core so that no rewrite of the
//! interface can ever touch them:
//!
//! * a rolling daily backup of the database (`<home>/backups/notes-YYYY-MM-DD.db`, the
//!   newest [`KEEP_BACKUPS`] kept), and
//! * an export to plain files (`<home>/exports/notes-<time>/`: `items.json` with
//!   everything, plus one Markdown file per item) that opens in any editor.
//!
//! To restore a backup: quit the app, delete `notes.db` (and `notes.db-wal` / `notes.db-shm`
//! if present) in the data folder, and copy the backup there as `notes.db`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::Local;

use crate::db::{Db, Item};
use crate::state::AppState;

/// How many daily backups are kept.
pub const KEEP_BACKUPS: usize = 7;
const BACKUP_PREFIX: &str = "notes-";
const BACKUP_EXT: &str = ".db";
/// How often the running app checks whether today's backup exists, so an app left open
/// for days still backs up daily.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

pub fn backups_dir(home: &Path) -> PathBuf {
    home.join("backups")
}

pub fn exports_dir(home: &Path) -> PathBuf {
    home.join("exports")
}

fn backup_name(date: &str) -> String {
    format!("{BACKUP_PREFIX}{date}{BACKUP_EXT}")
}

/// `notes-YYYY-MM-DD.db`, and nothing else the folder might hold.
fn is_backup_name(name: &str) -> bool {
    name.strip_prefix(BACKUP_PREFIX)
        .and_then(|rest| rest.strip_suffix(BACKUP_EXT))
        .is_some_and(|date| {
            date.len() == 10
                && date
                    .char_indices()
                    .all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
        })
}

// ------------------------------------------------------------------ backups

/// Make today's backup unless it exists already or there is nothing worth keeping yet,
/// then delete the oldest beyond `keep`. Returns the new file, if one was made.
///
/// A database with no items is skipped on purpose: after the notes were erased, an empty
/// copy must not push out the last good ones.
pub fn run_if_due(db: &Db, dir: &Path, date: &str, keep: usize) -> Result<Option<PathBuf>> {
    if db.count()? == 0 {
        return Ok(None);
    }
    let target = dir.join(backup_name(date));
    if target.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    // Written under another name and renamed, so a crash half-way never leaves a broken "backup".
    let partial = dir.join(format!("{}.partial", backup_name(date)));
    let _ = std::fs::remove_file(&partial);
    if let Err(e) = db.backup_to(&partial) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    std::fs::rename(&partial, &target).with_context(|| format!("saving {}", target.display()))?;
    prune(dir, keep);
    Ok(Some(target))
}

/// Keep the newest `keep` backups (their names sort by date) and delete the rest, along
/// with any half-written leftovers.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut backups: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".partial") {
            let _ = std::fs::remove_file(entry.path());
        } else if is_backup_name(&name) {
            backups.push(name);
        }
    }
    backups.sort();
    let excess = backups.len().saturating_sub(keep);
    for name in backups.into_iter().take(excess) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// Delete every backup. "Start over" does this when it erases the notes: copies must not
/// outlive the notes they were made from.
pub fn remove_all(home: &Path) -> Result<()> {
    let dir = backups_dir(home);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", dir.display())),
    }
}

/// Back up at startup and then every hour (a backup is only made once per day).
pub fn start(state: Arc<AppState>) {
    let spawned = std::thread::Builder::new().name("backups".into()).spawn(move || loop {
        let dir = backups_dir(&state.paths.home);
        let today = Local::now().format("%Y-%m-%d").to_string();
        match run_if_due(&state.db, &dir, &today, KEEP_BACKUPS) {
            Ok(Some(path)) => tracing::info!("backup written to {}", path.display()),
            Ok(None) => {}
            Err(e) => tracing::warn!("backup failed: {e:#}"),
        }
        std::thread::sleep(CHECK_EVERY);
    });
    if let Err(e) = spawned {
        tracing::warn!("could not start the backup thread: {e}");
    }
}

// ------------------------------------------------------------------- export

/// What an export wrote.
#[derive(Debug)]
pub struct Exported {
    pub dir: PathBuf,
    /// Items in `items.json`.
    pub items: usize,
    /// Markdown files written (items with neither a title nor a body are skipped).
    pub markdown: usize,
}

/// Export everything to a new, timestamped folder under `<home>/exports/`.
pub fn export_now(db: &Db, home: &Path) -> Result<Exported> {
    let stamp = Local::now().format("%Y-%m-%d-%H%M%S").to_string();
    export_all(db, &exports_dir(home), &stamp)
}

/// Write `items.json` (every item of every kind, archived or not, lossless) and one
/// Markdown file per item into a new folder `root/notes-<stamp>`.
pub fn export_all(db: &Db, root: &Path, stamp: &str) -> Result<Exported> {
    let items = db.all_items()?;
    let dir = fresh_dir(root, &format!("notes-{stamp}"))?;
    let json = serde_json::to_string_pretty(&items).context("encoding the notes")?;
    std::fs::write(dir.join("items.json"), json).context("writing items.json")?;

    let markdown_dir = dir.join("markdown");
    std::fs::create_dir_all(&markdown_dir)
        .with_context(|| format!("creating {}", markdown_dir.display()))?;
    let mut used = HashSet::new();
    let mut markdown = 0;
    for item in &items {
        if item.title.trim().is_empty() && item.body.trim().is_empty() {
            continue;
        }
        let name = unique_name(&mut used, &item.title);
        let path = markdown_dir.join(format!("{name}.md"));
        std::fs::write(&path, markdown_for(item))
            .with_context(|| format!("writing {}", path.display()))?;
        markdown += 1;
    }
    Ok(Exported { dir, items: items.len(), markdown })
}

/// Create `root/name`, or `root/name-2`, `-3`… if that exists, so one export never mixes
/// with another.
fn fresh_dir(root: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    for n in 1..1000 {
        let candidate = if n == 1 { root.join(name) } else { root.join(format!("{name}-{n}")) };
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("creating {}", candidate.display())),
        }
    }
    anyhow::bail!("no free folder name under {}", root.display())
}

/// Names Windows will not accept for a file, whatever its extension.
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A readable, filesystem-safe file name for a title: letters and digits (any language),
/// lower-cased, other runs turned into one dash, at most 60 characters.
fn file_stem(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in title.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.chars().count() >= 60 {
            break;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "untitled".into()
    } else if RESERVED.contains(&out.as_str()) {
        format!("_{out}")
    } else {
        out
    }
}

/// `file_stem`, made different from every name already `used` (compared without case, as
/// Windows and macOS do).
fn unique_name(used: &mut HashSet<String>, title: &str) -> String {
    let base = file_stem(title);
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

/// One item as a Markdown file: a small header of fields, then the title and the body.
/// The header is valid YAML, so tools that read front matter understand it.
fn markdown_for(item: &Item) -> String {
    let mut s = String::from("---\n");
    s.push_str(&format!(
        "id: {}\nkind: {}\ncreated: {}\nupdated: {}\n",
        item.id, item.kind, item.created_at, item.updated_at
    ));
    if item.pinned {
        s.push_str("pinned: true\n");
    }
    if item.archived {
        s.push_str("archived: true\n");
    }
    if item.meta.as_object().is_some_and(|m| !m.is_empty()) {
        // One line of JSON, which is also valid YAML.
        s.push_str(&format!("meta: {}\n", item.meta));
    }
    s.push_str("---\n\n");
    let title = item.title.trim().replace(['\r', '\n'], " ");
    if !title.is_empty() {
        s.push_str(&format!("# {title}\n\n"));
    }
    s.push_str(&item.body);
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ItemUpsertInput;

    fn add(db: &Db, title: &str, body: &str) -> Item {
        db.upsert(ItemUpsertInput {
            title: Some(title.into()),
            body: Some(body.into()),
            ..Default::default()
        })
        .unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn only_real_backup_names_count() {
        assert!(is_backup_name("notes-2026-11-15.db"));
        for bad in [
            "notes-2026-11-15.db.partial",
            "notes-2026-1-15.db",
            "notes-2026-11-15.sqlite",
            "notes.db",
            "other-2026-11-15.db",
            "notes-abcd-ef-gh.db",
        ] {
            assert!(!is_backup_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_backup_is_a_complete_copy_made_once_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let db = Db::open_in_memory().unwrap();
        add(&db, "Water the plants", "ficus on Thursdays");

        let made = run_if_due(&db, &backups, "2026-11-15", 7).unwrap().expect("first run makes one");
        assert_eq!(made, backups.join("notes-2026-11-15.db"));
        // The same day again: nothing new.
        assert!(run_if_due(&db, &backups, "2026-11-15", 7).unwrap().is_none());
        assert_eq!(names(&backups), ["notes-2026-11-15.db"]);

        // The copy opens as a database with the same notes, search included.
        let copy = Db::open(&made).unwrap();
        assert_eq!(copy.count().unwrap(), 1);
        assert_eq!(copy.search("ficus").unwrap().len(), 1);
    }

    #[test]
    fn an_empty_database_is_not_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        assert!(run_if_due(&db, &dir.path().join("backups"), "2026-11-15", 7).unwrap().is_none());
        assert!(!dir.path().join("backups").exists());
    }

    #[test]
    fn only_the_newest_backups_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let db = Db::open_in_memory().unwrap();
        add(&db, "a note", "");
        std::fs::create_dir_all(&backups).unwrap();
        // A stranger's file and a half-written leftover.
        std::fs::write(backups.join("readme.txt"), "mine").unwrap();
        std::fs::write(backups.join("notes-2026-11-01.db.partial"), "junk").unwrap();
        for day in 1..=9 {
            run_if_due(&db, &backups, &format!("2026-11-{day:02}"), 3).unwrap();
        }
        assert_eq!(
            names(&backups),
            ["notes-2026-11-07.db", "notes-2026-11-08.db", "notes-2026-11-09.db", "readme.txt"]
        );
    }

    #[test]
    fn removing_all_backups_is_complete_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        add(&db, "secret", "text");
        run_if_due(&db, &backups_dir(dir.path()), "2026-11-15", 7).unwrap();
        assert!(backups_dir(dir.path()).exists());
        remove_all(dir.path()).unwrap();
        assert!(!backups_dir(dir.path()).exists());
        remove_all(dir.path()).unwrap(); // nothing left: still fine
    }

    #[test]
    fn titles_become_safe_unique_file_names() {
        assert_eq!(file_stem("Q4 goals"), "q4-goals");
        assert_eq!(file_stem("  Call the landlord: the leaky faucet!!  "), "call-the-landlord-the-leaky-faucet");
        assert_eq!(file_stem("Café notes"), "café-notes");
        assert_eq!(file_stem("日本語のメモ"), "日本語のメモ");
        assert_eq!(file_stem("a/b\\c:d*e?f\"g<h>i|j"), "a-b-c-d-e-f-g-h-i-j");
        assert_eq!(file_stem(""), "untitled");
        assert_eq!(file_stem("???"), "untitled");
        // Names Windows reserves, with or without an extension.
        assert_eq!(file_stem("CON"), "_con");
        assert_eq!(file_stem("lpt1"), "_lpt1");
        assert!(file_stem(&"x".repeat(200)).chars().count() <= 60);

        let mut used = HashSet::new();
        assert_eq!(unique_name(&mut used, "Todo"), "todo");
        assert_eq!(unique_name(&mut used, "TODO"), "todo-2");
        assert_eq!(unique_name(&mut used, "todo"), "todo-3");
        assert_eq!(unique_name(&mut used, ""), "untitled");
        assert_eq!(unique_name(&mut used, ""), "untitled-2");
    }

    #[test]
    fn a_markdown_file_carries_the_fields_title_and_body() {
        let db = Db::open_in_memory().unwrap();
        let item = db
            .upsert(ItemUpsertInput {
                title: Some("Plan\nthe trip".into()),
                body: Some("Book Sintra tickets".into()),
                pinned: Some(true),
                meta: Some(serde_json::json!({"status": "doing"})),
                ..Default::default()
            })
            .unwrap();
        let md = markdown_for(&item);
        assert!(md.starts_with("---\nid: "), "{md}");
        assert!(md.contains("\nkind: note\n"));
        assert!(md.contains("\npinned: true\n"));
        assert!(!md.contains("archived:"));
        assert!(md.contains("\nmeta: {\"status\":\"doing\"}\n"));
        // A newline in a title cannot break the heading.
        assert!(md.contains("\n---\n\n# Plan the trip\n\nBook Sintra tickets\n"), "{md}");

        let plain = add(&db, "", "just text");
        let md = markdown_for(&plain);
        assert!(!md.contains("# "));
        assert!(!md.contains("meta:"));
        assert!(md.ends_with("just text\n"));
    }

    #[test]
    fn an_export_keeps_everything_in_a_new_folder_each_time() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        add(&db, "Water the plants", "ficus");
        add(&db, "Water the plants", "again, a second note with the same title");
        let archived = add(&db, "Old idea", "x");
        db.upsert(ItemUpsertInput { id: Some(archived.id.clone()), archived: Some(true), ..Default::default() })
            .unwrap();
        db.upsert(ItemUpsertInput { kind: Some("todo".into()), title: Some("Buy milk".into()), ..Default::default() })
            .unwrap();
        add(&db, "", ""); // nothing to write as Markdown

        let root = dir.path().join("exports");
        let first = export_all(&db, &root, "2026-11-15-120000").unwrap();
        assert_eq!(first.items, 5);
        assert_eq!(first.markdown, 4);
        assert_eq!(first.dir, root.join("notes-2026-11-15-120000"));

        // items.json holds all five, archived and other kinds included.
        let json = std::fs::read_to_string(first.dir.join("items.json")).unwrap();
        let back: Vec<Item> = serde_json::from_str(&json).unwrap();
        assert_eq!(back.len(), 5);
        assert!(back.iter().any(|i| i.archived));
        assert!(back.iter().any(|i| i.kind == "todo"));

        // Two notes with one title get two files.
        assert_eq!(
            names(&first.dir.join("markdown")),
            ["buy-milk.md", "old-idea.md", "water-the-plants-2.md", "water-the-plants.md"]
        );

        // The same moment again does not overwrite the first export.
        let second = export_all(&db, &root, "2026-11-15-120000").unwrap();
        assert_eq!(second.dir, root.join("notes-2026-11-15-120000-2"));
    }
}
