//! Safety copies of the user's notes, made by the core so that no rewrite of the
//! interface can ever touch them:
//!
//! * a rolling daily backup of the database (`<home>/backups/notes-YYYY-MM-DD.db`, the
//!   newest [`KEEP_BACKUPS`] kept, today's made again while the notes change: [`refresh_if_changed`]),
//!   with the attached files they list (`backups/attachments/`, see `attachments::back_up`), and
//! * an export to plain files (`<home>/exports/notes-<time>/`: `items.json` with
//!   everything, plus one Markdown file per item) that opens in any editor.
//!
//! A backup is put back from File, Restore a Backup ([`restore`]), which first keeps the notes as
//! they are (`backups/before-restore-<time>.db`), so that can be undone. A database too damaged to
//! open is set aside at startup ([`open_notes`]), so the app can still get that far. By hand: quit
//! the app, delete `notes.db` (and `notes.db-wal` / `notes.db-shm` if present) in the data folder,
//! and copy the backup there as `notes.db`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, NaiveDateTime};
use serde::Serialize;

use crate::db::{Db, Difference, Item};
use crate::state::AppState;

/// How many daily backups are kept.
pub const KEEP_BACKUPS: usize = 7;
const BACKUP_PREFIX: &str = "notes-";
const BACKUP_EXT: &str = ".db";
/// How often the running app looks at its backup of today: whether there is one, and whether the notes
/// have changed since it was made. Looking is a few small queries; copying is not, so it only copies when
/// there is something new (and an app left open for days still backs up each day).
const CHECK_EVERY: Duration = Duration::from_secs(5 * 60);
/// Today's backup is made again, if the notes changed, only when it is at least this old, so that
/// writing for an hour does not mean a copy of the whole database every five minutes. This is how far
/// behind the notes it can be (plus [`CHECK_EVERY`]).
const REFRESH_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often the files attached to notes are given their second name among the backups (see
/// `attachments::back_up`) when no new backup was made.
const ATTACHMENTS_EVERY: Duration = Duration::from_secs(60 * 60);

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
    if dir.join(backup_name(date)).exists() {
        return Ok(None);
    }
    make(db, dir, date, keep).map(Some)
}

/// [`run_if_due`], and also make today's backup again if it is out of date: the notes changed after it
/// was made, and it is at least `min_age` old. Only today's file is ever replaced (the days before keep what
/// they had), and only by a whole new copy: a copy that fails leaves the old one as it was. The Trash and
/// each note's earlier versions are in the copy, so what was deleted or overwritten since is still in it.
///
/// Without this a day's backup was whatever the notes held when the app first looked that day, however much was
/// written after.
pub fn refresh_if_changed(db: &Db, dir: &Path, date: &str, keep: usize, min_age: Duration) -> Result<Option<PathBuf>> {
    if db.count()? == 0 {
        return Ok(None);
    }
    let target = dir.join(backup_name(date));
    if target.exists() {
        let age = std::fs::metadata(&target).and_then(|m| m.modified()).ok().and_then(|made| made.elapsed().ok());
        if age.is_some_and(|age| age < min_age) {
            return Ok(None);
        }
        let now = db.summary()?;
        // A copy that can't be read is made again, not trusted.
        if Db::summary_of_copy(&target).is_ok_and(|then| then == now) {
            return Ok(None);
        }
    }
    make(db, dir, date, keep).map(Some)
}

/// Write the backup of `date` (replacing one of that day, if any) and delete the oldest beyond `keep`.
fn make(db: &Db, dir: &Path, date: &str, keep: usize) -> Result<PathBuf> {
    let target = dir.join(backup_name(date));
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    // Written under another name and renamed, so a crash half-way never leaves a broken "backup".
    let partial = dir.join(format!("{}.partial", backup_name(date)));
    let _ = std::fs::remove_file(&partial);
    if let Err(e) = db.backup_to(&partial) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    // Replaces today's file if there is one. Where it is open (Windows: the Restore screen is reading it),
    // that fails, the old copy stays, and the next look tries again.
    if let Err(e) = std::fs::rename(&partial, &target) {
        let _ = std::fs::remove_file(&partial);
        return Err(anyhow::Error::new(e).context(format!("saving {}", target.display())));
    }
    prune(dir, keep);
    Ok(target)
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
    crate::attachments::remove_tree(&dir).with_context(|| format!("removing {}", dir.display()))
}

/// Back up at startup, and keep today's backup up to date: every few minutes the notes are looked at, and
/// if they changed since the day's backup was made (and it is a few minutes old) it is made again.
pub fn start(state: Arc<AppState>) {
    let spawned = std::thread::Builder::new().name("backups".into()).spawn(move || {
        let mut attached_at: Option<Instant> = None;
        loop {
            let dir = backups_dir(&state.paths.home);
            let today = Local::now().format("%Y-%m-%d").to_string();
            let made = match refresh_if_changed(&state.db, &dir, &today, KEEP_BACKUPS, REFRESH_AFTER) {
                Ok(Some(path)) => {
                    tracing::info!("backup written to {}", path.display());
                    true
                }
                Ok(None) => false,
                Err(e) => {
                    tracing::warn!("backup failed: {e:#}");
                    false
                }
            };
            // After the copy of the database, so what it lists is covered. With no new copy there is little
            // to do (a file attached since is picked up by the next copy), so not at every look.
            if made || attached_at.is_none_or(|at| at.elapsed() >= ATTACHMENTS_EVERY) {
                attached_at = Some(Instant::now());
                if let Err(e) = crate::attachments::back_up(&state.db, &state.paths.home) {
                    tracing::warn!("backing up attached files failed: {e:#}");
                }
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("could not start the backup thread: {e}");
    }
}

// ------------------------------------------------------------------ restore

/// How many copies made by restoring are kept.
pub const KEEP_BEFORE_RESTORE: usize = 10;
const BEFORE_PREFIX: &str = "before-restore-";
const BEFORE_STAMP: &str = "%Y-%m-%d-%H%M%S-%3f";

/// `before-restore-YYYY-MM-DD-HHMMSS-mmm.db`: the notes as they were before a restore.
fn is_before_restore_name(name: &str) -> bool {
    name.strip_prefix(BEFORE_PREFIX)
        .and_then(|rest| rest.strip_suffix(BACKUP_EXT))
        .is_some_and(|stamp| {
            stamp.len() == 21
                && stamp
                    .char_indices()
                    .all(|(i, c)| if matches!(i, 4 | 7 | 10 | 17) { c == '-' } else { c.is_ascii_digit() })
        })
}

/// A copy of the database that can be put back: a daily backup, or one made by restoring.
pub(crate) fn is_copy_name(name: &str) -> bool {
    is_backup_name(name) || is_before_restore_name(name)
}

fn file_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// A copy as the Restore screen lists it.
#[derive(Debug, Serialize)]
pub struct SavedCopy {
    pub name: String,
    /// `2026-12-08`.
    pub date: String,
    /// When it was made, if that is known.
    pub taken_at: Option<String>,
    pub before_restore: bool,
    /// What putting it back would change. `None`: it can't be read.
    pub holds: Option<Difference>,
}

/// Every copy that can be put back: the daily backups, then those made by restoring, newest first.
pub fn copies(db: &Db, home: &Path) -> Vec<SavedCopy> {
    let dir = backups_dir(home);
    let mut names: Vec<String> = file_names(&dir).into_iter().filter(|n| is_copy_name(n)).collect();
    names.sort_by_key(|n| (is_before_restore_name(n), std::cmp::Reverse(n.clone())));
    names.into_iter().map(|name| describe(db, &dir, name)).collect()
}

fn describe(db: &Db, dir: &Path, name: String) -> SavedCopy {
    let path = dir.join(&name);
    let before_restore = is_before_restore_name(&name);
    let prefix = if before_restore { BEFORE_PREFIX } else { BACKUP_PREFIX };
    let stamp = &name[prefix.len()..name.len() - BACKUP_EXT.len()];
    let date = stamp[..10].to_string();
    let taken_at = if before_restore {
        NaiveDateTime::parse_from_str(stamp, BEFORE_STAMP).ok().and_then(|t| t.and_local_timezone(Local).earliest())
    } else {
        // The file's own time, unless the file was copied here since.
        std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .map(DateTime::<Local>::from)
            .filter(|t| t.format("%Y-%m-%d").to_string() == date)
    };
    let holds = db.compare_with(&path).map_err(|e| tracing::warn!("reading {name}: {e}")).ok();
    SavedCopy { name, date, taken_at: taken_at.map(|t| t.to_rfc3339()), before_restore, holds }
}

/// Put the copy called `name` in place of the notes. The notes as they are now are copied first
/// (unless there are none), and the name of that copy is returned.
pub fn restore(db: &Db, home: &Path, name: &str) -> Result<Option<String>> {
    let dir = backups_dir(home);
    let source = dir.join(name);
    if !is_copy_name(name) || !source.is_file() {
        bail!("that backup is no longer there");
    }
    Db::check_copy(&source)?; // before anything else, so a bad one costs nothing
    // The files the notes have now get their names among the backups, for the copy about to be made.
    if let Err(e) = crate::attachments::back_up(db, home) {
        tracing::warn!("backing up attached files failed: {e:#}");
    }
    let kept = keep_current(db, &dir).context("keeping a copy of your notes as they are now")?;
    db.restore_from(&source)?;
    let mut older: Vec<String> = file_names(&dir).into_iter().filter(|n| is_before_restore_name(n)).collect();
    older.sort();
    let excess = older.len().saturating_sub(KEEP_BEFORE_RESTORE);
    for name in older.into_iter().take(excess) {
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(kept)
}

fn keep_current(db: &Db, dir: &Path) -> Result<Option<String>> {
    // A database that can't even be counted may hold anything, so it is copied.
    if db.holds_nothing().unwrap_or(false) {
        return Ok(None);
    }
    let name = format!("{BEFORE_PREFIX}{}{BACKUP_EXT}", Local::now().format(BEFORE_STAMP));
    let partial = dir.join(format!("{name}.partial"));
    let _ = std::fs::remove_file(&partial);
    if let Err(e) = db.backup_to(&partial) {
        tracing::warn!("copying the notes failed ({e}); copying the database page by page instead");
        let _ = std::fs::remove_file(&partial);
        db.copy_pages_to(&partial)?;
    }
    std::fs::rename(&partial, dir.join(&name)).context("saving the copy")?;
    Ok(Some(name))
}

/// Open the notes. A database that SQLite says is damaged, which would otherwise stop the app from
/// starting, is put among the backups as `damaged-<time>.db` and an empty one is started, so that a
/// backup can be restored. The second value then says so, for the screen.
pub fn open_notes(home: &Path, db_path: &Path) -> Result<(Db, Option<String>)> {
    match Db::open(db_path) {
        Ok(db) => Ok((db, None)),
        Err(e) if e.is_damage() => {
            let dir = backups_dir(home);
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            let aside = dir.join(format!("damaged-{}{BACKUP_EXT}", Local::now().format(BEFORE_STAMP)));
            // The write-ahead log goes with it, or it would be applied to the new database.
            for end in ["", "-wal", "-shm"] {
                let beside = |p: &Path| PathBuf::from(format!("{}{end}", p.display()));
                if beside(db_path).exists() {
                    std::fs::rename(beside(db_path), beside(&aside)).context("setting the damaged database aside")?;
                }
            }
            tracing::error!("notes.db is damaged ({e}); it was moved to {}", aside.display());
            let said = format!(
                "Your notes could not be opened: the database file is damaged. It was kept as {}, and the app has started with an empty one.",
                aside.display()
            );
            Ok((Db::open(db_path)?, Some(said)))
        }
        Err(e) => Err(e.into()),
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
    /// Attached files copied into `files/`.
    pub files: usize,
}

/// Export everything to a new, timestamped folder under `<home>/exports/`.
pub fn export_now(db: &Db, home: &Path) -> Result<Exported> {
    let stamp = Local::now().format("%Y-%m-%d-%H%M%S").to_string();
    export_all(db, home, &exports_dir(home), &stamp)
}

/// Copy the notes' attached files into `dir/files/` under readable names, with a list of them in
/// `dir/attachments.json`. Returns each one's id and its new name.
fn export_files(db: &Db, home: &Path, dir: &Path) -> Result<Vec<(String, String)>> {
    let attached = db.attachments_in_notes()?;
    if attached.is_empty() {
        return Ok(Vec::new());
    }
    let files = dir.join("files");
    std::fs::create_dir_all(&files).with_context(|| format!("creating {}", files.display()))?;
    let mut used = HashSet::new();
    let mut named = Vec::new();
    let mut list = Vec::new();
    for a in &attached {
        let Some(source) = crate::attachments::locate(home, &a.sha256) else {
            tracing::warn!("export: the file of attachment {} is missing", a.id);
            continue;
        };
        // No spaces, so the name works as it is in a Markdown link.
        let path = Path::new(&a.name);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext: String = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let ext: String = ext.chars().filter(|c| c.is_alphanumeric()).collect();
        let mut name = unique_name(&mut used, &stem);
        if !ext.is_empty() {
            name = format!("{name}.{}", ext.to_lowercase());
        }
        std::fs::copy(&source, files.join(&name)).with_context(|| format!("copying {}", a.name))?;
        list.push(serde_json::json!({
            "id": a.id, "item_id": a.item_id, "name": a.name, "mime": a.mime, "size": a.size,
            "file": format!("files/{name}"),
        }));
        named.push((a.id.clone(), name));
    }
    let json = serde_json::to_string_pretty(&list).context("encoding the list of files")?;
    std::fs::write(dir.join("attachments.json"), json).context("writing attachments.json")?;
    Ok(named)
}

/// Write `items.json` (every item of every kind, archived or not, lossless), one Markdown file per
/// item and the attached files into a new folder `root/notes-<stamp>`.
pub fn export_all(db: &Db, home: &Path, root: &Path, stamp: &str) -> Result<Exported> {
    let items = db.all_items()?;
    let dir = fresh_dir(root, &format!("notes-{stamp}"))?;
    let json = serde_json::to_string_pretty(&items).context("encoding the notes")?;
    std::fs::write(dir.join("items.json"), json).context("writing items.json")?;

    let files = export_files(db, home, &dir)?;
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
        let mut text = markdown_for(item);
        for (id, file) in &files {
            let beside = format!("../files/{file}");
            text = text.replace(&format!("attachment:{id}"), &beside);
            text = text.replace(&format!("/{}{id}", crate::attachments::URL_PREFIX), &beside);
        }
        std::fs::write(&path, text)
            .with_context(|| format!("writing {}", path.display()))?;
        markdown += 1;
    }
    Ok(Exported { dir, items: items.len(), markdown, files: files.len() })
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
pub(crate) const RESERVED: &[&str] = &[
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

    /// The notes a copy holds, read as they are: opening one as a `Db` would change the file (it sets the
    /// journal mode).
    fn held_by(copy: &Path) -> Vec<(String, String)> {
        let conn = rusqlite::Connection::open_with_flags(copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut stmt = conn.prepare("SELECT title, body FROM items ORDER BY title").unwrap();
        let held = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        held
    }

    fn trashed_in(copy: &Path) -> i64 {
        let conn = rusqlite::Connection::open_with_flags(copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row("SELECT COUNT(*) FROM trash", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_days_backup_is_made_again_when_the_notes_changed_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        let first = add(&db, "first", "one");
        let again = |db: &Db| refresh_if_changed(db, &backups, "2026-11-15", 7, Duration::ZERO).unwrap();

        let made = again(&db).expect("the first copy of the day");
        assert_eq!(held_by(&made), [("first".into(), "one".into())]);
        assert!(again(&db).is_none(), "nothing changed: the copy is left alone");

        // A note added, a note edited, a note deleted: each is a reason to make it again.
        let second = add(&db, "second", "two");
        assert_eq!(again(&db), Some(made.clone()), "the same file, replaced");
        assert_eq!(held_by(&made), [("first".into(), "one".into()), ("second".into(), "two".into())]);
        assert!(again(&db).is_none());

        db.upsert(ItemUpsertInput { id: Some(first.id.clone()), body: Some("one, edited".into()), ..Default::default() })
            .unwrap();
        assert!(again(&db).is_some());
        assert_eq!(held_by(&made)[0], ("first".into(), "one, edited".into()));

        db.delete(&second.id).unwrap();
        assert!(again(&db).is_some());
        assert_eq!(held_by(&made), [("first".into(), "one, edited".into())]);
        assert_eq!(trashed_in(&made), 1, "what was deleted is in the Trash of the copy");
        assert!(again(&db).is_none());
        assert_eq!(names(&backups), ["notes-2026-11-15.db"], "no half-written file is left, and there is still one file");
    }

    #[test]
    fn a_recent_backup_is_not_made_again_yet_and_earlier_days_are_never_touched() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        add(&db, "first", "one");
        run_if_due(&db, &backups, "2026-11-14", 7).unwrap().unwrap();
        let yesterday = std::fs::read(backups.join("notes-2026-11-14.db")).unwrap();

        let hour = Duration::from_secs(3600);
        let made = refresh_if_changed(&db, &backups, "2026-11-15", 7, hour).unwrap().unwrap();
        add(&db, "second", "two");
        assert!(refresh_if_changed(&db, &backups, "2026-11-15", 7, hour).unwrap().is_none(), "too soon after the last copy");
        assert_eq!(held_by(&made).len(), 1);
        assert!(refresh_if_changed(&db, &backups, "2026-11-15", 7, Duration::ZERO).unwrap().is_some());
        assert_eq!(held_by(&made).len(), 2);

        assert_eq!(std::fs::read(backups.join("notes-2026-11-14.db")).unwrap(), yesterday, "yesterday's copy is as it was");
    }

    #[test]
    fn a_backup_that_cannot_be_read_is_replaced_and_an_empty_database_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let db = Db::open(&dir.path().join("notes.db")).unwrap();
        add(&db, "first", "one");
        let made = refresh_if_changed(&db, &backups, "2026-11-15", 7, Duration::ZERO).unwrap().unwrap();

        std::fs::write(&made, b"this is not a database").unwrap();
        assert!(refresh_if_changed(&db, &backups, "2026-11-15", 7, Duration::ZERO).unwrap().is_some());
        assert_eq!(held_by(&made), [("first".into(), "one".into())]);

        // After the notes were erased the good copy of today stays.
        db.erase_all().unwrap();
        assert!(refresh_if_changed(&db, &backups, "2026-11-15", 7, Duration::ZERO).unwrap().is_none());
        assert_eq!(held_by(&made), [("first".into(), "one".into())]);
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

    fn titles(db: &Db) -> Vec<String> {
        db.all_items().unwrap().into_iter().map(|i| i.title).collect()
    }

    #[test]
    fn a_restore_can_be_undone_and_keeps_the_attached_files() {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("notes.db")).unwrap();
        let dir = backups_dir(home.path());
        add(&db, "old note", "");
        run_if_due(&db, &dir, "2026-11-15", 7).unwrap();
        let note = add(&db, "newer note", "");
        let a = crate::attachments::add(&db, home.path(), &note.id, "a.txt", "", b"hello").unwrap();
        let sha = db.attachment(&a.id).unwrap().unwrap().sha256;

        let listed = copies(&db, home.path());
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].date.as_str(), listed[0].before_restore), ("2026-11-15", false));
        assert_eq!(listed[0].holds, Some(Difference { notes: 1, gone: 1, back: 0, older: 0 }));

        let kept = restore(&db, home.path(), "notes-2026-11-15.db").unwrap().expect("a copy of what was there");
        assert_eq!(titles(&db), ["old note"]);
        let listed = copies(&db, home.path());
        assert_eq!(listed.len(), 2);
        assert!(listed[1].before_restore && listed[1].taken_at.is_some(), "{:?}", listed[1]);
        assert_eq!(listed[1].name, kept);
        // Only that copy lists the file now, and it is enough to keep it.
        std::fs::remove_file(home.path().join("attachments").join(&sha)).unwrap();
        crate::attachments::back_up(&db, home.path()).unwrap();

        restore(&db, home.path(), &kept).unwrap();
        assert_eq!(titles(&db), ["old note", "newer note"]);
        assert!(crate::attachments::locate(home.path(), &sha).is_some());
    }

    #[test]
    fn only_a_sound_copy_among_the_backups_is_restored() {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("notes.db")).unwrap();
        add(&db, "mine", "");
        let dir = backups_dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes-2026-11-15.db"), "junk".repeat(500)).unwrap();
        db.backup_to(&dir.join("someone-else.db")).unwrap();
        for name in ["notes-2026-11-15.db", "notes-2026-11-16.db", "someone-else.db", "../notes.db"] {
            assert!(restore(&db, home.path(), name).is_err(), "{name}");
        }
        assert_eq!(titles(&db), ["mine"]);
        let listed = copies(&db, home.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].holds, None);
        assert_eq!(file_names(&dir).len(), 2, "nothing was copied for a restore that did not happen");
    }

    #[test]
    fn restoring_keeps_only_so_many_copies_and_none_of_nothing() {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("notes.db")).unwrap();
        let dir = backups_dir(home.path());
        add(&db, "a note", "");
        run_if_due(&db, &dir, "2026-11-15", 7).unwrap();
        for n in 0..KEEP_BEFORE_RESTORE + 3 {
            std::fs::write(dir.join(format!("before-restore-2020-01-01-000000-{n:03}.db")), "").unwrap();
        }
        db.erase_all().unwrap();
        assert_eq!(restore(&db, home.path(), "notes-2026-11-15.db").unwrap(), None);
        let made = file_names(&dir).into_iter().filter(|n| is_before_restore_name(n)).count();
        assert_eq!(made, KEEP_BEFORE_RESTORE);
    }

    #[test]
    fn a_damaged_database_is_set_aside_so_the_app_can_start() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("notes.db");
        let junk = "this is not a database".repeat(500);
        std::fs::write(&path, &junk).unwrap();

        let (db, said) = open_notes(home.path(), &path).unwrap();
        assert_eq!(db.count().unwrap(), 0);
        assert!(said.unwrap().contains("damaged-"));
        let aside: Vec<String> =
            file_names(&backups_dir(home.path())).into_iter().filter(|n| n.starts_with("damaged-")).collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read_to_string(backups_dir(home.path()).join(&aside[0])).unwrap(), junk);
        assert!(copies(&db, home.path()).is_empty(), "it is not offered as a backup");

        drop(db);
        assert!(open_notes(home.path(), &path).unwrap().1.is_none(), "a good one is just opened");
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
        let first = export_all(&db, dir.path(), &root, "2026-11-15-120000").unwrap();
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
        let second = export_all(&db, dir.path(), &root, "2026-11-15-120000").unwrap();
        assert_eq!(second.dir, root.join("notes-2026-11-15-120000-2"));
    }

    #[test]
    fn an_export_takes_the_attached_files_and_points_the_markdown_at_them() {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let note = add(&db, "Trip", "");
        let a = crate::attachments::add(&db, home.path(), &note.id, "Sea View.PNG", "", b"png").unwrap();
        let body = format!("![the sea]({})", a.reference);
        db.upsert(ItemUpsertInput { id: Some(note.id), body: Some(body), ..Default::default() }).unwrap();

        let out = export_all(&db, home.path(), &home.path().join("exports"), "x").unwrap();
        assert_eq!(out.files, 1);
        assert_eq!(std::fs::read(out.dir.join("files/sea-view.png")).unwrap(), b"png");
        let md = std::fs::read_to_string(out.dir.join("markdown/trip.md")).unwrap();
        assert!(md.contains("![the sea](../files/sea-view.png)"), "{md}");
        let list = std::fs::read_to_string(out.dir.join("attachments.json")).unwrap();
        assert!(list.contains("\"file\": \"files/sea-view.png\""), "{list}");
    }
}
