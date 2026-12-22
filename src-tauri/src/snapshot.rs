//! Git snapshots of the mutable UI folder (libgit2 via `git2`).
//!
//! Every UI change becomes a commit, so any state can be restored.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, bail, Context, Result};
use git2::{IndexAddOption, Oid, Repository, ResetType, Signature, Sort};
use serde::Serialize;

use crate::paths::{self, ERRORS_LOG};

mod pack;
mod update;
pub use pack::{start_housekeeping, Packed};
pub use update::Updated;

pub struct Snapshots {
    ui_dir: PathBuf,
    lock: Mutex<()>,
    /// The newest version, remembered by [`Snapshots::newest`].
    newest: Mutex<Newest>,
}

#[derive(Default)]
struct Newest {
    /// Counts the changes made to the history, so an answer worked out before one is not kept after it.
    generation: u64,
    /// `Some` once known (the inner `None` is a history with no version in it).
    known: Option<Option<CommitInfo>>,
}

/// Held while a method that moves the history's head runs: when it ends, however it ends, the
/// remembered newest version is forgotten.
struct Moved<'a>(&'a Snapshots);

impl Drop for Moved<'_> {
    fn drop(&mut self) {
        let mut n = self.0.newest.lock().unwrap_or_else(|e| e.into_inner());
        n.generation += 1;
        n.known = None;
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CommitInfo {
    pub id: String,
    pub short_id: String,
    pub summary: String,
    pub time: String,
}

/// A version as the "All changes" screen lists it.
#[derive(Debug, Clone, Serialize)]
pub struct ListedVersion {
    #[serde(flatten)]
    pub info: CommitInfo,
    /// The one in use.
    pub current: bool,
    /// Taken away by an undo: not part of how the current one came to be.
    pub undone: bool,
}

/// Where what an undo took away stays reachable, so that it can be listed and restored.
const UNDONE_REFS: &str = "refs/undone/";

/// Agent writes within this many seconds of each other (same session) are
/// grouped into one commit.
pub const BURST_WINDOW_SECS: i64 = 90;
const SESSION_TRAILER: &str = "Agent-Session: ";

fn one_line(s: &str, fallback: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(fallback);
    let mut out: String = line.chars().take(90).collect();
    if line.chars().count() > 90 {
        out.push('…');
    }
    out
}

/// The "- item" lines of an agent commit body.
fn bullets(msg: &str) -> Vec<String> {
    msg.lines()
        .skip(1)
        .filter_map(|l| l.strip_prefix("- "))
        .map(str::to_string)
        .collect()
}

fn agent_message(items: &[String], trailer: &str) -> String {
    let title = match items.len() {
        0 => "UI change".to_string(),
        1 => items[0].clone(),
        n => format!("{} (+{} more)", items[n - 1], n - 1),
    };
    let body: String = items.iter().map(|i| format!("- {i}\n")).collect();
    format!("[agent] {title}\n\n{body}\n{trailer}\n")
}

fn summary_of(c: &git2::Commit<'_>) -> String {
    c.summary().ok().flatten().unwrap_or("").to_string()
}

fn info_of(c: &git2::Commit<'_>) -> CommitInfo {
    let id = c.id().to_string();
    CommitInfo {
        short_id: id[..8].to_string(),
        id,
        summary: summary_of(c),
        time: chrono::DateTime::from_timestamp(c.time().seconds(), 0)
            .map(|t| t.to_rfc3339())
            .unwrap_or_default(),
    }
}

/// What is never part of a version: the app's error log, and the folder where Claude Code, which
/// runs in the UI folder, keeps what it remembers about it (an "Always allow" given in the AI panel).
fn keep_out_of_versions(ui_dir: &Path) -> Result<()> {
    let info = ui_dir.join(".git").join("info");
    std::fs::create_dir_all(&info)?;
    let file = info.join("exclude");
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    let missing: Vec<&str> = [ERRORS_LOG, ".claude/"]
        .into_iter()
        .filter(|&wanted| !text.lines().any(|line| line.trim() == wanted))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in missing {
        text.push_str(line);
        text.push('\n');
    }
    std::fs::write(file, text)?;
    Ok(())
}

/// Remove the `*.lock` files in `dir`, and with `deeper` in the folders under it (no branch or
/// other reference can have such a name, so each one is a lock).
fn remove_locks(dir: &Path, deeper: bool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            if deeper {
                remove_locks(&path, true);
            }
        } else if path.extension().is_some_and(|e| e == "lock") {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::warn!("removed a leftover lock: {}", path.display()),
                Err(e) => tracing::warn!("could not remove {}: {e}", path.display()),
            }
        }
    }
}

fn signature() -> Result<Signature<'static>> {
    Ok(Signature::now("Malleable Notes", "ui@malleable-notes.local")?)
}

/// What a history that is being replaced is called while it waits to be deleted. It sits next to the
/// UI folder, not in it, so nothing that watches or lists the UI sees it.
const FORGOTTEN: &str = ".forgotten-ui-history-";

/// Delete the histories set aside by [`Snapshots::reset_and_forget_history`] that are still there:
/// one whose files were open somewhere when it was meant to go, or one left by a crash.
fn sweep_forgotten(ui_dir: &Path) -> std::io::Result<()> {
    let Some(home) = ui_dir.parent() else { return Ok(()) };
    let mut failed = None;
    for entry in std::fs::read_dir(home)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(FORGOTTEN) {
            failed = failed.or(crate::attachments::remove_tree(&entry.path()).err());
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Remove the folders that have nothing in them (a folder is not part of a version, but it is a
/// leftover of the interface that was).
fn prune_empty_dirs(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            prune_empty_dirs(&entry.path());
            let _ = std::fs::remove_dir(entry.path()); // only if nothing is left in it
        }
    }
}

impl Snapshots {
    /// Open the repository in `ui_dir`, creating it (with an initial commit of
    /// the current contents) when missing.
    ///
    /// For startup only: it takes away any lock on the repository. A crash or a power cut can leave
    /// one, and while it is there no version can be saved or gone back to. Nothing of the app's is
    /// writing at that point (a second copy of the app never gets this far).
    pub fn open_or_init(ui_dir: &Path) -> Result<Self> {
        let s = Self {
            ui_dir: ui_dir.to_path_buf(),
            lock: Mutex::new(()),
            newest: Mutex::new(Newest::default()),
        };
        let fresh = !ui_dir.join(".git").exists();
        if fresh {
            Repository::init(ui_dir).context("initializing UI git repository")?;
        }
        let git = ui_dir.join(".git");
        remove_locks(&git, false);
        remove_locks(&git.join("refs"), true);
        remove_locks(&git.join("logs"), true);
        s.configure()?;
        if fresh {
            s.commit_locked("Initial baseline UI")?;
        }
        if let Err(e) = sweep_forgotten(ui_dir) {
            tracing::warn!("could not finish deleting an old interface history: {e}");
        }
        Ok(s)
    }

    /// What every history in the UI folder needs, an old one included.
    fn configure(&self) -> Result<()> {
        // Also for a history made before one of these was left out.
        keep_out_of_versions(&self.ui_dir)?;
        // Files must round-trip byte for byte (exact-match patches depend on
        // it), whatever the user's global git settings are.
        let mut cfg = self.repo()?.config()?;
        cfg.set_bool("core.autocrlf", false)?;
        cfg.set_str("core.eol", "native").ok();
        cfg.set_bool("core.safecrlf", false).ok();
        Ok(())
    }

    pub fn ui_dir(&self) -> &Path {
        &self.ui_dir
    }

    fn repo(&self) -> Result<Repository> {
        Ok(Repository::open(&self.ui_dir)?)
    }

    /// Hold the snapshot lock while running `f` (used to make "write file +
    /// commit" atomic with respect to the watcher's auto-commits).
    pub fn with_lock<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        f(self)
    }

    /// Stage everything and commit if the tree changed. Returns the new
    /// commit id, or `None` when there was nothing to commit.
    pub fn commit_all(&self, message: &str) -> Result<Option<Oid>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.commit_locked(message)
    }

    /// Like [`commit_all`] but for callers already holding the lock.
    pub fn commit_locked(&self, message: &str) -> Result<Option<Oid>> {
        let _moved = Moved(self);
        let repo = self.repo()?;
        let mut index = repo.index()?;
        index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"].iter(), None)?;
        index.write()?;
        let tree_id = index.write_tree()?;
        let parent = match repo.head() {
            Ok(h) => Some(h.peel_to_commit()?),
            Err(_) => None,
        };
        if let Some(p) = &parent {
            if p.tree_id() == tree_id {
                return Ok(None);
            }
        }
        let tree = repo.find_tree(tree_id)?;
        let sig = signature()?;
        let message = if message.trim().is_empty() {
            "UI change"
        } else {
            message.trim()
        };
        let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
        let oid = repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)?;
        Ok(Some(oid))
    }

    /// Commit an agent change. Consecutive writes from the same agent session
    /// within [`BURST_WINDOW_SECS`] are folded into one commit, so a single
    /// "revert" undoes the whole multi-file change instead of leaving it
    /// half-applied. Callers must hold the lock (see [`with_lock`]).
    pub fn commit_agent_locked(&self, summary: &str, session: &str) -> Result<Option<Oid>> {
        let _moved = Moved(self);
        let summary = one_line(summary, "UI change");
        let repo = self.repo()?;
        let mut index = repo.index()?;
        index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"].iter(), None)?;
        index.write()?;
        let tree = repo.find_tree(index.write_tree()?)?;
        let head = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        if head.as_ref().is_some_and(|h| h.tree_id() == tree.id()) {
            return Ok(None);
        }
        let sig = signature()?;
        let trailer = format!("{SESSION_TRAILER}{session}");
        if let Some(h) = &head {
            let msg = h.message().unwrap_or("");
            let same_session = msg.lines().any(|l| l.trim() == trailer);
            let age = chrono::Utc::now().timestamp() - h.time().seconds();
            if same_session && age <= BURST_WINDOW_SECS && h.parent_count() == 1 {
                let mut items = bullets(msg);
                items.push(summary.clone());
                let oid = h.amend(
                    Some("HEAD"),
                    Some(&sig),
                    Some(&sig),
                    None,
                    Some(&agent_message(&items, &trailer)),
                    Some(&tree),
                )?;
                return Ok(Some(oid));
            }
        }
        let parents: Vec<&git2::Commit<'_>> = head.iter().collect();
        let msg = agent_message(&[summary], &trailer);
        Ok(Some(repo.commit(Some("HEAD"), &sig, &sig, &msg, &tree, &parents)?))
    }

    pub fn head_id(&self) -> Option<Oid> {
        self.repo().ok()?.head().ok()?.target()
    }

    /// Whether two versions hold exactly the same files.
    pub fn same_files(&self, a: Oid, b: Oid) -> Result<bool> {
        let repo = self.repo()?;
        let a = repo.find_commit(a)?.tree_id();
        let b = repo.find_commit(b)?.tree_id();
        Ok(a == b)
    }

    /// Fold every commit made since `base` into one commit titled `title`
    /// (used to make one command-bar request one undo step).
    pub fn squash_since(&self, base: Oid, title: &str) -> Result<Option<Oid>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _moved = Moved(self);
        let repo = self.repo()?;
        let head = repo.head()?.peel_to_commit()?;
        if head.id() == base || !repo.graph_descendant_of(head.id(), base)? {
            return Ok(None);
        }
        let mut items = Vec::new();
        let mut c = head.clone();
        while c.id() != base {
            let msg = c.message().unwrap_or("");
            let b = bullets(msg);
            if b.is_empty() {
                items.push(summary_of(&c));
            } else {
                items.extend(b.into_iter().rev());
            }
            c = c.parent(0)?;
        }
        items.reverse();
        let base_commit = repo.find_commit(base)?;
        repo.reset(base_commit.as_object(), ResetType::Soft, None)?;
        let sig = signature()?;
        let body: String = items.iter().map(|i| format!("- {i}\n")).collect();
        let msg = format!("[agent] {}\n\n{body}", one_line(title, "UI change"));
        let tree = head.tree()?;
        Ok(Some(repo.commit(Some("HEAD"), &sig, &sig, &msg, &tree, &[&base_commit])?))
    }

    /// The newest version (the first of [`Snapshots::history`]). It is asked for all the time,
    /// by the status bar's poll every second or two, so the answer is kept until something changes
    /// the history instead of opening the repository and walking it each time.
    pub fn newest(&self) -> Result<Option<CommitInfo>> {
        let generation = {
            let n = self.newest.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(known) = &n.known {
                return Ok(known.clone());
            }
            n.generation
        };
        let found = self.history(1)?.into_iter().next();
        let mut n = self.newest.lock().unwrap_or_else(|e| e.into_inner());
        if n.generation == generation {
            n.known = Some(found.clone());
        }
        Ok(found)
    }

    pub fn history(&self, limit: usize) -> Result<Vec<CommitInfo>> {
        let repo = self.repo()?;
        let mut walk = repo.revwalk()?;
        walk.push_head()?;
        walk.simplify_first_parent()?;
        let mut out = Vec::new();
        for oid in walk.take(limit.max(1)) {
            out.push(info_of(&repo.find_commit(oid?)?));
        }
        Ok(out)
    }

    /// Every version, newest first: the current one, those it came from and those an undo took
    /// away. (`history` has only the first two.)
    pub fn all_versions(&self, limit: usize) -> Result<Vec<ListedVersion>> {
        let repo = self.repo()?;
        let head = repo.head()?.peel_to_commit()?.id();
        let mut kept = repo.revwalk()?;
        kept.push_head()?;
        kept.simplify_first_parent()?;
        let kept: HashSet<Oid> = kept.collect::<Result<_, _>>()?;

        let mut walk = repo.revwalk()?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
        walk.simplify_first_parent()?;
        walk.push_head()?;
        walk.push_glob(&format!("{UNDONE_REFS}*"))?;
        let mut out = Vec::new();
        for oid in walk.take(limit.max(1)) {
            let oid = oid?;
            out.push(ListedVersion {
                info: info_of(&repo.find_commit(oid)?),
                current: oid == head,
                undone: !kept.contains(&oid),
            });
        }
        Ok(out)
    }

    /// Undo the last `steps` UI changes by hard-resetting to `HEAD~steps`.
    /// Uncommitted edits count as the most recent change. Never goes past the
    /// initial commit. What is taken away stays listed by `all_versions`.
    pub fn revert(&self, steps: usize) -> Result<CommitInfo> {
        let steps = steps.max(1);
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _moved = Moved(self);
        self.commit_locked("[auto] snapshot before revert")?;
        let repo = self.repo()?;
        let head = repo.head()?.peel_to_commit()?;
        let mut commit = head.clone();
        for i in 0..steps {
            commit = match commit.parent(0) {
                Ok(p) => p,
                Err(_) => {
                    if i == 0 {
                        bail!("already at the initial UI version; nothing to revert");
                    }
                    bail!("only {i} earlier version(s) exist; cannot revert {steps} steps");
                }
            };
        }
        // Before the history moves back, so that nothing is ever without a name.
        repo.reference(&format!("{UNDONE_REFS}{}", head.id()), head.id(), true, "undo")?;
        let mut co = git2::build::CheckoutBuilder::new();
        co.force().remove_untracked(true);
        repo.reset(commit.as_object(), ResetType::Hard, Some(&mut co))?;
        let id = commit.id().to_string();
        Ok(CommitInfo {
            short_id: id[..8].to_string(),
            id,
            summary: summary_of(&commit),
            time: String::new(),
        })
    }

    /// Restore the tree of an older commit as a new commit (non-destructive).
    pub fn restore(&self, id: &str) -> Result<Option<Oid>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.commit_locked("[auto] snapshot before restore")?;
        let repo = self.repo()?;
        let target = repo
            .revparse_single(id)
            .map_err(|_| anyhow!("unknown version {id:?}"))?
            .peel_to_commit()?;
        let mut co = git2::build::CheckoutBuilder::new();
        co.force().remove_untracked(true);
        repo.checkout_tree(target.as_object(), Some(&mut co))?;
        // Files present now but absent in the target must go too.
        let target_tree = target.tree()?;
        for entry in crate::jail::list_files(&self.ui_dir)? {
            if target_tree.get_path(Path::new(&entry.path)).is_err() {
                let _ = std::fs::remove_file(self.ui_dir.join(&entry.path));
            }
        }
        let short = &target.id().to_string()[..8];
        let msg = format!(
            "[restore] Restored version {short} ({})",
            summary_of(&target)
        );
        self.commit_locked(&msg)
    }

    /// Replace the UI with the embedded default template, as a new commit.
    pub fn reset_to_default(&self) -> Result<Option<Oid>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.commit_locked("[auto] snapshot before reset")?;
        for entry in crate::jail::list_files(&self.ui_dir)? {
            let _ = std::fs::remove_file(self.ui_dir.join(&entry.path));
        }
        paths::extract_default_ui(&self.ui_dir)?;
        self.commit_locked("[reset] Restored the default UI")
    }

    /// [`reset_to_default`](Self::reset_to_default), and every earlier version is forgotten: the
    /// history is deleted and a new one begins with the default as its only version. Nothing can bring
    /// the old interface back, so this is only for Start Over, when the user has asked for exactly this.
    ///
    /// The old history is moved aside first and deleted last. If it can't be moved (a program has a
    /// file of it open, which Windows won't allow) nothing has changed, and if the new one can't be
    /// made the old one is put back. If the old one is moved but can't be fully deleted, the new one
    /// is in place all the same, the error says so, and the rest goes at the next start or the next try.
    pub fn reset_and_forget_history(&self) -> Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _moved = Moved(self);
        let git = self.ui_dir.join(".git");
        let aside = self.ui_dir.with_file_name(format!("{FORGOTTEN}{}", uuid::Uuid::new_v4().simple()));
        if git.exists() {
            std::fs::rename(&git, &aside).context("could not set the old history aside")?;
        }
        let begun = (|| {
            for entry in crate::jail::list_files(&self.ui_dir)? {
                let _ = std::fs::remove_file(self.ui_dir.join(&entry.path));
            }
            prune_empty_dirs(&self.ui_dir);
            paths::extract_default_ui(&self.ui_dir)?;
            Repository::init(&self.ui_dir).context("initializing UI git repository")?;
            self.configure()?;
            self.commit_locked("Initial baseline UI")?;
            Ok(())
        })();
        if let Err(e) = begun {
            let _ = crate::attachments::remove_tree(&git);
            if aside.exists() {
                let _ = std::fs::rename(&aside, &git);
            }
            return Err(e);
        }
        sweep_forgotten(&self.ui_dir).context(
            "The interface is back to the default, but not every file of its old history could be deleted. Close any program that has one of them open, and try again",
        )
    }

    /// Whether the working tree differs from HEAD.
    pub fn is_dirty(&self) -> Result<bool> {
        let repo = self.repo()?;
        let mut opts = git2::StatusOptions::new();
        opts.include_untracked(true).recurse_untracked_dirs(true);
        let dirty = !repo.statuses(Some(&mut opts))?.is_empty();
        Ok(dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Snapshots) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "v1").unwrap();
        let s = Snapshots::open_or_init(dir.path()).unwrap();
        (dir, s)
    }

    #[test]
    fn initial_commit_and_noop() {
        let (_d, s) = setup();
        let h = s.history(10).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].summary, "Initial baseline UI");
        assert!(s.commit_all("nothing").unwrap().is_none());
    }

    #[test]
    fn the_newest_version_is_remembered_and_follows_every_kind_of_change() {
        let (d, s) = setup();
        let real = |s: &Snapshots| s.history(1).unwrap().into_iter().next();
        let edit = |text: &str| std::fs::write(d.path().join("index.html"), text).unwrap();

        assert_eq!(s.newest().unwrap(), real(&s));
        assert_eq!(s.newest().unwrap().unwrap().summary, "Initial baseline UI");

        // A change made behind its back is not seen: the answer comes from memory.
        edit("behind its back");
        let repo = Repository::open(d.path()).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("index.html")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = signature().unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "outside", &tree, &[&parent]).unwrap();
        assert_eq!(s.newest().unwrap().unwrap().summary, "Initial baseline UI");

        // Every change made through Snapshots is seen at once.
        edit("v2");
        s.commit_all("[manual] v2").unwrap().unwrap();
        assert_eq!(s.newest().unwrap().unwrap().summary, "[manual] v2");
        assert_eq!(s.newest().unwrap(), real(&s));

        let base = s.head_id().unwrap();
        edit("v3");
        s.with_lock(|s| s.commit_agent_locked("Add logic", "A")).unwrap().unwrap();
        assert_eq!(s.newest().unwrap().unwrap().summary, "[agent] Add logic");
        edit("v4");
        s.with_lock(|s| s.commit_agent_locked("More logic", "A")).unwrap().unwrap(); // folded into the one before
        assert_eq!(s.newest().unwrap(), real(&s));
        edit("v5");
        s.commit_all("[agent] one more").unwrap().unwrap();
        s.squash_since(base, "The whole request").unwrap().unwrap();
        assert_eq!(s.newest().unwrap().unwrap().summary, "[agent] The whole request");
        assert_eq!(s.newest().unwrap(), real(&s));

        s.revert(1).unwrap();
        assert_eq!(s.newest().unwrap(), real(&s));
        let old = s.history(5).unwrap().last().unwrap().id.clone();
        s.restore(&old).unwrap().unwrap();
        assert!(s.newest().unwrap().unwrap().summary.starts_with("[restore]"));
        assert_eq!(s.newest().unwrap(), real(&s));
        s.reset_to_default().unwrap();
        assert_eq!(s.newest().unwrap(), real(&s));
    }

    #[test]
    fn error_log_is_never_committed() {
        let (d, s) = setup();
        std::fs::write(d.path().join(ERRORS_LOG), "err").unwrap();
        assert!(s.commit_all("log only").unwrap().is_none());
        assert!(!s.is_dirty().unwrap());
    }

    #[test]
    fn what_claude_code_remembers_is_never_a_version() {
        let (d, s) = setup();
        // A history from before the folder was left out.
        std::fs::write(d.path().join(".git/info/exclude"), format!("{ERRORS_LOG}")).unwrap();
        let s = {
            drop(s);
            Snapshots::open_or_init(d.path()).unwrap()
        };
        std::fs::write(d.path().join("index.html"), "v2").unwrap();
        s.commit_all("[agent] v2").unwrap().unwrap();

        let remembered = d.path().join(".claude/settings.local.json");
        std::fs::create_dir_all(remembered.parent().unwrap()).unwrap();
        std::fs::write(&remembered, "{}").unwrap();
        assert!(s.commit_all("[manual] settings").unwrap().is_none());
        assert!(!s.is_dirty().unwrap());
        // So Undo undoes the last real change, and leaves it where it is.
        s.revert(1).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v1");
        assert!(remembered.exists());
    }

    #[test]
    fn revert_and_bounds() {
        let (d, s) = setup();
        std::fs::write(d.path().join("index.html"), "v2").unwrap();
        s.commit_all("[agent] v2").unwrap().unwrap();
        std::fs::write(d.path().join("extra.css"), "x").unwrap();
        s.commit_all("[agent] add css").unwrap().unwrap();
        // An uncommitted edit counts as the most recent change.
        std::fs::write(d.path().join("index.html"), "v3-dirty").unwrap();

        s.revert(1).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v2");
        assert!(d.path().join("extra.css").exists());

        s.revert(1).unwrap();
        assert!(!d.path().join("extra.css").exists(), "added file removed on revert");

        s.revert(1).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v1");
        assert!(s.revert(1).is_err(), "cannot go past the initial commit");
        std::fs::write(d.path().join("index.html"), "v4").unwrap();
        s.commit_all("v4").unwrap();
        assert!(s.revert(5).is_err());
    }

    #[test]
    fn what_undo_takes_away_stays_listed_and_can_be_restored() {
        let (d, s) = setup();
        let edit = |text: &str| std::fs::write(d.path().join("index.html"), text).unwrap();
        let find = |s: &Snapshots, summary: &str| {
            s.all_versions(20).unwrap().into_iter().find(|v| v.info.summary == summary)
        };
        edit("v2");
        s.commit_all("[agent] v2").unwrap().unwrap();
        edit("v3");
        s.commit_all("[agent] v3").unwrap().unwrap();
        edit("never committed");

        s.revert(3).unwrap(); // the uncommitted edit, v3 and v2
        assert_eq!(s.history(20).unwrap().len(), 1);
        let all = s.all_versions(20).unwrap();
        assert_eq!(all.len(), 4);
        for v in &all {
            let first = v.info.summary == "Initial baseline UI";
            assert_eq!((v.current, v.undone), (first, !first), "{v:?}");
        }

        // One undone twice over, from a different line of changes, is listed too.
        edit("other");
        s.commit_all("[agent] other").unwrap().unwrap();
        s.revert(1).unwrap();
        assert!(find(&s, "[agent] other").unwrap().undone);
        assert_eq!(s.all_versions(20).unwrap().len(), 5);

        let v3 = find(&s, "[agent] v3").unwrap().info.id;
        s.restore(&v3).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v3");
        assert!(s.all_versions(20).unwrap().iter().any(|v| v.current && v.info.summary.starts_with("[restore]")));
        assert_eq!(s.all_versions(2).unwrap().len(), 2, "the limit holds");
    }

    #[test]
    fn locks_left_by_a_crash_are_cleared_at_startup() {
        let (d, s) = setup();
        let index = || std::fs::read_to_string(d.path().join("index.html")).unwrap();
        std::fs::write(d.path().join("index.html"), "v2").unwrap();
        s.commit_all("v2").unwrap().unwrap();
        let leave = |lock: &str| std::fs::write(d.path().join(".git").join(lock), "").unwrap();

        leave("index.lock");
        let first = s.history(10).unwrap().last().unwrap().id.clone();
        assert!(s.revert(1).is_err() && s.restore(&first).is_err() && s.reset_to_default().is_err());
        assert_eq!(index(), "v2", "nothing was changed");

        // Whatever else a power cut can leave locked, too.
        for lock in ["HEAD.lock", "config.lock", "refs/heads/master.lock", "refs/heads/main.lock", "logs/HEAD.lock"] {
            leave(lock);
        }
        drop(s);
        let s = Snapshots::open_or_init(d.path()).unwrap();
        s.revert(1).unwrap();
        assert_eq!(index(), "v1");
        let v2 = s.all_versions(10).unwrap().into_iter().find(|v| v.info.summary == "v2").unwrap();
        s.restore(&v2.info.id).unwrap().unwrap();
        assert_eq!(index(), "v2");
        s.reset_to_default().unwrap().unwrap();
    }

    /// A home folder holding `ui/`, as in the app, so that what is set aside next to it is not shared with other tests.
    fn setup_in_home() -> (tempfile::TempDir, PathBuf, Snapshots) {
        let home = tempfile::tempdir().unwrap();
        let ui = home.path().join("ui");
        std::fs::create_dir(&ui).unwrap();
        std::fs::write(ui.join("index.html"), "v1").unwrap();
        let s = Snapshots::open_or_init(&ui).unwrap();
        (home, ui, s)
    }

    fn set_aside(home: &Path) -> Vec<String> {
        let names = std::fs::read_dir(home).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        names.filter(|n| n.starts_with(FORGOTTEN)).collect()
    }

    #[test]
    fn forgetting_the_history_leaves_the_default_and_one_version() {
        let (home, ui, s) = setup_in_home();
        // Some history: edits, an undo (which keeps what it took away under refs/undone), a folder of the
        // agent's own, an old file of the interface's and a nested one.
        std::fs::create_dir_all(ui.join("features/old")).unwrap();
        std::fs::write(ui.join("features/old/old.js"), "old").unwrap();
        std::fs::create_dir_all(ui.join(".claude")).unwrap();
        std::fs::write(ui.join(".claude/settings.local.json"), "{}").unwrap();
        s.commit_all("[agent] one").unwrap().unwrap();
        std::fs::write(ui.join("index.html"), "v2").unwrap();
        s.commit_all("[agent] two").unwrap().unwrap();
        let old = s.head_id().unwrap();
        s.revert(1).unwrap();
        assert!(s.all_versions(20).unwrap().iter().any(|v| v.undone), "something is under refs/undone");

        s.reset_and_forget_history().unwrap();

        let all = s.all_versions(20).unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].info.summary, "Initial baseline UI");
        assert!(all[0].current && !all[0].undone);
        assert_eq!(s.history(20).unwrap().len(), 1);
        assert_eq!(s.newest().unwrap().unwrap().summary, "Initial baseline UI", "the remembered newest version moved too");
        assert!(Repository::open(&ui).unwrap().find_commit(old).is_err(), "the old versions are gone from the disk");
        assert!(Repository::open(&ui).unwrap().references().unwrap().flatten().all(|r| !r.name().unwrap().contains("undone")));

        // The interface is the default, with nothing of the old one left, folders included.
        assert_eq!(std::fs::read_to_string(ui.join(paths::DEFAULT_UI_STAMP)).unwrap(), paths::default_ui_stamp());
        assert!(ui.join("index.html").exists() && ui.join("core/features.js").exists());
        assert!(!ui.join("features/old").exists() && !ui.join(".claude").exists());
        assert!(!s.is_dirty().unwrap());
        assert!(set_aside(home.path()).is_empty(), "the old history is not left lying beside the folder");

        // And the new history works like any other: a change, then an undo.
        std::fs::write(ui.join("index.html"), "mine").unwrap();
        s.commit_all("[manual] mine").unwrap().unwrap();
        assert_eq!(s.history(20).unwrap().len(), 2);
        s.revert(1).unwrap();
        assert_ne!(std::fs::read_to_string(ui.join("index.html")).unwrap(), "mine");
    }

    #[test]
    fn a_folder_with_no_history_is_no_excuse_to_fail() {
        let (home, ui, s) = setup_in_home();
        std::fs::remove_dir_all(ui.join(".git")).unwrap();
        s.reset_and_forget_history().unwrap();
        assert_eq!(s.history(20).unwrap().len(), 1);
        assert!(set_aside(home.path()).is_empty());
    }

    /// Windows refuses to move a folder with a file open in it, which is what a program scanning the
    /// history (or an AI's helper) can cause. Then nothing may have changed: not the history, not the interface.
    #[cfg(windows)]
    #[test]
    fn a_history_that_cannot_be_set_aside_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (home, ui, s) = setup_in_home();
        std::fs::write(ui.join("index.html"), "v2").unwrap();
        s.commit_all("[agent] two").unwrap().unwrap();
        let before = s.history(20).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(ui.join(".git").join("HEAD")).unwrap();

        let said = format!("{:#}", s.reset_and_forget_history().unwrap_err());
        assert!(said.contains("set the old history aside"), "{said}");
        assert_eq!(s.history(20).unwrap(), before);
        assert_eq!(std::fs::read_to_string(ui.join("index.html")).unwrap(), "v2");
        assert!(set_aside(home.path()).is_empty() && !s.is_dirty().unwrap());

        // Once nothing holds it, it works.
        drop(held);
        s.reset_and_forget_history().unwrap();
        assert_eq!(s.history(20).unwrap().len(), 1);
    }

    #[test]
    fn what_an_earlier_run_could_not_delete_goes_at_the_next_start() {
        let (home, ui, s) = setup_in_home();
        drop(s);
        let left = home.path().join(format!("{FORGOTTEN}abc"));
        std::fs::create_dir_all(left.join("objects")).unwrap();
        std::fs::write(left.join("objects/pack"), "x").unwrap();
        std::fs::create_dir(home.path().join("backups")).unwrap(); // not ours: left alone
        Snapshots::open_or_init(&ui).unwrap();
        assert!(set_aside(home.path()).is_empty());
        assert!(home.path().join("backups").exists());
    }

    #[test]
    fn the_stamp_of_the_default_ui_goes_with_its_versions() {
        // An interface from before there was a stamp.
        let (d, s) = setup();
        let stamp = || std::fs::read_to_string(d.path().join(paths::DEFAULT_UI_STAMP)).ok();
        let now = Some(paths::default_ui_stamp());
        let before = s.head_id().unwrap().to_string();
        assert_eq!(stamp(), None);

        let reset = s.reset_to_default().unwrap().unwrap().to_string();
        assert_eq!(stamp(), now);
        s.revert(1).unwrap();
        assert_eq!(stamp(), None, "undoing the reset");
        s.restore(&reset).unwrap().unwrap();
        assert_eq!(stamp(), now);
        s.restore(&before).unwrap().unwrap();
        assert_eq!(stamp(), None, "back to the old interface");
    }

    #[test]
    fn agent_bursts_fold_into_one_commit() {
        let (d, s) = setup();
        let write = |f: &str, c: &str, msg: &str, session: &str| {
            std::fs::write(d.path().join(f), c).unwrap();
            s.with_lock(|s| s.commit_agent_locked(msg, session)).unwrap()
        };
        write("app.js", "1", "Add logic", "A").unwrap();
        write("index.html", "2", "Add markup", "A").unwrap();
        write("styles.css", "3", "Style it", "A").unwrap();
        let h = s.history(10).unwrap();
        assert_eq!(h.len(), 2, "{h:?}");
        assert_eq!(h[0].summary, "[agent] Style it (+2 more)");
        // A different session starts a new commit.
        write("app.js", "4", "Other agent", "B").unwrap();
        assert_eq!(s.history(10).unwrap().len(), 3);
        // Unchanged content is a no-op.
        assert!(write("app.js", "4", "same", "B").is_none());
        // Two reverts undo session B's commit, then session A's whole burst.
        s.revert(2).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v1");
        assert!(!d.path().join("app.js").exists());
    }

    #[test]
    fn squash_turn_into_one_commit() {
        let (d, s) = setup();
        let base = s.head_id().unwrap();
        std::fs::write(d.path().join("a.js"), "a").unwrap();
        s.commit_all("[agent] Add a").unwrap();
        std::fs::write(d.path().join("b.js"), "b").unwrap();
        s.commit_all("[manual] edited b.js").unwrap();
        s.squash_since(base, "Add a Pomodoro timer to the header").unwrap().unwrap();
        let h = s.history(10).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].summary, "[agent] Add a Pomodoro timer to the header");
        assert!(d.path().join("a.js").exists() && d.path().join("b.js").exists());
        assert!(s.squash_since(s.head_id().unwrap(), "noop").unwrap().is_none());
        s.revert(1).unwrap();
        assert!(!d.path().join("a.js").exists() && !d.path().join("b.js").exists());
    }

    #[test]
    fn line_endings_survive_revert() {
        let (d, s) = setup();
        std::fs::write(d.path().join("app.js"), "a
b
").unwrap();
        s.commit_all("lf").unwrap();
        std::fs::write(d.path().join("app.js"), "changed
").unwrap();
        s.commit_all("change").unwrap();
        s.revert(1).unwrap();
        assert_eq!(std::fs::read(d.path().join("app.js")).unwrap(), b"a
b
");
    }

    #[test]
    fn restore_is_non_destructive() {
        let (d, s) = setup();
        std::fs::write(d.path().join("index.html"), "v2").unwrap();
        std::fs::write(d.path().join("new.js"), "j").unwrap();
        s.commit_all("v2").unwrap();
        let first = s.history(10).unwrap().last().unwrap().id.clone();
        s.restore(&first).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("index.html")).unwrap(), "v1");
        assert!(!d.path().join("new.js").exists());
        assert_eq!(s.history(10).unwrap().len(), 3);
    }
}
