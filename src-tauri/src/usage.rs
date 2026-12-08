//! What the app takes up: space on disk, and memory and processor time while it runs.
//! Help, App Size and Usage… shows it (the setup screen's `usage` operation), so the user can see
//! how big the app has become as they keep asking the AI to build on it. The notes page can ask
//! for the same figures (`window.appStatus.usage()`, the `app_usage` command), for an interface
//! that wants to show them.
//!
//! Read-only, and nothing secret in it: sizes and counts, never a path.
//!
//! * **Disk** is added up from the folders the app owns. It is the size of the files themselves,
//!   which reads lower than Explorer's "Size on disk" (that rounds every file up to a whole
//!   cluster). Walking the history folder is the costly part, so the result is kept for
//!   [`DISK_TTL`] ([`DiskCache`]) and only a Refresh walks again.
//! * **Memory** (Windows) is the app's whole process tree: the app, the web views (Microsoft's
//!   WebView2 starts a handful of processes for them) and whatever the AI helper program started.
//!   Each process counts what it keeps to itself (the private working set, what Task Manager
//!   shows), not its working set, which would count the web view's shared libraries once per
//!   process. Processor time is handed back as the running total with the time it was taken, so
//!   the page works out a percentage between two samples and the core keeps no state or timer.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::paths::Paths;
use crate::state::AppState;

/// How long the disk figures are reused before they are worked out again.
pub const DISK_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Usage {
    /// When this was taken, in milliseconds since 1970 (for working out the processor share).
    pub taken_at_ms: u64,
    /// Logical processors, to turn processor time into a share of the whole machine.
    pub cores: u32,
    /// `None` where the app cannot tell (anything but Windows).
    pub memory: Option<Memory>,
    pub disk: Disk,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Memory {
    pub groups: Vec<Group>,
    pub total_bytes: u64,
}

/// The processes of one kind: `app`, `webviews` or `ai`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Group {
    pub id: &'static str,
    pub label: &'static str,
    /// Private memory of all of them, in bytes.
    pub bytes: u64,
    /// Processor time they have used so far, in units of 100 ns.
    pub cpu_100ns: u64,
    pub processes: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Disk {
    pub rows: Vec<Row>,
    pub total_bytes: u64,
    /// How many notes there are.
    pub notes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Row {
    pub id: &'static str,
    pub label: &'static str,
    pub bytes: u64,
    pub files: u64,
    /// Space the app gives back by itself (the database's write-ahead log).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub temporary: bool,
}

// ------------------------------------------------------------------ disk

/// Bytes and number of files under `dir`. Symlinks and junctions are not followed, and what is
/// missing or can't be read counts as empty: this is a readout, not a check. `skip` names
/// entries directly inside `dir` to leave out.
pub fn dir_size(dir: &Path, skip: &[&str]) -> (u64, u64) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            if current == dir && skip.iter().any(|s| entry.file_name().to_str() == Some(*s)) {
                continue;
            }
            let Ok(meta) = entry.path().symlink_metadata() else { continue };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() {
                bytes += meta.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

/// The size of single files, those that exist.
fn files_size(files: &[PathBuf]) -> (u64, u64) {
    files
        .iter()
        .filter_map(|f| std::fs::metadata(f).ok().filter(|m| m.is_file()))
        .fold((0, 0), |(bytes, count), m| (bytes + m.len(), count + 1))
}

/// Where to look besides the home folder.
pub struct DiskInputs<'a> {
    pub paths: &'a Paths,
    /// WebView2's profile (its cache and storage), which lives outside the home folder.
    pub web_view_data: Option<PathBuf>,
    /// The app's own programs.
    pub programs: Vec<PathBuf>,
    pub notes: u64,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The backups: the copies of the database, and the attached files only they still hold. (A
/// backup's name for a file that is also attached takes no room of its own: `attachments::back_up`.)
fn backups_size(home: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = dir_size(&crate::backup::backups_dir(home), &["attachments"]);
    let live = crate::attachments::dir(home);
    for entry in std::fs::read_dir(crate::attachments::backup_dir(home)).into_iter().flatten().flatten() {
        if !live.join(entry.file_name()).exists() {
            bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            files += 1;
        }
    }
    (bytes, files)
}

/// Add up what the app keeps on disk. Rows with nothing in them are left out.
pub fn disk(inputs: &DiskInputs<'_>) -> Disk {
    let p = inputs.paths;
    let mut rows = Vec::new();
    let mut add = |id: &'static str, label: &'static str, (bytes, files): (u64, u64), temporary: bool| {
        if bytes > 0 || files > 0 {
            rows.push(Row { id, label, bytes, files, temporary });
        }
    };
    add("ui_files", "Interface files", dir_size(&p.ui_dir, &[".git"]), false);
    add("ui_history", "Interface history", dir_size(&p.ui_dir.join(".git"), &[]), false);
    add("database", "Notes database", files_size(&[p.db_path.clone()]), false);
    add(
        "database_log",
        "Database log",
        files_size(&[with_suffix(&p.db_path, "-wal"), with_suffix(&p.db_path, "-shm")]),
        true,
    );
    let (files, opened) = (crate::attachments::dir(&p.home), crate::attachments::opened_dir(&p.home));
    let attached = [dir_size(&files, &[]), dir_size(&opened, &[])];
    add("attachments", "Attached files", (attached[0].0 + attached[1].0, attached[0].1 + attached[1].1), false);
    add("backups", "Backups", backups_size(&p.home), false);
    add("exports", "Exports", dir_size(&crate::backup::exports_dir(&p.home), &[]), false);
    if let Some(dir) = &inputs.web_view_data {
        add("web_view_data", "Web view data", dir_size(dir, &[]), false);
    }
    add("program", "Program files", files_size(&inputs.programs), false);
    let total_bytes = rows.iter().map(|r| r.bytes).sum();
    Disk { rows, total_bytes, notes: inputs.notes }
}

/// The disk figures, kept for a while so a page that asks every few seconds does not make the
/// app walk the history folder every time.
#[derive(Default)]
pub struct DiskCache(Mutex<Option<(Instant, Disk)>>);

impl DiskCache {
    /// The kept figures when they are younger than `ttl` and nobody asked for new ones, else
    /// what `fresh` works out (which is kept in their place). Asking at the same moment waits
    /// for the one that is already walking instead of walking again.
    pub fn get(&self, refresh: bool, ttl: Duration, fresh: impl FnOnce() -> Disk) -> Disk {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !refresh {
            if let Some((at, disk)) = kept.as_ref() {
                if at.elapsed() < ttl {
                    return disk.clone();
                }
            }
        }
        let disk = fresh();
        *kept = Some((Instant::now(), disk.clone()));
        disk
    }
}

// ------------------------------------------------------------------ memory

/// One entry of the system's process list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

/// `root` and everything that descends from it, found from each process's parent. A process
/// keeps its parent's id after the parent has ended, and the system reuses ids, so a "child"
/// that started before its parent is somebody else's and is left out (`started` says when a
/// process began, in any unit, `None` when unknown, which is taken to be fine).
pub fn descendants(all: &[Entry], root: u32, started: &dyn Fn(u32) -> Option<u64>) -> Vec<Entry> {
    let Some(first) = all.iter().find(|e| e.pid == root) else { return Vec::new() };
    let mut found = vec![first.clone()];
    let mut seen: HashSet<u32> = HashSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(parent) = queue.pop_front() {
        let parent_started = started(parent);
        for child in all.iter().filter(|e| e.parent == parent && e.pid != parent) {
            if seen.contains(&child.pid) {
                continue;
            }
            if let (Some(p), Some(c)) = (parent_started, started(child.pid)) {
                if c < p {
                    continue;
                }
            }
            seen.insert(child.pid);
            found.push(child.clone());
            queue.push_back(child.pid);
        }
    }
    found
}

/// Which group a process of the app's tree belongs to.
pub fn group_of(name: &str, pid: u32, own: u32) -> &'static str {
    if pid == own {
        "app"
    } else if name.eq_ignore_ascii_case("msedgewebview2.exe") {
        "webviews"
    } else {
        "ai"
    }
}

fn group_label(id: &str) -> &'static str {
    match id {
        "app" => "App",
        "webviews" => "Web views",
        _ => "AI helper programs",
    }
}

/// Fold per-process figures `(pid, name, bytes, cpu)` into the three groups. The app and the web
/// views are always listed; the AI helper only while something of it is running.
pub fn group(measured: &[(u32, String, u64, u64)], own: u32) -> Memory {
    let mut groups: Vec<Group> = ["app", "webviews", "ai"]
        .iter()
        .map(|id| Group { id, label: group_label(id), bytes: 0, cpu_100ns: 0, processes: 0 })
        .collect();
    for (pid, name, bytes, cpu) in measured {
        let id = group_of(name, *pid, own);
        if let Some(g) = groups.iter_mut().find(|g| g.id == id) {
            g.bytes += bytes;
            g.cpu_100ns += cpu;
            g.processes += 1;
        }
    }
    groups.retain(|g| g.id != "ai" || g.processes > 0);
    let total_bytes = groups.iter().map(|g| g.bytes).sum();
    Memory { groups, total_bytes }
}

/// Memory and processor time of the app and everything it started. `None` where that is not
/// known how to read.
pub fn memory() -> Option<Memory> {
    #[cfg(windows)]
    {
        windows::memory()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    use super::{descendants, group, Entry, Memory};

    /// A handle that is closed when it goes out of scope.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from the system and is closed only here.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open(pid: u32) -> Option<Handle> {
        // SAFETY: a plain call; a null handle means the process could not be opened.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn filetime(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// When the process started, and the processor time it has used (kernel plus user), in 100 ns.
    fn times(process: &Handle) -> Option<(u64, u64)> {
        // SAFETY: the handle is valid and the four out-parameters are FILETIMEs on the stack.
        unsafe {
            let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
                (zeroed(), zeroed(), zeroed(), zeroed());
            (GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) != 0)
                .then(|| (filetime(created), filetime(kernel) + filetime(user)))
        }
    }

    /// The process's private working set; the older private bytes where the system won't say.
    fn private_bytes(process: &Handle) -> Option<u64> {
        // SAFETY: the handle is valid; each struct is zeroed, given its size, and the system
        // fills in no more than that.
        unsafe {
            let mut ex2: PROCESS_MEMORY_COUNTERS_EX2 = zeroed();
            ex2.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            if K32GetProcessMemoryInfo(process.0, (&mut ex2 as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>(), ex2.cb) != 0 {
                return Some(ex2.PrivateWorkingSetSize as u64);
            }
            let mut ex: PROCESS_MEMORY_COUNTERS_EX = zeroed();
            ex.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            (K32GetProcessMemoryInfo(process.0, (&mut ex as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(), ex.cb) != 0)
                .then_some(ex.PrivateUsage as u64)
        }
    }

    /// Every process the system lists, with its parent.
    fn processes() -> Vec<Entry> {
        let mut out = Vec::new();
        // SAFETY: the snapshot handle is closed by `Handle`; the entry is zeroed with its size set,
        // as the API wants, and is only read after the call said it filled it in.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return out;
            }
            let snapshot = Handle(snapshot);
            let mut entry: PROCESSENTRY32W = zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot.0, &mut entry) != 0;
            while more {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                out.push(Entry {
                    pid: entry.th32ProcessID,
                    parent: entry.th32ParentProcessID,
                    name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                });
                more = Process32NextW(snapshot.0, &mut entry) != 0;
            }
        }
        out
    }

    pub fn memory() -> Option<Memory> {
        let own = std::process::id();
        let all = processes();
        if all.is_empty() {
            return None;
        }
        // Looked up once per process, as it is asked for by `descendants` and again below.
        let known: RefCell<HashMap<u32, Option<(u64, u64)>>> = RefCell::new(HashMap::new());
        let lookup = |pid: u32| -> Option<(u64, u64)> {
            *known.borrow_mut().entry(pid).or_insert_with(|| open(pid).and_then(|h| times(&h)))
        };
        let tree = descendants(&all, own, &|pid| lookup(pid).map(|(started, _)| started));
        let mut measured = Vec::new();
        for entry in tree {
            // One that ended meanwhile, or that may not be looked at, is left out.
            let Some(process) = open(entry.pid) else { continue };
            let (Some(bytes), Some((_, cpu))) = (private_bytes(&process), times(&process)) else { continue };
            measured.push((entry.pid, entry.name, bytes, cpu));
        }
        Some(group(&measured, own))
    }
}

// ------------------------------------------------------------------ the whole picture

/// Memory (now) and the given disk figures, stamped with the time.
pub fn sample(disk: Disk) -> Usage {
    Usage {
        taken_at_ms: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        cores: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1),
        memory: memory(),
        disk,
    }
}

/// Everything the readouts show, now: Help, App Size and Usage (the setup screen's `usage`
/// operation) and the notes page (`app_usage`) both ask for exactly this. Does file and process work,
/// so call it from the blocking pool. `refresh` works the disk figures out again instead of
/// reusing the kept ones.
pub fn collect(state: &AppState, cache: &DiskCache, app_local_data_dir: Option<PathBuf>, refresh: bool) -> Usage {
    let (web_view_data, programs) = outside_home(app_local_data_dir);
    let disk = cache.get(refresh, DISK_TTL, || {
        disk(&DiskInputs { paths: &state.paths, web_view_data, programs, notes: state.db.count().unwrap_or(0) })
    });
    sample(disk)
}

/// The folders and files whose size is reported besides the home folder: WebView2's profile and
/// the app's own programs. `app_local_data_dir` is where Tauri keeps the profile on Windows.
pub fn outside_home(app_local_data_dir: Option<PathBuf>) -> (Option<PathBuf>, Vec<PathBuf>) {
    let web_view_data = if cfg!(windows) { app_local_data_dir.map(|d| d.join("EBWebView")) } else { None };
    let programs = std::env::current_exe().into_iter().chain([crate::bridge_exe_path()]).collect();
    (web_view_data, programs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    fn row<'a>(d: &'a Disk, id: &str) -> Option<&'a Row> {
        d.rows.iter().find(|r| r.id == id)
    }

    #[test]
    fn a_folder_is_counted_without_what_is_skipped_and_a_missing_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("a.txt"), 100);
        write(&dir.path().join("sub/deeper/b.txt"), 250);
        write(&dir.path().join(".git/objects/c"), 5000);
        assert_eq!(dir_size(dir.path(), &[".git"]), (350, 2));
        assert_eq!(dir_size(dir.path(), &[]), (5350, 3));
        assert_eq!(dir_size(&dir.path().join(".git"), &[]), (5000, 1));
        assert_eq!(dir_size(&dir.path().join("nothing here"), &[]), (0, 0));
        // Only an entry directly inside is skipped, not one of the same name further down.
        write(&dir.path().join("sub/.git"), 7);
        assert_eq!(dir_size(dir.path(), &[".git"]), (357, 3));
    }

    #[test]
    fn a_link_is_not_followed() {
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("big.bin"), 10_000);
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("own.txt"), 10);
        let link = root.path().join("link");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(outside.path(), &link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
        if !made {
            eprintln!("skipping: cannot create a symlink or junction here");
            return;
        }
        assert_eq!(dir_size(root.path(), &[]), (10, 1));
    }

    #[test]
    fn the_disk_rows_add_up_what_is_there_and_leave_out_what_is_not() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        write(&paths.ui_dir.join("index.html"), 1000);
        write(&paths.ui_dir.join("features/a/a.js"), 500);
        write(&paths.ui_dir.join(".git/objects/aa"), 3000);
        write(&paths.db_path, 4096);
        write(&with_suffix(&paths.db_path, "-wal"), 8000);
        write(&with_suffix(&paths.db_path, "-shm"), 32);
        write(&crate::backup::backups_dir(home.path()).join("notes-2026-11-19.db"), 2000);
        let web = tempfile::tempdir().unwrap();
        write(&web.path().join("EBWebView/Default/Cache/x"), 70);
        let exe = home.path().join("app.exe");
        write(&exe, 900);

        let d = disk(&DiskInputs {
            paths: &paths,
            web_view_data: Some(web.path().join("EBWebView")),
            programs: vec![exe, home.path().join("missing-bridge.exe")],
            notes: 12,
        });
        assert_eq!(row(&d, "ui_files").map(|r| (r.bytes, r.files)), Some((1500, 2)));
        assert_eq!(row(&d, "ui_history").map(|r| r.bytes), Some(3000));
        assert_eq!(row(&d, "database").map(|r| r.bytes), Some(4096));
        let log = row(&d, "database_log").unwrap();
        assert_eq!((log.bytes, log.temporary), (8032, true));
        assert_eq!(row(&d, "backups").map(|r| r.bytes), Some(2000));
        assert_eq!(row(&d, "web_view_data").map(|r| r.bytes), Some(70));
        assert_eq!(row(&d, "program").map(|r| (r.bytes, r.files)), Some((900, 1)));
        assert!(row(&d, "exports").is_none(), "nothing exported, so no row");
        assert_eq!(d.total_bytes, 1500 + 3000 + 4096 + 8032 + 2000 + 70 + 900);
        assert_eq!(d.notes, 12);
    }

    #[test]
    fn a_fresh_home_has_only_what_exists() {
        let home = tempfile::tempdir().unwrap();
        let d = disk(&DiskInputs { paths: &Paths::at(home.path()), web_view_data: None, programs: vec![], notes: 0 });
        assert!(d.rows.is_empty());
        assert_eq!(d.total_bytes, 0);
    }

    #[test]
    fn disk_figures_are_kept_until_they_are_old_or_a_refresh_is_asked_for() {
        let cache = DiskCache::default();
        let disk = |n: u64| Disk { rows: vec![], total_bytes: n, notes: 0 };
        assert_eq!(cache.get(false, Duration::from_secs(60), || disk(1)).total_bytes, 1);
        // Within the time: the kept figure, and `fresh` is not even called.
        assert_eq!(cache.get(false, Duration::from_secs(60), || panic!("walked again")).total_bytes, 1);
        // A refresh works them out again and keeps the new ones.
        assert_eq!(cache.get(true, Duration::from_secs(60), || disk(2)).total_bytes, 2);
        assert_eq!(cache.get(false, Duration::from_secs(60), || panic!("walked again")).total_bytes, 2);
        // Too old.
        assert_eq!(cache.get(false, Duration::ZERO, || disk(3)).total_bytes, 3);
    }

    fn entry(pid: u32, parent: u32, name: &str) -> Entry {
        Entry { pid, parent, name: name.into() }
    }

    fn pids(found: Vec<Entry>) -> Vec<u32> {
        let mut p: Vec<u32> = found.into_iter().map(|e| e.pid).collect();
        p.sort();
        p
    }

    #[test]
    fn the_tree_is_followed_down_and_nothing_else_is_taken() {
        let all = [
            entry(1, 0, "system"),
            entry(10, 1, "explorer.exe"),
            entry(100, 10, "malleable-notes.exe"),
            entry(101, 100, "msedgewebview2.exe"),
            entry(102, 101, "msedgewebview2.exe"),
            entry(103, 100, "cmd.exe"),
            entry(104, 103, "node.exe"),
            entry(105, 104, "node.exe"),
            entry(200, 10, "notepad.exe"), // somebody else's
        ];
        assert_eq!(pids(descendants(&all, 100, &|_| None)), [100, 101, 102, 103, 104, 105]);
        assert_eq!(pids(descendants(&all, 104, &|_| None)), [104, 105]);
        assert!(descendants(&all, 999, &|_| None).is_empty(), "a root that is not listed has no tree");
    }

    #[test]
    fn a_reused_id_and_a_loop_do_not_pull_in_strangers_or_hang() {
        let all = [
            entry(100, 10, "malleable-notes.exe"),
            entry(101, 100, "msedgewebview2.exe"),
            // Its parent (50) ended and the id 50 now belongs to a newer process; 102 is older.
            entry(50, 100, "newer-process.exe"),
            entry(102, 50, "old-orphan.exe"),
            // A loop in the list (it should never happen).
            entry(300, 301, "a.exe"),
            entry(301, 300, "b.exe"),
        ];
        let started = |pid: u32| match pid {
            100 => Some(1000),
            101 => Some(1100),
            50 => Some(2000),
            102 => Some(500), // began before the process that now has its parent's id
            _ => None,
        };
        assert_eq!(pids(descendants(&all, 100, &started)), [50, 100, 101]);
        assert_eq!(pids(descendants(&all, 300, &|_| None)), [300, 301]);
    }

    #[test]
    fn processes_fall_into_the_app_the_web_views_and_the_ai_helper() {
        assert_eq!(group_of("malleable-notes.exe", 7, 7), "app");
        assert_eq!(group_of("msedgewebview2.exe", 8, 7), "webviews");
        assert_eq!(group_of("MSEdgeWebView2.EXE", 8, 7), "webviews");
        assert_eq!(group_of("node.exe", 9, 7), "ai");
        assert_eq!(group_of("cmd.exe", 9, 7), "ai");

        let m = group(
            &[
                (7, "malleable-notes.exe".into(), 100, 10),
                (8, "msedgewebview2.exe".into(), 200, 20),
                (9, "msedgewebview2.exe".into(), 50, 5),
            ],
            7,
        );
        let ids: Vec<_> = m.groups.iter().map(|g| (g.id, g.bytes, g.cpu_100ns, g.processes)).collect();
        assert_eq!(ids, [("app", 100, 10, 1), ("webviews", 250, 25, 2)], "no AI helper running, so none listed");
        assert_eq!(m.total_bytes, 350);

        let m = group(&[(7, "x".into(), 1, 1), (9, "node.exe".into(), 40, 4)], 7);
        assert_eq!(m.groups.last().map(|g| (g.id, g.bytes)), Some(("ai", 40)));
        assert_eq!(m.groups.iter().find(|g| g.id == "webviews").map(|g| g.processes), Some(0));
    }

    #[cfg(windows)]
    #[test]
    fn the_real_process_tree_has_this_program_and_what_it_started() {
        // A program that starts another and waits a few seconds, like npx does.
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping -n 8 127.0.0.1 >nul"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(400)); // let it start its own child
        let m = memory().expect("memory can be read on Windows");
        let _ = child.kill();
        let _ = child.wait();

        let app = m.groups.iter().find(|g| g.id == "app").unwrap();
        assert_eq!(app.processes, 1);
        // Private memory only (its code, shared with the system, is not counted), so a small program is small.
        assert!(app.bytes > 100_000, "this test program has some private memory: {}", app.bytes);
        assert!(app.cpu_100ns > 0);
        let ai = m.groups.iter().find(|g| g.id == "ai").expect("what this program started is counted");
        assert!(ai.processes >= 1 && ai.bytes > 0);
        assert_eq!(m.total_bytes, m.groups.iter().map(|g| g.bytes).sum::<u64>());
    }

    #[test]
    fn nothing_in_the_answer_is_a_path() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::at(home.path());
        write(&paths.ui_dir.join("index.html"), 10);
        let d = disk(&DiskInputs { paths: &paths, web_view_data: None, programs: vec![paths.ui_dir.join("index.html")], notes: 1 });
        let json = serde_json::to_string(&sample(d)).unwrap();
        let needle = home.path().to_string_lossy().replace('\\', "\\\\");
        assert!(!json.contains(&needle) && !json.contains(&*home.path().to_string_lossy()), "{json}");
    }
}
