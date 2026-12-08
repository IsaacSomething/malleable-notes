//! Bringing notes in (File, Import Notes…): a folder this app exported (see `backup`), or Markdown
//! and plain text files from anywhere. It only ever adds (`db/import.rs`).
//!
//! The folder or files are chosen in the system's own dialog ([`pick`]), so no page names a path.
//! What is read may have been made by someone else, so nothing is followed out of the folder that
//! was chosen: a crafted export must not get the app to take in a file such as its own API keys,
//! which the interface could then read as an attachment.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::attachments;
use crate::db::{Db, Incoming, MAX_BODY_BYTES, MAX_TITLE_CHARS};

/// The most text files taken from one choice, so that picking the wrong folder doesn't bury the
/// notes. An export of the app's own has no such limit.
const MAX_TEXT_FILES: usize = 5_000;
/// How many files and folders are looked at before giving up on a folder.
const MAX_ENTRIES: usize = 50_000;
const MAX_DEPTH: usize = 16;
/// How many of the things left out are named.
const NAMED_SKIPS: usize = 20;
const TEXT_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];

// ----------------------------------------------------------------- choosing

/// What the user chose in the system's dialog.
pub enum Picked {
    Folder(PathBuf),
    Files(Vec<PathBuf>),
}

/// Ask for a folder, or for files. `None` if the user closed the dialog.
pub async fn pick(app: &AppHandle, home: &Path, files: bool) -> Option<Picked> {
    // Debug builds only: the end-to-end tests can't click in a system dialog.
    if cfg!(debug_assertions) {
        if let Some(path) = std::env::var_os("MALLEABLE_NOTES_IMPORT_FROM").map(PathBuf::from) {
            return Some(if path.is_dir() { Picked::Folder(path) } else { Picked::Files(vec![path]) });
        }
    }
    // Built apart from the `await`: the window's handle must not be held across it.
    let dialog = |title| {
        let dialog = rfd::AsyncFileDialog::new().set_title(title);
        match app.get_window("main") {
            Some(window) => dialog.set_parent(&window),
            None => dialog,
        }
    };
    if files {
        let chosen = {
            let extensions: Vec<&str> = TEXT_EXTENSIONS.iter().copied().chain(["json"]).collect();
            dialog("Import files").add_filter("Notes (Markdown, text, items.json)", &extensions).pick_files()
        };
        Some(Picked::Files(chosen.await?.iter().map(|f| f.path().to_path_buf()).collect()))
    } else {
        let chosen = {
            let exports = crate::backup::exports_dir(home);
            let folder = dialog("Import a folder");
            // Where the app's own exports are, which is not an easy place to find.
            if exports.is_dir() { folder.set_directory(exports) } else { folder }.pick_folder()
        };
        Some(Picked::Folder(chosen.await?.path().to_path_buf()))
    }
}

// ------------------------------------------------------------------ reading

#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub name: String,
    pub why: String,
}

/// A file that came with an export.
struct IncomingFile {
    id: String,
    item_id: String,
    name: String,
    mime: String,
    path: PathBuf,
}

/// What was read and is ready to be added.
#[derive(Default)]
pub struct Plan {
    from: String,
    export: bool,
    notes: Vec<Incoming>,
    files: Vec<IncomingFile>,
    skipped: Vec<Skipped>,
}

impl Plan {
    fn skip(&mut self, name: impl Into<String>, why: impl Into<String>) {
        self.skipped.push(Skipped { name: name.into(), why: why.into() });
    }
}

impl Picked {
    pub fn read(&self) -> Result<Plan> {
        match self {
            Picked::Folder(folder) => read_folder(folder),
            Picked::Files(files) => read_files(files),
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_export(folder: &Path) -> bool {
    folder.join("items.json").is_file() && folder.join("markdown").is_dir()
}

fn read_folder(folder: &Path) -> Result<Plan> {
    if is_export(folder) {
        return read_export(folder);
    }
    // A folder inside an export means the export.
    if matches!(file_name(folder).as_str(), "markdown" | "files") {
        if let Some(parent) = folder.parent().filter(|p| is_export(p)) {
            return read_export(parent);
        }
    }
    let mut plan = Plan { from: folder.display().to_string(), ..Default::default() };
    let mut found = Vec::new();
    let mut seen = 0;
    let mut folders = vec![(folder.to_path_buf(), 0)];
    while let Some((current, depth)) = folders.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(e).context("the folder could not be read"),
            Err(_) => {
                plan.skip(file_name(&current), "the folder could not be read");
                continue;
            }
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                bail!("That folder holds too much to look through. Choose the folder your notes are in.");
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // Hidden folders hold other programs' own business (`.git`, `.obsidian`, `.trash`).
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            // Links are not followed.
            if kind.is_dir() {
                if is_export(&path) {
                    plan.skip(name, "an export of this app: choose it by itself");
                } else if depth < MAX_DEPTH {
                    folders.push((path, depth + 1));
                }
            } else if kind.is_file() && is_text_file(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    read_text_files(&mut plan, &found)?;
    Ok(plan)
}

fn read_files(files: &[PathBuf]) -> Result<Plan> {
    // `items.json` chosen by hand is an export.
    if let Some(folder) = files.iter().find(|f| file_name(f) == "items.json").and_then(|f| f.parent()) {
        return read_export(folder);
    }
    let from = match files {
        [one] => one.display().to_string(),
        many => format!("{} files", many.len()),
    };
    let mut plan = Plan { from, ..Default::default() };
    let (text, other): (Vec<&PathBuf>, Vec<&PathBuf>) = files.iter().partition(|f| is_text_file(f));
    for file in other {
        plan.skip(file_name(file), "not a Markdown or text file");
    }
    let text: Vec<PathBuf> = text.into_iter().cloned().collect();
    read_text_files(&mut plan, &text)?;
    Ok(plan)
}

fn is_text_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| TEXT_EXTENSIONS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
}

fn read_text_files(plan: &mut Plan, files: &[PathBuf]) -> Result<()> {
    if files.len() > MAX_TEXT_FILES {
        bail!("That is {} text files; the most at once is {MAX_TEXT_FILES}. Choose a smaller folder.", files.len());
    }
    for path in files {
        match read_text_file(path) {
            Ok(note) => plan.notes.push(note),
            Err(why) => plan.skip(file_name(path), why),
        }
    }
    Ok(())
}

/// The text of a file: UTF-8, or UTF-16 as some Windows programs write it, with plain line ends.
fn decode(bytes: &[u8]) -> Result<String, String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|p| unit([p[0], p[1]])).collect();
        String::from_utf16(&units).map_err(|_| "not readable text".to_string())
    };
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes)?,
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes)?,
        _ => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            String::from_utf8(bytes.to_vec()).map_err(|_| "not UTF-8 text".to_string())?
        }
    };
    if text.contains('\0') {
        return Err("not a text file".into());
    }
    Ok(text.replace("\r\n", "\n"))
}

/// A `# Heading` on the first line, and what follows it.
fn heading(text: &str) -> Option<(&str, &str)> {
    let (line, rest) = text.strip_prefix("# ").map(|t| t.split_once('\n').unwrap_or((t, "")))?;
    let title = line.trim();
    let usable = !title.is_empty() && title.chars().count() <= MAX_TITLE_CHARS;
    usable.then(|| (title, rest.strip_prefix('\n').unwrap_or(rest)))
}

/// One of the Markdown files of an export, taken by itself: the fields at its top are the app's own.
fn from_export_markdown(text: &str) -> Option<Incoming> {
    let (head, after) = text.strip_prefix("---\nid: ")?.split_once("\n---\n")?;
    let mut lines = head.lines();
    let mut note = Incoming { id: Some(lines.next()?.to_string()), ..Default::default() };
    for line in lines {
        let (key, value) = line.split_once(": ")?;
        match key {
            "kind" => note.kind = Some(value.to_string()),
            "created" => note.created_at = Some(value.to_string()),
            "updated" => note.updated_at = Some(value.to_string()),
            "pinned" => note.pinned = value == "true",
            "archived" => note.archived = value == "true",
            "meta" => note.meta = serde_json::from_str::<Value>(value).ok()?,
            _ => return None, // someone else's front matter
        }
    }
    note.kind.as_ref()?;
    note.created_at.as_ref()?;
    let after = after.strip_prefix('\n').unwrap_or(after);
    let (title, body) = heading(after).unwrap_or(("", after));
    note.title = title.to_string();
    note.body = body.strip_suffix('\n').unwrap_or(body).to_string();
    Some(note)
}

/// A note from the text of a file called `stem`.
fn note_from(text: &str, stem: &str, markdown: bool) -> Incoming {
    if markdown {
        if let Some(note) = from_export_markdown(text) {
            return note;
        }
    }
    let (title, body) = match heading(text).filter(|_| markdown) {
        Some(found) => found,
        None => (stem, text),
    };
    Incoming {
        title: title.chars().take(MAX_TITLE_CHARS).collect(),
        body: body.strip_suffix('\n').unwrap_or(body).to_string(),
        ..Default::default()
    }
}

fn written(time: std::io::Result<SystemTime>) -> Option<String> {
    Some(DateTime::<Utc>::from(time.ok()?).to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn read_text_file(path: &Path) -> Result<Incoming, String> {
    let unread = |_| "could not be read".to_string();
    let meta = std::fs::metadata(path).map_err(unread)?;
    if meta.len() > MAX_BODY_BYTES as u64 {
        return Err("larger than 5 MB".into());
    }
    let text = decode(&std::fs::read(path).map_err(unread)?)?;
    if text.trim().is_empty() {
        return Err("empty".into());
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let markdown = !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    let mut note = note_from(&text, &stem, markdown);
    // The file's own dates, unless it says. A copied file can look newer than its last change.
    let changed = written(meta.modified());
    let made = written(meta.created()).into_iter().chain(changed.clone()).min();
    note.created_at = note.created_at.or(made);
    note.updated_at = note.updated_at.or(changed);
    match note.problem() {
        Some(why) => Err(why),
        None => Ok(note),
    }
}

/// An entry of an export's `attachments.json`.
#[derive(Deserialize)]
struct ExportedFile {
    id: String,
    item_id: String,
    name: String,
    #[serde(default)]
    mime: String,
    file: String,
}

/// The file an export's list calls `files/<name>`, if it really is a file inside the export.
fn inside(export: &Path, file: &str) -> Option<PathBuf> {
    let name = file.strip_prefix("files/")?;
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':']) {
        return None;
    }
    // A link in the folder must not lead out of it.
    let root = dunce::canonicalize(export).ok()?;
    let real = dunce::canonicalize(export.join("files").join(name)).ok()?;
    (real.starts_with(&root) && real.is_file()).then_some(real)
}

fn json_list(path: &Path) -> Result<Vec<Value>> {
    let name = file_name(path);
    let text = std::fs::read_to_string(path).with_context(|| format!("{name} could not be read"))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| format!("{name} is not a list, as an export of this app has it"))
}

fn read_export(folder: &Path) -> Result<Plan> {
    let mut plan = Plan { from: folder.display().to_string(), export: true, ..Default::default() };
    for (i, entry) in json_list(&folder.join("items.json"))?.into_iter().enumerate() {
        let title = entry.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty());
        let name: String = title.map_or_else(|| format!("item {}", i + 1), |t| t.chars().take(60).collect());
        // Every item of an export has these two.
        let note = entry
            .get("id")
            .and_then(|_| entry.get("body"))
            .and_then(|_| serde_json::from_value::<Incoming>(entry.clone()).ok());
        match note {
            None => plan.skip(name, "not a note"),
            Some(note) => match note.problem() {
                Some(why) => plan.skip(name, why),
                None => plan.notes.push(note),
            },
        }
    }
    let list = folder.join("attachments.json");
    if !list.is_file() {
        return Ok(plan);
    }
    for entry in json_list(&list)? {
        let Ok(a) = serde_json::from_value::<ExportedFile>(entry) else {
            plan.skip("an attached file", "its entry in attachments.json can't be read");
            continue;
        };
        let Some(path) = inside(folder, &a.file) else {
            plan.skip(a.name, "the export has no such file");
            continue;
        };
        if std::fs::metadata(&path).map_or(true, |m| m.len() > attachments::MAX_BYTES as u64) {
            plan.skip(a.name, "too large to attach");
            continue;
        }
        plan.files.push(IncomingFile { id: a.id, item_id: a.item_id, name: a.name, mime: a.mime, path });
    }
    Ok(plan)
}

// ------------------------------------------------------------------- adding

/// What an import will do ([`preview`]) or did ([`run`]).
#[derive(Debug, Serialize)]
pub struct Summary {
    /// The folder or files it was read from.
    pub from: String,
    pub export: bool,
    /// Notes added.
    pub added: usize,
    /// Of those, the ones added beside a note that holds something else.
    pub beside: usize,
    /// Notes left out because they are here already.
    pub already: usize,
    /// Attached files added.
    pub files: usize,
    /// The first few things that can't be brought in, and how many there are.
    pub skipped: Vec<Skipped>,
    pub skipped_total: usize,
}

fn summary(plan: &Plan, counts: crate::db::ImportCounts, files: usize, mut skipped: Vec<Skipped>) -> Summary {
    let skipped_total = skipped.len();
    skipped.truncate(NAMED_SKIPS);
    Summary {
        from: plan.from.clone(),
        export: plan.export,
        added: counts.added,
        beside: counts.beside,
        already: counts.already,
        files,
        skipped,
        skipped_total,
    }
}

/// What adding `plan` would do now. Changes nothing.
pub fn preview(db: &Db, home: &Path, plan: &Plan) -> Result<Summary> {
    let counts = db.preview_import(&plan.notes)?;
    let files = plan.files.iter().filter(|f| !attachments::is_here(db, home, &f.id)).count();
    Ok(summary(plan, counts, files, plan.skipped.clone()))
}

/// Add what was read. The notes go in together; a file that fails is named and the rest carry on
/// (importing again picks it up).
pub fn run(db: &Db, home: &Path, plan: &Plan) -> Result<Summary> {
    let (counts, ids) = db.import(&plan.notes)?;
    // A file follows its note to whatever id that has here.
    let moved: HashMap<&str, &str> =
        plan.notes.iter().zip(&ids).filter_map(|(n, id)| Some((n.id.as_deref()?, id.as_str()))).collect();
    let mut skipped = plan.skipped.clone();
    let mut files = 0;
    for f in &plan.files {
        if attachments::is_here(db, home, &f.id) {
            continue;
        }
        let item = moved.get(f.item_id.as_str()).copied().unwrap_or(&f.item_id);
        let taken = std::fs::read(&f.path)
            .context("it could not be read")
            .and_then(|bytes| attachments::bring_in(db, home, &f.id, item, &f.name, &f.mime, &bytes));
        match taken {
            Ok(()) => files += 1,
            Err(e) => skipped.push(Skipped { name: f.name.clone(), why: format!("{e:#}") }),
        }
    }
    Ok(summary(plan, counts, files, skipped))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::db::{Item, ItemUpsertInput};

    fn open() -> (tempfile::TempDir, Db) {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("notes.db")).unwrap();
        (home, db)
    }

    fn write(folder: &Path, name: &str, text: impl AsRef<[u8]>) {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn everything(db: &Db) -> Vec<Item> {
        db.all_items().unwrap()
    }

    /// A note with fields and a picture, an archived todo, and an export of them.
    fn exported() -> (tempfile::TempDir, Db, PathBuf) {
        let (home, db) = open();
        let note = db
            .upsert(ItemUpsertInput {
                title: Some("Trip".into()),
                meta: Some(json!({ "status": "doing" })),
                pinned: Some(true),
                ..Default::default()
            })
            .unwrap();
        let a = attachments::add(&db, home.path(), &note.id, "Sea View.png", "", b"png").unwrap();
        let body = format!("![the sea]({})\n", a.reference);
        db.upsert(ItemUpsertInput { id: Some(note.id), body: Some(body), ..Default::default() }).unwrap();
        db.upsert(ItemUpsertInput {
            kind: Some("todo".into()),
            title: Some("Buy milk".into()),
            archived: Some(true),
            ..Default::default()
        })
        .unwrap();
        let out = crate::backup::export_all(&db, home.path(), &home.path().join("exports"), "x").unwrap();
        (home, db, out.dir)
    }

    #[test]
    fn an_export_comes_back_whole_in_another_copy_of_the_app() {
        let (_old_home, old, export) = exported();
        let (home, db) = open();
        let plan = read_folder(&export).unwrap();
        let before = preview(&db, home.path(), &plan).unwrap();
        assert_eq!((before.export, before.added, before.files, before.skipped_total), (true, 2, 1, 0));
        assert!(everything(&db).is_empty());

        let done = run(&db, home.path(), &plan).unwrap();
        assert_eq!((done.added, done.beside, done.already, done.files), (2, 0, 0, 1));
        assert_eq!(everything(&db), everything(&old), "ids, dates, fields and all");
        let note = everything(&db).into_iter().find(|i| i.title == "Trip").unwrap();
        let file = &db.attachments_of(&note.id).unwrap()[0];
        assert_eq!(file.name, "Sea View.png");
        assert!(note.body.contains(&file.reference), "the text still leads to it");
        let path = attachments::locate(home.path(), &file.sha256).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"png");

        let again = run(&db, home.path(), &read_folder(&export).unwrap()).unwrap();
        assert_eq!((again.added, again.already, again.files), (0, 2, 0));
    }

    #[test]
    fn an_export_is_known_by_its_inside_folders_and_its_list() {
        let (_home, _db, export) = exported();
        for plan in [
            read_folder(&export.join("markdown")).unwrap(),
            read_folder(&export.join("files")).unwrap(),
            read_files(&[export.join("items.json")]).unwrap(),
        ] {
            assert!(plan.export);
            assert_eq!(plan.notes.len(), 2);
        }
        // The folder holding exports is not one: taking every file in it would make doubles.
        let above = read_folder(export.parent().unwrap()).unwrap();
        assert!(above.notes.is_empty());
        assert!(above.skipped[0].why.contains("choose it by itself"));
    }

    #[test]
    fn one_markdown_file_of_an_export_keeps_its_fields() {
        let (_home, old, export) = exported();
        let plan = read_files(&[export.join("markdown/buy-milk.md")]).unwrap();
        let (home, db) = open();
        run(&db, home.path(), &plan).unwrap();
        let todo = everything(&old).into_iter().find(|i| i.kind == "todo").unwrap();
        let back = db.get(&todo.id).unwrap().unwrap();
        assert_eq!((back.title, back.kind, back.archived), (todo.title, todo.kind, true));
        assert_eq!((back.body, back.created_at), (todo.body, todo.created_at));
    }

    #[test]
    fn a_folder_of_text_files_becomes_notes() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        write(at, "Shopping.txt", "# not a heading in a text file\r\nmilk\r\n");
        write(at, "deep/er/x.md", "# Real title\n\nThe text.\n");
        write(at, "plain.markdown", "\u{feff}---\ntags: [a]\n---\nkept as it is\n");
        let wide: Vec<u8> = "\u{feff}wide text".encode_utf16().flat_map(u16::to_le_bytes).collect();
        write(at, "wide.txt", wide);
        // Left out.
        write(at, "blank.md", "  \n");
        write(at, "latin.txt", b"caf\xe9");
        write(at, ".obsidian/config.md", "not a note");
        write(at, "photo.png", "png");

        let plan = read_folder(at).unwrap();
        let mut notes: Vec<(String, String)> = plan.notes.iter().map(|n| (n.title.clone(), n.body.clone())).collect();
        notes.sort();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            notes,
            [
                pair("Real title", "The text."),
                pair("Shopping", "# not a heading in a text file\nmilk"),
                pair("plain", "---\ntags: [a]\n---\nkept as it is"),
                pair("wide", "wide text"),
            ]
        );
        let mut left: Vec<&str> = plan.skipped.iter().map(|s| s.name.as_str()).collect();
        left.sort();
        assert_eq!(left, ["blank.md", "latin.txt"]);
        assert!(plan.notes.iter().all(|n| n.created_at.is_some() && n.created_at <= n.updated_at));

        let (home, db) = open();
        assert_eq!(run(&db, home.path(), &plan).unwrap().added, 4);
        assert_eq!(db.search("milk").unwrap().len(), 1);
        assert_eq!(run(&db, home.path(), &plan).unwrap().already, 4);
    }

    #[test]
    fn an_export_made_to_reach_outside_itself_gets_nothing() {
        let outer = tempfile::tempdir().unwrap();
        write(outer.path(), "secrets.toml", "key");
        let export = outer.path().join("export");
        write(&export, "files/ok.txt", "fine");
        write(&export, "markdown/a.md", "x");
        write(&export, "items.json", r#"[{"id":"a","body":""},{"id":"../b","body":""},{"nonsense":1},5]"#);
        let entry = |id: &str, file: &str| json!({ "id": id, "item_id": "a", "name": id, "file": file });
        let full = outer.path().join("secrets.toml").display().to_string();
        let list = json!([
            entry("ok", "files/ok.txt"),
            entry("up", "files/../../secrets.toml"),
            entry("back", "files/..\\..\\secrets.toml"),
            entry("bare", "../secrets.toml"),
            entry("full", &full),
            entry("../id", "files/ok.txt"),
        ]);
        write(&export, "attachments.json", list.to_string());

        let plan = read_folder(&export).unwrap();
        assert_eq!(plan.notes.len(), 1);
        let (home, db) = open();
        let done = run(&db, home.path(), &plan).unwrap();
        assert_eq!((done.added, done.files), (1, 1));
        let names: Vec<String> = db.attachments_of("a").unwrap().into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["ok"]);
        assert_eq!(done.skipped_total, 3 + 5, "{:?}", done.skipped);
    }

    #[test]
    fn a_broken_export_says_so_and_adds_nothing() {
        let export = tempfile::tempdir().unwrap();
        write(export.path(), "items.json", "[{\"id\": ");
        std::fs::create_dir(export.path().join("markdown")).unwrap();
        let said = format!("{:#}", read_folder(export.path()).err().unwrap());
        assert!(said.contains("items.json"), "{said}");
    }
}
