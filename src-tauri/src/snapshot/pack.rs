//! Keeping the history's files few: its loose objects are written into one pack.
//!
//! libgit2 writes every object as a file of its own and has no `gc`. A version of the interface adds
//! about 35 of them, so a history that has been used for a while is thousands of small files: each takes
//! a whole disk cluster, and copying, scanning (antivirus) and backing up the folder gets slow. Git's own
//! tools would pack them; this does the same with libgit2's pack builder, which also stores each file as
//! the difference from its earlier form, so the history takes a fraction of the room.
//!
//! Nothing is ever lost to it. Every object the history holds, reachable or not (an agent's burst of
//! writes is amended into one commit, which leaves the earlier ones lying there), goes into the new
//! pack, and a file is removed only once the pack that holds it is written. A history that has been
//! packed is an ordinary Git one, which any Git can read.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use git2::Oid;

use super::Snapshots;

/// Pack when at least this many objects are loose (about nine versions' worth) ...
const PACK_AT_LEAST: usize = 300;
/// ... and at least a quarter as many as the pack holds already, so that a long history is not
/// packed over and over: each pack is made of everything, and its cost grows with the history.
const PACK_AT_RATIO: usize = 4;
/// How long after the app starts housekeeping first looks, so that it does not compete with the start.
const FIRST_LOOK_AFTER: Duration = Duration::from_secs(45);
/// How often it looks after that.
const LOOK_EVERY: Duration = Duration::from_secs(10 * 60);

/// What a packing did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Packed {
    /// Objects in the new pack: all that the history holds.
    pub objects: usize,
    /// Loose object files that were removed.
    pub loose_removed: usize,
    /// Earlier packs that were removed, being inside the new one.
    pub packs_removed: usize,
}

/// A loose object: its name and where its file is. (`objects/ab/cdef…`: the first two characters of
/// the name are the folder.)
fn loose_objects(objects: &Path) -> Vec<(Oid, PathBuf)> {
    let Ok(folders) = std::fs::read_dir(objects) else { return Vec::new() };
    let mut found = Vec::new();
    for folder in folders.flatten() {
        let prefix = folder.file_name().to_string_lossy().into_owned();
        if prefix.len() != 2 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) || !folder.path().is_dir() {
            continue; // `pack`, `info`
        }
        let Ok(files) = std::fs::read_dir(folder.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            // 38 characters: `from_str` also takes a shorter one, as a prefix.
            let oid = if name.len() == 38 { Oid::from_str(&format!("{prefix}{name}")).ok() } else { None };
            if let Some(oid) = oid {
                found.push((oid, file.path()));
            }
        }
    }
    found
}

/// The packs in `pack_dir` as the name without its extension (`pack-<hash>`), apart from any marked
/// with a `.keep`, which someone wants left as it is.
fn packs(pack_dir: &Path) -> HashSet<String> {
    let Ok(files) = std::fs::read_dir(pack_dir) else { return HashSet::new() };
    let names: Vec<String> = files.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    names
        .iter()
        .filter_map(|n| n.strip_suffix(".pack"))
        .filter(|stem| !names.iter().any(|n| n.strip_suffix(".keep") == Some(stem)))
        .map(str::to_string)
        .collect()
}

/// How many objects a pack holds: the last entry of its index's fan-out table (version 2 index: a
/// 4-byte magic number, a 4-byte version, then 256 four-byte counts, the last of which is the total).
fn objects_in_pack(pack_dir: &Path, stem: &str) -> usize {
    let Ok(idx) = std::fs::read(pack_dir.join(format!("{stem}.idx"))).map(|mut b| {
        b.truncate(8 + 256 * 4);
        b
    }) else {
        return 0;
    };
    let total = idx.get(8 + 255 * 4..8 + 256 * 4).and_then(|b| <[u8; 4]>::try_from(b).ok());
    total.map_or(0, |b| u32::from_be_bytes(b) as usize)
}

fn remove_file(path: &Path) -> bool {
    crate::attachments::make_writable(path); // Git writes them read-only, which Windows will not remove
    std::fs::remove_file(path).is_ok()
}

impl Snapshots {
    /// Pack the history if enough of it is loose objects (see [`PACK_AT_LEAST`]). Cheap when it is not:
    /// a look at the folders.
    pub fn pack_if_needed(&self) -> Result<Option<Packed>> {
        self.pack_if_loose_at_least(PACK_AT_LEAST)
    }

    fn pack_if_loose_at_least(&self, at_least: usize) -> Result<Option<Packed>> {
        let objects = self.ui_dir.join(".git").join("objects");
        let loose = loose_objects(&objects).len();
        let pack_dir = objects.join("pack");
        let packed: usize = packs(&pack_dir).iter().map(|stem| objects_in_pack(&pack_dir, stem)).sum();
        if loose == 0 || loose < at_least || loose < packed / PACK_AT_RATIO {
            return Ok(None);
        }
        self.pack_all().map(Some)
    }

    /// Write every object the history holds into one pack, then remove what it makes unnecessary: the
    /// loose objects and the packs it replaces. Takes the history's lock, so no version is saved while
    /// it runs (a second or two for a very large history, a few hundredths of one for the usual).
    pub fn pack_all(&self) -> Result<Packed> {
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let objects = self.ui_dir.join(".git").join("objects");
        let pack_dir = objects.join("pack");
        let loose = loose_objects(&objects);
        if loose.is_empty() {
            return Ok(Packed::default());
        }
        std::fs::create_dir_all(&pack_dir).context("creating the folder for packs")?;
        let before = packs(&pack_dir);

        let count = {
            let repo = self.repo()?;
            let mut everything = HashSet::new();
            repo.odb()?.foreach(|oid| {
                everything.insert(*oid);
                true
            })?;

            let mut pack = repo.packbuilder()?;
            // The versions first, from the newest and with the names of their files, which is what
            // lets the builder pick the earlier form of a file to store each one against.
            let mut walk = repo.revwalk()?;
            let _ = walk.push_head();
            for reference in repo.references()?.flatten() {
                let tip = reference.resolve().ok().and_then(|r| r.target());
                if let Some(tip) = tip.filter(|&oid| repo.find_commit(oid).is_ok()) {
                    walk.push(tip)?;
                }
            }
            pack.insert_walk(&mut walk)?;
            // Then whatever else is in the store (an amended commit's earlier forms, and the like).
            for oid in &everything {
                pack.insert_object(*oid, None)?;
            }
            // Before anything is written: a pack that lacks an object must not be able to replace it.
            if pack.object_count() != everything.len() {
                bail!("the pack would hold {} objects, not the {} the history has", pack.object_count(), everything.len());
            }
            pack.write(&pack_dir, 0).context("writing the pack")?;
            pack.object_count()
        };

        let after = packs(&pack_dir);
        let written = after.difference(&before).count();
        if written == 0 && before.is_empty() {
            bail!("no pack was written");
        }

        // Only now are the files the pack makes unnecessary taken away. Each is only an object that
        // is in the pack, so a file that can't be removed (open in a program) is left for next time.
        let mut done = Packed { objects: count, ..Packed::default() };
        for (_, path) in &loose {
            if remove_file(path) {
                done.loose_removed += 1;
            }
        }
        for (_, file) in &loose {
            if let Some(folder) = file.parent().filter(|f| *f != objects) {
                let _ = std::fs::remove_dir(folder); // only if nothing is left in it
            }
        }
        if written > 0 {
            for stem in &before {
                // The index first: a pack with no index is not looked at, an index with no pack is an error.
                let mut gone = true;
                for extension in ["idx", "rev", "mtimes", "bitmap", "pack"] {
                    let file = pack_dir.join(format!("{stem}.{extension}"));
                    if file.exists() {
                        gone &= remove_file(&file);
                    }
                }
                done.packs_removed += usize::from(gone);
            }
        }
        Ok(done)
    }
}

/// Look at the history now and then for as long as the app runs, and pack it when it has grown.
pub fn start_housekeeping(snapshots: Arc<Snapshots>) {
    let spawned = std::thread::Builder::new().name("history-housekeeping".into()).spawn(move || {
        std::thread::sleep(FIRST_LOOK_AFTER);
        loop {
            match snapshots.pack_if_needed() {
                Ok(Some(done)) => tracing::info!(
                    "packed the interface history: {} objects, {} loose files and {} older packs removed",
                    done.objects,
                    done.loose_removed,
                    done.packs_removed
                ),
                Ok(None) => {}
                Err(e) => tracing::warn!("packing the interface history failed: {e:#}"),
            }
            std::thread::sleep(LOOK_EVERY);
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("could not start the history housekeeping thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_in_tempdir() -> (tempfile::TempDir, Snapshots) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "v1").unwrap();
        let s = Snapshots::open_or_init(dir.path()).unwrap();
        (dir, s)
    }

    /// Some versions, each changing a few of several files.
    fn history_of(s: &Snapshots, dir: &Path, versions: usize) {
        for n in 0..versions {
            std::fs::write(dir.join("index.html"), format!("<p>version {n}</p>\n{}", "line of the page\n".repeat(40))).unwrap();
            std::fs::write(dir.join(format!("feature-{}.js", n % 4)), format!("// change {n}\n{}", "let x = 1;\n".repeat(30))).unwrap();
            s.commit_all(&format!("[manual] change {n}")).unwrap();
        }
    }

    fn pack_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.join(".git/objects/pack"))
            .map(|files| files.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    fn loose(dir: &Path) -> usize {
        loose_objects(&dir.join(".git").join("objects")).len()
    }

    /// Every version of the history can be read in full: its commit, trees and each file.
    fn read_everything(dir: &Path) -> usize {
        let repo = git2::Repository::open(dir).unwrap();
        let mut walk = repo.revwalk().unwrap();
        walk.push_head().unwrap();
        walk.push_glob("refs/undone/*").unwrap();
        let mut files = 0;
        for oid in walk {
            let commit = repo.find_commit(oid.unwrap()).unwrap();
            commit
                .tree()
                .unwrap()
                .walk(git2::TreeWalkMode::PreOrder, |_, entry| {
                    if let Some(blob) = entry.to_object(&repo).ok().and_then(|o| o.into_blob().ok()) {
                        assert!(!blob.content().is_empty());
                        files += 1;
                    }
                    git2::TreeWalkResult::Ok
                })
                .unwrap();
        }
        files
    }

    /// Where a Git is installed, ask it to check the whole history, which is the surest test of a pack.
    fn git_agrees(dir: &Path) {
        let Ok(out) = std::process::Command::new("git").arg("-C").arg(dir).args(["fsck", "--full", "--no-dangling"]).output() else {
            return; // no Git here
        };
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if said.contains("dubious ownership") {
            return; // this Git does not trust the folder, which says nothing about the pack
        }
        assert!(out.status.success(), "git fsck: {said}");
    }

    #[test]
    fn loose_objects_become_one_pack_and_every_version_still_reads() {
        let (dir, s) = setup_in_tempdir();
        history_of(&s, dir.path(), 25);
        let versions = s.history(100).unwrap().len();
        let files = read_everything(dir.path());
        assert!(loose(dir.path()) > 80, "a history that was never packed is many files");
        assert!(pack_files(dir.path()).is_empty());

        let done = s.pack_all().unwrap();

        assert_eq!(loose(dir.path()), 0, "no loose object is left");
        assert_eq!(pack_files(dir.path()).len(), 2, "one pack and its index: {:?}", pack_files(dir.path()));
        assert!(done.objects > 80 && done.loose_removed > 80 && done.packs_removed == 0, "{done:?}");
        assert_eq!(s.history(100).unwrap().len(), versions);
        assert_eq!(read_everything(dir.path()), files, "every file of every version reads back");
        git_agrees(dir.path());
    }

    #[test]
    fn a_second_packing_replaces_the_first_and_nothing_is_lost() {
        let (dir, s) = setup_in_tempdir();
        history_of(&s, dir.path(), 12);
        s.pack_all().unwrap();
        let first = pack_files(dir.path());
        history_of(&s, dir.path(), 12);
        let done = s.pack_all().unwrap();
        let second = pack_files(dir.path());

        assert_eq!(second.len(), 2, "still one pack and its index: {second:?}");
        assert_ne!(first, second, "the new one is made of everything");
        assert_eq!(done.packs_removed, 1);
        assert_eq!(loose(dir.path()), 0);
        assert_eq!(s.history(100).unwrap().len(), 25, "the 24 changes and the first");
        read_everything(dir.path());
        git_agrees(dir.path());
        assert_eq!(s.pack_all().unwrap(), Packed::default(), "nothing loose: nothing to do");
    }

    #[test]
    fn what_an_undo_took_away_and_what_an_amend_left_behind_is_kept() {
        let (dir, s) = setup_in_tempdir();
        history_of(&s, dir.path(), 5);
        // An agent's burst: the second write amends the first one's commit, which stays as an object.
        std::fs::write(dir.path().join("agent.js"), "// one\n").unwrap();
        s.with_lock(|s| s.commit_agent_locked("one", "session")).unwrap();
        let orphaned = s.head_id().unwrap();
        std::fs::write(dir.path().join("agent.js"), "// one\n// two\n").unwrap();
        s.with_lock(|s| s.commit_agent_locked("two", "session")).unwrap();
        assert_ne!(s.head_id().unwrap(), orphaned, "amended");
        s.revert(1).unwrap();
        let versions = s.all_versions(100).unwrap();
        let undone = versions.iter().filter(|v| v.undone).count();
        assert!(undone >= 1);

        s.pack_all().unwrap();

        let repo = git2::Repository::open(dir.path()).unwrap();
        assert!(repo.find_commit(orphaned).is_ok(), "an unreferenced commit is still in the store");
        assert_eq!(s.all_versions(100).unwrap().iter().filter(|v| v.undone).count(), undone, "what undo took away is still listed");
        let undone_id = versions.iter().find(|v| v.undone).unwrap().info.id.clone();
        s.restore(&undone_id).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("agent.js")).unwrap(), "// one\n// two\n", "and can be restored");
        git_agrees(dir.path());
    }

    #[test]
    fn it_waits_until_enough_is_loose_and_then_does_not_repeat_itself() {
        let (dir, s) = setup_in_tempdir();
        history_of(&s, dir.path(), 6);
        let now = loose(dir.path());
        assert!(s.pack_if_loose_at_least(now + 1).unwrap().is_none(), "too few");
        assert_eq!(loose(dir.path()), now, "so nothing was touched");

        assert!(s.pack_if_loose_at_least(now).unwrap().is_some());
        // Few new objects against a large pack: not worth a new pack yet (a quarter as many as it holds).
        history_of(&s, dir.path(), 1);
        assert!(loose(dir.path()) > 0);
        assert!(s.pack_if_loose_at_least(1).unwrap().is_none(), "the ratio rule keeps a small change from repacking everything");
        history_of(&s, dir.path(), 8);
        assert!(s.pack_if_loose_at_least(1).unwrap().is_some());
        assert_eq!(loose(dir.path()), 0);
    }

    #[test]
    fn a_folder_with_no_history_yet_is_no_trouble() {
        let dir = tempfile::tempdir().unwrap();
        assert!(loose_objects(&dir.path().join("none")).is_empty());
        assert!(packs(&dir.path().join("none")).is_empty());
        assert_eq!(objects_in_pack(dir.path(), "pack-nothing"), 0);
    }

    #[test]
    fn the_object_count_is_read_from_the_index() {
        let (dir, s) = setup_in_tempdir();
        history_of(&s, dir.path(), 4);
        let done = s.pack_all().unwrap();
        let pack_dir = dir.path().join(".git/objects/pack");
        let stems = packs(&pack_dir);
        assert_eq!(stems.len(), 1);
        assert_eq!(objects_in_pack(&pack_dir, stems.iter().next().unwrap()), done.objects);
    }
}
