//! After the app is updated: bring what changed in its default interface into the user's interface,
//! which the AI has been changing since it was copied out (CLAUDE.md, "Updating an interface the AI
//! has changed").
//!
//! It is a three-way merge, file by file. The base is the default this interface started from: the
//! stamp in `ui/` names it by fingerprint, and the history holds it untouched (the first version, a
//! reset, or the copy kept under [`DEFAULT_REFS`] by an earlier update). A file the interface still
//! has as it came takes the new default's version. One the AI changed too is merged with git's own
//! file merge when the two changes don't touch. Everything else is left as it is and described, with
//! the default's change, in [`NOTES_FILE`], for the AI to bring in when the user sends the request
//! the AI panel opens with. The whole update is one version, so one undo takes it back.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use git2::{DiffOptions, MergeFileInput, ObjectType, Oid, Patch, Repository, Sort, Tree, TreeWalkMode, TreeWalkResult};

use super::{signature, Snapshots, UNDONE_REFS};
use crate::paths::{fingerprint, DefaultUi, Stamp, DEFAULT_UI_STAMP};

/// Paths (with `/`) and contents.
type Files = BTreeMap<String, Vec<u8>>;

/// The untouched default of each release this interface was updated to, by fingerprint. It is the
/// base the next update starts from, and its being there says this update was made: one the user
/// undid (or left behind by restoring an older version) is not made again at the next start.
const DEFAULT_REFS: &str = "refs/defaults/";

/// Where what could not be brought in is described, for the AI.
pub const NOTES_FILE: &str = "UPDATE.md";

/// A change shown in [`NOTES_FILE`] is cut after this many bytes.
const MAX_SHOWN: usize = 40_000;

/// What an update did, file by file.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Updated {
    pub release: String,
    /// The interface still had these as they came, so they took the new default's version.
    pub replaced: Vec<String>,
    /// The AI had changed these too, and the default's change fitted in beside its changes.
    pub merged: Vec<String>,
    /// New in the default.
    pub added: Vec<String>,
    /// No longer in the default, unchanged here, and named by nothing that stays.
    pub removed: Vec<String>,
    /// Left as they were, and described in [`NOTES_FILE`].
    pub left: Vec<String>,
    /// The default this interface started from is not in its history, so nothing could be brought in.
    pub no_base: bool,
}

impl Updated {
    /// What the AI panel is opened with when something was left for the AI (not sent: the user reads
    /// it first, as with UI, Tidy Up).
    pub fn prompt(&self) -> Option<String> {
        if self.left.is_empty() {
            return None;
        }
        Some(format!(
            "The app was updated to {}, and its own default interface changed in files that this interface has \
changed as well ({}), so those changes were not brought in by themselves. Read {NOTES_FILE}, bring each change into \
this interface where it fits without undoing anything this interface does now, then delete {NOTES_FILE}.",
            self.release,
            some_of(&self.left, 4)
        ))
    }

    fn message(&self) -> String {
        let release = &self.release;
        let changed = [&self.replaced, &self.merged, &self.added, &self.removed].iter().any(|l| !l.is_empty());
        let title = if self.no_base {
            format!("Follows the {release} default interface from now on (what changed in it could not be worked out)")
        } else if !self.left.is_empty() {
            format!("Brought in the {release} default interface, {} file(s) left for your AI", self.left.len())
        } else if changed {
            format!("Brought in the {release} default interface")
        } else {
            format!("Follows the {release} default interface from now on")
        };
        let mut body = String::new();
        for (label, files) in [
            ("Took the new version", &self.replaced),
            ("Merged with this interface's changes", &self.merged),
            ("Added", &self.added),
            ("Removed", &self.removed),
            ("Left for your AI, described in UPDATE.md", &self.left),
        ] {
            if !files.is_empty() {
                body.push_str(&format!("- {label}: {}\n", files.join(", ")));
            }
        }
        format!("[update] {title}\n\n{body}")
    }
}

/// "a, b, c and 2 more".
fn some_of(names: &[String], at_most: usize) -> String {
    let shown = names.iter().take(at_most).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(at_most) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

impl Snapshots {
    /// Bring the changes `new` made to the default this interface started from into it, as one
    /// version (for the start after the app was updated). `None` when there is nothing to do: the
    /// interface already follows `new`, an update to it was made before (and perhaps undone, which
    /// stands), or `new` is of an older release than the interface's (an older copy of the app).
    pub fn update_default(&self, new: &DefaultUi) -> Result<Option<Updated>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let stamp_was = std::fs::read(self.ui_dir.join(DEFAULT_UI_STAMP)).ok();
        let stamp = stamp_was.as_deref().and_then(Stamp::parse);
        if stamp.as_ref().is_some_and(|s| s.files == new.fingerprint) {
            return Ok(None);
        }
        let repo = self.repo()?;
        let made = format!("{DEFAULT_REFS}{}", new.fingerprint);
        if repo.find_reference(&made).is_ok() {
            return Ok(None);
        }
        if stamp.as_ref().is_some_and(|s| is_older(&new.release, &s.release)) {
            return Ok(None);
        }

        // Edits made while the app was closed are a version of their own, so this one is only the update.
        self.commit_locked("[auto] snapshot before update")?;
        let head = repo.head()?.peel_to_commit()?;
        let ours = files_of(&repo, &head.tree()?)?;
        let base = match &stamp {
            Some(stamp) => find_default(&repo, &stamp.files)?,
            None => find_unstamped_default(&repo, &head)?,
        };
        let theirs: Files = new.files.iter().cloned().collect();
        let mut plan = match &base {
            Some(base) => plan(base, &ours, &theirs),
            None => Plan::default(),
        };
        plan.done.release = new.release.clone();
        plan.done.no_base = base.is_none();
        if !plan.left.is_empty() {
            // An earlier update's notes that the AI has not finished with stay, below these.
            let mut text = notes(&new.release, &plan.left).into_bytes();
            if let Some(earlier) = ours.get(NOTES_FILE) {
                text.extend_from_slice(b"\n");
                text.extend_from_slice(earlier);
            }
            plan.writes.insert(NOTES_FILE.to_string(), Some(text));
        }
        plan.writes.insert(DEFAULT_UI_STAMP.to_string(), Some(new.stamp().into_bytes()));

        // The new default, untouched, for the next update to start from. Only an object until the
        // update is in: the reference to it, which says the update was made, comes last.
        let mut untouched = theirs;
        untouched.insert(DEFAULT_UI_STAMP.to_string(), new.stamp().into_bytes());
        let tree = repo.find_tree(write_tree(&repo, &untouched)?)?;
        let sig = signature()?;
        let kept = repo.commit(None, &sig, &sig, &format!("Default interface {}", new.release), &tree, &[])?;

        let done = plan.done;
        let message = done.message();
        if let Err(e) = self.write_out(&plan.writes).and_then(|()| self.commit_locked(&message)) {
            self.put_back(&plan.writes, &ours, stamp_was.as_deref());
            return Err(e);
        }
        if let Err(e) = repo.reference(&made, kept, true, "default interface") {
            tracing::warn!("could not record the update to the default interface: {e}");
        }
        Ok(Some(done))
    }

    fn write_out(&self, writes: &BTreeMap<String, Option<Vec<u8>>>) -> Result<()> {
        for (path, content) in writes {
            let target = self.ui_dir.join(path);
            match content {
                Some(content) => {
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&target, content).with_context(|| format!("writing {path}"))?;
                }
                None => {
                    std::fs::remove_file(&target).with_context(|| format!("removing {path}"))?;
                    remove_empty_parents(&self.ui_dir, &target);
                }
            }
        }
        Ok(())
    }

    /// After a write or the commit failed: every file this update touched, as it was.
    fn put_back(&self, writes: &BTreeMap<String, Option<Vec<u8>>>, ours: &Files, stamp: Option<&[u8]>) {
        for path in writes.keys() {
            let target = self.ui_dir.join(path);
            let was = if path == DEFAULT_UI_STAMP { stamp } else { ours.get(path).map(Vec::as_slice) };
            let _ = match was {
                Some(content) => target.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&target, content)),
                None => std::fs::remove_file(&target).or(Ok(())),
            };
        }
    }
}

/// The folders between `file` and `root` that are left empty.
fn remove_empty_parents(root: &Path, file: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir.filter(|d| *d != root && d.starts_with(root)) {
        if std::fs::remove_dir(d).is_err() {
            break; // not empty
        }
        dir = d.parent();
    }
}

/// Whether release `a` is older than `b` (numbers only; anything else is not older).
fn is_older(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.split(['-', '+']).next()?.split('.').map(|n| n.parse().ok()).collect() };
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a < b)
}

/// Every ordinary file of `tree` but the stamp.
fn files_of(repo: &Repository, tree: &Tree<'_>) -> Result<Files> {
    let mut found = Vec::new();
    tree.walk(TreeWalkMode::PreOrder, |dir, entry| {
        let plain = matches!(entry.filemode(), 0o100644 | 0o100755);
        if let (Some(ObjectType::Blob), true, Ok(name)) = (entry.kind(), plain, entry.name()) {
            found.push((format!("{dir}{name}"), entry.id()));
        }
        TreeWalkResult::Ok
    })?;
    let mut files = Files::new();
    for (path, id) in found {
        if path != DEFAULT_UI_STAMP {
            files.insert(path, repo.find_blob(id)?.content().to_vec());
        }
    }
    Ok(files)
}

fn fingerprint_of(files: &Files) -> String {
    fingerprint(files.iter().map(|(path, text)| (path.clone(), text.as_slice())).collect())
}

/// The default whose fingerprint is `wanted`, as the history holds it untouched: kept by an earlier
/// update, or found among the versions (a first one, a reset, a restore of either). A version only
/// counts if its files are exactly that default, so one the AI changed is never taken for it.
fn find_default(repo: &Repository, wanted: &str) -> Result<Option<Files>> {
    if let Ok(tree) = repo.find_reference(&format!("{DEFAULT_REFS}{wanted}")).and_then(|r| r.peel_to_tree()) {
        return Ok(Some(files_of(repo, &tree)?));
    }
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::REVERSE)?; // oldest first: a default comes before what was made from it
    walk.push_head()?;
    walk.push_glob(&format!("{UNDONE_REFS}*"))?;
    let mut says: HashMap<Oid, bool> = HashMap::new(); // stamp blob: whether it names `wanted`
    let mut tried: HashSet<Oid> = HashSet::new(); // trees already looked at
    for oid in walk {
        let tree = repo.find_commit(oid?)?.tree()?;
        let Ok(entry) = tree.get_path(Path::new(DEFAULT_UI_STAMP)) else { continue };
        let names = *says.entry(entry.id()).or_insert_with(|| {
            repo.find_blob(entry.id()).ok().and_then(|b| Stamp::parse(b.content())).is_some_and(|s| s.files == wanted)
        });
        if names && tried.insert(tree.id()) {
            let files = files_of(repo, &tree)?;
            if fingerprint_of(&files) == wanted {
                return Ok(Some(files));
            }
        }
    }
    Ok(None)
}

/// For an interface from before the stamp (a build earlier than 0.1.0): the newest first version or
/// reset it comes from. Not checked against anything, so it may be off; a wrong base makes the merge
/// keep more of this interface, not less.
fn find_unstamped_default(repo: &Repository, head: &git2::Commit<'_>) -> Result<Option<Files>> {
    let mut commit = head.clone();
    loop {
        let summary = commit.summary().ok().flatten().unwrap_or("");
        let first = commit.parent_count() == 0 && summary == "Initial baseline UI";
        if first || summary.starts_with("[reset]") {
            let tree = commit.tree()?;
            if tree.get_path(Path::new(DEFAULT_UI_STAMP)).is_err() {
                return Ok(Some(files_of(repo, &tree)?));
            }
        }
        match commit.parent(0) {
            Ok(parent) => commit = parent,
            Err(_) => return Ok(None),
        }
    }
}

/// Write `files` into the repository as a tree, folders and all.
fn write_tree(repo: &Repository, files: &Files) -> Result<Oid> {
    fn level(repo: &Repository, entries: &[(&str, &[u8])]) -> Result<Oid> {
        let mut builder = repo.treebuilder(None)?;
        let mut folders: BTreeMap<&str, Vec<(&str, &[u8])>> = BTreeMap::new();
        for &(path, content) in entries {
            match path.split_once('/') {
                Some((folder, rest)) => folders.entry(folder).or_default().push((rest, content)),
                None => {
                    builder.insert(path, repo.blob(content)?, 0o100644)?;
                }
            }
        }
        for (folder, inside) in folders {
            builder.insert(folder, level(repo, &inside)?, 0o040000)?;
        }
        Ok(builder.write()?)
    }
    let entries: Vec<(&str, &[u8])> = files.iter().map(|(path, text)| (path.as_str(), text.as_slice())).collect();
    level(repo, &entries)
}

/// Why a file was left for the AI.
#[derive(Debug)]
enum Why {
    /// The AI changed it too, and the two changes touch.
    Changed,
    /// The interface no longer has it, and the default changed it.
    Gone,
    /// The default added it, and the interface has a different file of that name.
    Taken,
    /// The default removed it, and the interface changed it or still names it (in these files).
    Dropped(Vec<String>),
}

struct Left {
    path: String,
    why: Why,
    base: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
}

#[derive(Default)]
struct Plan {
    /// What to write (`None`: remove), by path.
    writes: BTreeMap<String, Option<Vec<u8>>>,
    left: Vec<Left>,
    done: Updated,
}

fn plan(base: &Files, ours: &Files, new: &Files) -> Plan {
    let mut plan = Plan::default();
    let mut dropping = Vec::new();
    let paths: BTreeSet<&String> = base.keys().chain(new.keys()).collect();
    for path in paths {
        let (b, o, t) = (base.get(path), ours.get(path), new.get(path));
        if same(b, t) || same(o, t) {
            continue; // the default didn't change it, or this interface has the change already
        }
        if same(o, b) {
            match t {
                Some(t) => {
                    plan.writes.insert(path.clone(), Some(styled(t, o.or(b))));
                    let list = if o.is_some() { &mut plan.done.replaced } else { &mut plan.done.added };
                    list.push(path.clone());
                }
                None => dropping.push(path.clone()),
            }
            continue;
        }
        let why = match (b, o, t) {
            (Some(b), Some(o), Some(t)) => match merge(path, b, o, t) {
                Some(merged) => {
                    plan.writes.insert(path.clone(), Some(styled(&merged, Some(o))));
                    plan.done.merged.push(path.clone());
                    continue;
                }
                None => Why::Changed,
            },
            (_, None, _) => Why::Gone,
            (None, Some(_), _) => Why::Taken,
            (Some(_), Some(_), None) => Why::Dropped(Vec::new()),
        };
        plan.left.push(Left { path: path.clone(), why, base: b.cloned(), new: t.cloned() });
    }

    // A file the default no longer has goes only if nothing that stays names it.
    let mut after: Files = ours
        .iter()
        .filter(|(path, _)| path.as_str() != NOTES_FILE && !dropping.contains(path))
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    for (path, content) in &plan.writes {
        match content {
            Some(text) => after.insert(path.clone(), text.clone()),
            None => after.remove(path),
        };
    }
    for path in dropping {
        let named_in = named_in(&path, &after);
        if named_in.is_empty() {
            plan.writes.insert(path.clone(), None);
            plan.done.removed.push(path);
        } else {
            let base = base.get(&path).cloned();
            plan.left.push(Left { path, why: Why::Dropped(named_in), base, new: None });
        }
    }
    plan.left.sort_by(|a, b| a.path.cmp(&b.path));
    plan.done.left = plan.left.iter().map(|l| l.path.clone()).collect();
    plan
}

/// The files of `files` whose text has `path`'s file name in it.
fn named_in(path: &str, files: &Files) -> Vec<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    files
        .iter()
        .filter(|(other, text)| other.as_str() != path && std::str::from_utf8(text).is_ok_and(|t| t.contains(name)))
        .map(|(other, _)| other.clone())
        .collect()
}

/// The text with CRLF as LF.
fn lf(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (i, &byte) in text.iter().enumerate() {
        if !(byte == b'\r' && text.get(i + 1) == Some(&b'\n')) {
            out.push(byte);
        }
    }
    out
}

/// Equal but for line endings (two missing files are equal too).
fn same(a: Option<&Vec<u8>>, b: Option<&Vec<u8>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b || lf(a) == lf(b),
        _ => false,
    }
}

/// `text` with the line endings of `like` (CRLF if it has any), so an update doesn't change every
/// line of a file. Without `like`, or for what isn't text, as it is.
fn styled(text: &[u8], like: Option<&Vec<u8>>) -> Vec<u8> {
    let Some(like) = like else { return text.to_vec() };
    if std::str::from_utf8(text).is_err() {
        return text.to_vec();
    }
    let text = lf(text);
    if !like.windows(2).any(|pair| pair == b"\r\n") {
        return text;
    }
    let mut out = Vec::with_capacity(text.len() + text.len() / 20);
    for byte in text {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

/// Git's three-way merge of one file, line endings aside. `None` when the changes touch (or a
/// version isn't text).
fn merge(path: &str, base: &[u8], ours: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    if [base, ours, theirs].iter().any(|text| std::str::from_utf8(text).is_err()) {
        return None;
    }
    fn input<'a>(path: &str, text: &'a [u8]) -> MergeFileInput<'a> {
        let mut input = MergeFileInput::new();
        input.content(text).path(path);
        input
    }
    let (base, ours, theirs) = (lf(base), lf(ours), lf(theirs));
    let (base, ours, theirs) = (input(path, &base), input(path, &ours), input(path, &theirs));
    let result = git2::merge_file(&base, &ours, &theirs, None).ok()?;
    result.is_automergeable().then(|| result.content().to_vec())
}

/// What the default changed in `path`, as a unified diff.
fn diff(path: &str, base: &[u8], new: &[u8]) -> String {
    let (base, new) = (lf(base), lf(new));
    let mut options = DiffOptions::new();
    options.context_lines(3);
    let patch = Patch::from_buffers(&base, Some(Path::new(path)), &new, Some(Path::new(path)), Some(&mut options));
    match patch.and_then(|mut p| p.to_buf()) {
        Ok(buf) => String::from_utf8_lossy(&buf).into_owned(),
        Err(_) => "(The change could not be shown.)\n".to_string(),
    }
}

/// `text` in a Markdown code block whose fence no line of it can close.
fn fenced(language: &str, text: &str) -> String {
    let mut text = text.to_string();
    if text.len() > MAX_SHOWN {
        let mut cut = MAX_SHOWN;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n(The rest is left out: it is too long to show here.)");
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{text}{fence}\n")
}

/// The text of [`NOTES_FILE`] for what this update left.
fn notes(release: &str, left: &[Left]) -> String {
    let mut out = format!(
        "# Changes from the update to {release}\n\n\
The app wrote this file when it was updated. Its own default interface changed in this release. Where this \
interface still had a file as it came, the change is already in. The files below had been changed here as well, so \
their changes were left for you. For each one, bring the change into this interface where it fits, without undoing \
anything this interface does now. Most are fixes; if one no longer applies here, skip it. When you are done, delete \
this file.\n"
    );
    let text = |bytes: &Option<Vec<u8>>| bytes.as_deref().map(String::from_utf8_lossy).unwrap_or_default().into_owned();
    for l in left {
        out.push_str(&format!("\n## {}\n\n", l.path));
        let change = || {
            let (base, new) = (l.base.as_deref().unwrap_or(b""), l.new.as_deref().unwrap_or(b""));
            fenced("diff", &diff(&l.path, base, new))
        };
        match &l.why {
            Why::Changed => {
                out.push_str("This interface has changed this file too. The default changed it like this (lines starting with - were taken out, lines starting with + were put in):\n\n");
                out.push_str(&change());
            }
            Why::Gone => {
                out.push_str("This interface no longer has this file. If what it did is in another file now, bring the change in there; if this interface dropped it on purpose, skip it. The default changed it like this:\n\n");
                out.push_str(&change());
            }
            Why::Taken => {
                out.push_str("The default has a new file with this name, and this interface already has a different one. Bring in what the new file adds if this interface needs it, under another name if that helps. The new file:\n\n");
                let language = l.path.rsplit_once('.').map_or("", |(_, ext)| ext);
                out.push_str(&fenced(language, &text(&l.new)));
            }
            Why::Dropped(named_in) if named_in.is_empty() => {
                out.push_str("The default no longer has this file, and this interface has changed it. Delete it if nothing here needs it any more.\n");
            }
            Why::Dropped(named_in) => {
                out.push_str(&format!(
                    "The default no longer has this file, but this interface still names it (in {}). Delete it if nothing here needs it any more.\n",
                    named_in.join(", ")
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default(release: &str, files: &[(&str, &str)]) -> DefaultUi {
        DefaultUi::new(release, files.iter().map(|&(path, text)| (path.to_string(), text.as_bytes().to_vec())).collect())
    }

    /// A UI folder written out from `default` and stamped, as the app does at first run, with its history.
    fn installed(default: &DefaultUi) -> (tempfile::TempDir, Snapshots) {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in &default.files {
            write(dir.path(), path, std::str::from_utf8(text).unwrap());
        }
        std::fs::write(dir.path().join(DEFAULT_UI_STAMP), default.stamp()).unwrap();
        let s = Snapshots::open_or_init(dir.path()).unwrap();
        (dir, s)
    }

    fn write(dir: &Path, path: &str, text: &str) {
        let target = dir.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    }

    fn read(dir: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(path)).ok()
    }

    /// The AI changes a file (as one version, as the app's tools make it).
    fn ai_writes(s: &Snapshots, path: &str, text: &str) {
        write(s.ui_dir(), path, text);
        s.commit_all("[agent] a change").unwrap().unwrap();
    }

    fn summaries(s: &Snapshots) -> Vec<String> {
        s.history(50).unwrap().into_iter().map(|c| c.summary).collect()
    }

    #[test]
    fn an_interface_nobody_changed_takes_the_new_default_whole_as_one_version() {
        let old = default("0.1.0", &[("index.html", "<old>\n"), ("core/a.js", "same\n"), ("core/gone.js", "bye\n")]);
        let new = default("0.2.0", &[("index.html", "<new>\n"), ("core/a.js", "same\n"), ("core/new.js", "hi\n")]);
        let (d, s) = installed(&old);

        let done = s.update_default(&new).unwrap().unwrap();
        assert_eq!(done.replaced, ["index.html"]);
        assert_eq!(done.added, ["core/new.js"]);
        assert_eq!(done.removed, ["core/gone.js"]);
        assert!(done.merged.is_empty() && done.left.is_empty() && !done.no_base);
        assert_eq!(done.prompt(), None);
        assert_eq!(read(d.path(), "index.html").unwrap(), "<new>\n");
        assert_eq!(read(d.path(), "core/new.js").unwrap(), "hi\n");
        assert!(!d.path().join("core/gone.js").exists());
        assert!(!d.path().join(NOTES_FILE).exists());
        assert_eq!(read(d.path(), DEFAULT_UI_STAMP).unwrap(), new.stamp());
        assert!(!s.is_dirty().unwrap());
        // One version, and no snapshot before it when nothing was waiting to be saved.
        assert_eq!(summaries(&s), ["[update] Brought in the 0.2.0 default interface", "Initial baseline UI"]);

        // Made once: at the next start there is nothing to do.
        assert_eq!(s.update_default(&new).unwrap(), None);
        // Undone, it stays undone: the next start does not make it again.
        s.revert(1).unwrap();
        assert_eq!(read(d.path(), "index.html").unwrap(), "<old>\n");
        assert_eq!(s.update_default(&new).unwrap(), None);
        assert_eq!(read(d.path(), "index.html").unwrap(), "<old>\n");
    }

    #[test]
    fn changes_that_dont_touch_the_ais_are_merged_and_the_rest_is_left_for_the_ai() {
        let lines = "line1\nline2\nline3\nline4\nline5\nline6\nline7\nline8\n";
        let old = default("0.1.0", &[("index.html", lines), ("core/x.js", "a\nb\nc\n")]);
        let (d, s) = installed(&old);
        ai_writes(&s, "index.html", &lines.replace("line1", "LINE1 by AI"));
        ai_writes(&s, "core/x.js", "a\nB by AI\nc\n");

        let new = default("0.2.0", &[("index.html", &lines.replace("line8", "line8 fixed")), ("core/x.js", "a\nb fixed\nc\n")]);
        let done = s.update_default(&new).unwrap().unwrap();
        assert_eq!(done.merged, ["index.html"]);
        assert_eq!(done.left, ["core/x.js"]);
        let index = read(d.path(), "index.html").unwrap();
        assert!(index.contains("LINE1 by AI") && index.contains("line8 fixed"), "{index}");
        assert_eq!(read(d.path(), "core/x.js").unwrap(), "a\nB by AI\nc\n", "what clashes is left as it is");

        let notes = read(d.path(), NOTES_FILE).unwrap();
        assert!(notes.starts_with("# Changes from the update to 0.2.0"));
        assert!(notes.contains("## core/x.js") && notes.contains("\n-b\n") && notes.contains("\n+b fixed\n"), "{notes}");
        assert!(!notes.contains("## index.html"));
        let prompt = done.prompt().unwrap();
        assert!(prompt.contains("updated to 0.2.0") && prompt.contains("(core/x.js)") && prompt.contains(NOTES_FILE));
        assert_eq!(summaries(&s)[0], "[update] Brought in the 0.2.0 default interface, 1 file(s) left for your AI");

        // The next update starts from 0.2.0's default (kept by this one), and the notes not yet dealt
        // with stay, below the new ones.
        let newer = default("0.3.0", &[("index.html", &lines.replace("line1", "line1 v3").replace("line8", "line8 fixed")), ("core/x.js", "a\nb fixed\nc\n")]);
        let done = s.update_default(&newer).unwrap().unwrap();
        assert_eq!(done.left, ["index.html"], "the AI changed line 1 too");
        assert!(done.merged.is_empty() && done.replaced.is_empty());
        let notes = read(d.path(), NOTES_FILE).unwrap();
        let (now, earlier) = (notes.find("update to 0.3.0").unwrap(), notes.find("update to 0.2.0").unwrap());
        assert!(now < earlier && notes.contains("+line1 v3") && notes.contains("## core/x.js"));
    }

    #[test]
    fn line_endings_are_not_changes_and_each_file_keeps_its_own() {
        // The default was checked out with CRLF where this copy of the app was built, and with LF where
        // the new one was.
        let old = default("0.1.0", &[("a.js", "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n"), ("b.css", "x\r\ny\r\n")]);
        let (d, s) = installed(&old);
        ai_writes(&s, "a.js", "1 by AI\r\n2\r\n3\r\n4\r\n5\r\n6\r\n");
        let new = default("0.2.0", &[("a.js", "1\n2\n3\n4\n5\n6 fixed\n"), ("b.css", "x\ny fixed\n")]);

        let done = s.update_default(&new).unwrap().unwrap();
        assert_eq!((done.merged, done.replaced), (vec!["a.js".to_string()], vec!["b.css".to_string()]));
        assert_eq!(read(d.path(), "a.js").unwrap(), "1 by AI\r\n2\r\n3\r\n4\r\n5\r\n6 fixed\r\n");
        assert_eq!(read(d.path(), "b.css").unwrap(), "x\r\ny fixed\r\n");

        // A default that differs only in line endings is the same default.
        let (d, s) = installed(&old);
        let crlf_as_lf = default("0.2.0", &[("a.js", "1\n2\n3\n4\n5\n6\n"), ("b.css", "x\ny\n")]);
        assert_eq!(s.update_default(&crlf_as_lf).unwrap(), None);
        assert_eq!(read(d.path(), "b.css").unwrap(), "x\r\ny\r\n");
    }

    #[test]
    fn a_change_the_interface_already_has_is_left_alone() {
        // A fix copied in by hand, or made by the AI, before the update that brings it.
        let (d, s) = installed(&default("0.1.0", &[("a.js", "1\n")]));
        ai_writes(&s, "a.js", "1 fixed\r\n");
        let done = s.update_default(&default("0.2.0", &[("a.js", "1 fixed\n")])).unwrap().unwrap();
        assert_eq!(done, Updated { release: "0.2.0".into(), ..Default::default() });
        assert_eq!(read(d.path(), "a.js").unwrap(), "1 fixed\r\n");
        assert_eq!(summaries(&s)[0], "[update] Follows the 0.2.0 default interface from now on");
    }

    #[test]
    fn files_the_interface_removed_renamed_or_still_uses_are_left_for_the_ai() {
        let old = default(
            "0.1.0",
            &[
                ("index.html", "<script src=core/old.js>\n<script src=core/old2.js>\n"),
                ("core/old.js", "o\n"),
                ("core/old2.js", "p\n"),
                ("features/f/f.js", "1\n2\n"),
            ],
        );
        let (d, s) = installed(&old);
        std::fs::remove_file(d.path().join("features/f/f.js")).unwrap();
        ai_writes(&s, "features/mine.js", "// uses core/old.js\n");
        ai_writes(&s, "core/new.js", "the AI's own\n");
        let new = default("0.2.0", &[("index.html", "\n"), ("features/f/f.js", "1\n2 fixed\n"), ("core/new.js", "the default's\n")]);

        let done = s.update_default(&new).unwrap().unwrap();
        assert_eq!(done.replaced, ["index.html"]);
        assert_eq!(done.removed, ["core/old2.js"], "nothing names it once index.html has changed");
        assert_eq!(done.left, ["core/new.js", "core/old.js", "features/f/f.js"]);
        assert_eq!(read(d.path(), "core/old.js").unwrap(), "o\n");
        assert_eq!(read(d.path(), "core/new.js").unwrap(), "the AI's own\n");
        assert!(!d.path().join("features/f/f.js").exists(), "what the AI removed is not brought back");
        let notes = read(d.path(), NOTES_FILE).unwrap();
        assert!(notes.contains("still names it (in features/mine.js)"), "{notes}");
        assert!(notes.contains("no longer has this file. If what it did") && notes.contains("+2 fixed"));
        assert!(notes.contains("already has a different one") && notes.contains("```js\nthe default's\n```"));
    }

    #[test]
    fn edits_made_while_the_app_was_closed_are_a_version_of_their_own() {
        let old = default("0.1.0", &[("a.css", "a\n"), ("b.css", "b\n")]);
        let (d, s) = installed(&old);
        write(d.path(), "a.css", "edited by hand\n");
        let done = s.update_default(&default("0.2.0", &[("a.css", "a2\n"), ("b.css", "b2\n")])).unwrap().unwrap();
        assert_eq!((done.replaced, done.left), (vec!["b.css".to_string()], vec!["a.css".to_string()]));
        assert_eq!(read(d.path(), "a.css").unwrap(), "edited by hand\n");
        let all = summaries(&s);
        assert_eq!(all[1], "[auto] snapshot before update");
        assert!(all[0].starts_with("[update]"));
    }

    #[test]
    fn an_older_app_leaves_a_newer_interface_alone() {
        let newer = default("0.2.0", &[("a.css", "new\n")]);
        let (d, s) = installed(&newer);
        assert_eq!(s.update_default(&default("0.1.0", &[("a.css", "old\n")])).unwrap(), None);
        assert_eq!(read(d.path(), "a.css").unwrap(), "new\n");
        assert_eq!(summaries(&s).len(), 1);
        // Two builds of one release are not older than each other.
        assert!(s.update_default(&default("0.2.0", &[("a.css", "dev\n")])).unwrap().is_some());
        assert!(is_older("0.1.9", "0.2.0") && is_older("0.9.0", "0.10.0") && !is_older("1.0.0", "0.9.9"));
        assert!(!is_older("0.2.0-dev", "0.2.0") && !is_older("x", "0.2.0"));
    }

    #[test]
    fn an_interface_from_before_the_stamp_starts_from_its_first_version() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.css", "a\n");
        write(dir.path(), "b.css", "b\n");
        let s = Snapshots::open_or_init(dir.path()).unwrap();
        ai_writes(&s, "b.css", "b by AI\n");
        let new = default("0.2.0", &[("a.css", "a2\n"), ("b.css", "b2\n")]);
        let done = s.update_default(&new).unwrap().unwrap();
        assert_eq!((done.replaced, done.left), (vec!["a.css".to_string()], vec!["b.css".to_string()]));
        assert_eq!(read(dir.path(), DEFAULT_UI_STAMP).unwrap(), new.stamp());
    }

    #[test]
    fn without_its_default_in_the_history_nothing_is_brought_in() {
        // The stamp names a default whose files no version holds (a history made again by hand, say).
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.css", "mine\n");
        std::fs::write(dir.path().join(DEFAULT_UI_STAMP), default("0.1.0", &[("a.css", "a\n")]).stamp()).unwrap();
        let s = Snapshots::open_or_init(dir.path()).unwrap();
        let new = default("0.2.0", &[("a.css", "a2\n")]);
        let done = s.update_default(&new).unwrap().unwrap();
        assert!(done.no_base && done.replaced.is_empty() && done.left.is_empty());
        assert_eq!(read(dir.path(), "a.css").unwrap(), "mine\n");
        assert_eq!(read(dir.path(), DEFAULT_UI_STAMP).unwrap(), new.stamp());
        assert!(summaries(&s)[0].contains("could not be worked out"));

        // From here on it follows 0.2.0's default, kept by the update, so the next one can merge.
        let done = s.update_default(&default("0.3.0", &[("a.css", "a3\n")])).unwrap().unwrap();
        assert!(!done.no_base);
        assert_eq!(done.left, ["a.css"]);
    }

    #[test]
    fn a_default_is_found_among_the_versions_only_if_it_is_exactly_that_default() {
        // The first version is the default; later ones carry the same stamp but are the AI's.
        let old = default("0.1.0", &[("a.css", "a\n")]);
        let (_d, s) = installed(&old);
        ai_writes(&s, "a.css", "a by AI\n");
        let repo = s.repo().unwrap();
        let found = find_default(&repo, &old.fingerprint).unwrap().unwrap();
        assert_eq!(found.get("a.css").unwrap(), b"a\n");
        assert_eq!(find_default(&repo, &"0".repeat(64)).unwrap(), None);
    }

    #[test]
    fn a_change_is_shown_in_a_fence_it_cannot_close() {
        let text = fenced("md", "a\n```\nb\n");
        assert!(text.starts_with("````md\n") && text.ends_with("\n````\n"));
        let long = fenced("diff", &"x".repeat(MAX_SHOWN + 10));
        assert!(long.contains("too long to show") && long.len() < MAX_SHOWN + 200);
        assert_eq!(some_of(&["a".into(), "b".into(), "c".into()], 2), "a, b and 1 more");
    }
}
