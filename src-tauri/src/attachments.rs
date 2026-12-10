//! Files attached to notes: pictures and anything else, kept in `<home>/attachments/`, each named by
//! the SHA-256 of what is in it. The record of them is in the database (`db/attachments.rs`).
//!
//! The interface adds them and shows them (`/_attachments/<id>` on its own origin) and can remove
//! none. They are never shown as a page of their own (`lib::allow_navigation`), and opening one in
//! another program goes through the card the app uses for web links (`links.rs`): an interface can
//! make a file itself, and a file opened elsewhere is outside everything that holds the page in.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tauri::http::{header, Method, Request, Response, StatusCode};

use crate::db::{Attachment, Db};

/// The path of the `ui://` protocol that serves attachments, in place of a file of the interface.
pub const URL_PREFIX: &str = "_attachments/";
pub const MAX_BYTES: usize = 50 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 100;

/// Kinds of file the app hands to the program that opens them. Anything else it only shows in its
/// folder: Windows runs a good many kinds of file when they are opened.
const OPENABLE: &[&str] = &[
    "7z", "aac", "avi", "avif", "bmp", "csv", "docx", "epub", "flac", "gif", "heic", "jpeg", "jpg", "json",
    "log", "m4a", "m4v", "md", "mkv", "mov", "mp3", "mp4", "odp", "ods", "odt", "ogg", "pdf", "png", "pptx",
    "rtf", "tif", "tiff", "txt", "wav", "webm", "webp", "xlsx", "zip",
];

pub fn dir(home: &Path) -> PathBuf {
    home.join("attachments")
}

/// Where the backups of the database keep their names for the files (see [`back_up`]).
pub fn backup_dir(home: &Path) -> PathBuf {
    crate::backup::backups_dir(home).join("attachments")
}

/// Copies made for other programs to open, one folder per attachment.
pub fn opened_dir(home: &Path) -> PathBuf {
    home.join("opened")
}

// ------------------------------------------------------------------ keeping

/// A file name that is safe to show and to give a copy on disk: no folders, no characters a file
/// system refuses, and none of the invisible ones that make a program's name read like a text file's.
pub fn clean_name(name: &str, kind: &str) -> String {
    let invisible =
        |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let swapped: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|&c| !c.is_control() && !invisible(c))
        .map(|c| if "<>:\"|?*,".contains(c) { '_' } else { c })
        .collect();
    let trimmed = swapped.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        let ext = match kind {
            "image/jpeg" => Some("jpg"),
            _ => mime_guess::get_mime_extensions_str(kind).and_then(|all| all.first().copied()),
        };
        return ext.map_or_else(|| "file".into(), |e| format!("file.{e}"));
    }
    // Shortened before the extension, which says what the file is.
    let (stem, ext) = match trimmed.rsplit_once('.') {
        Some((stem, ext)) if ext.chars().count() <= 10 => (stem, format!(".{ext}")),
        _ => (trimmed, String::new()),
    };
    let stem: String = stem.chars().take(MAX_NAME_CHARS - ext.chars().count()).collect();
    let stem = stem.trim_end();
    let first = stem.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let guard = if crate::backup::RESERVED.contains(&first.as_str()) { "_" } else { "" };
    format!("{guard}{stem}{ext}")
}

/// What kind of file it is: by its name, else by what the page said it was.
fn mime_of(name: &str, said: &str) -> String {
    if let Some(known) = mime_guess::from_path(name).first_raw() {
        return known.to_string();
    }
    let plausible = said.len() <= 100
        && said.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        && said.chars().all(|c| c.is_ascii_alphanumeric() || "/.+-".contains(c));
    if plausible {
        said.to_ascii_lowercase()
    } else {
        "application/octet-stream".into()
    }
}

/// Write `bytes` into the folder and have `record` note them down. `record` is given their hash, which
/// names the file, and what puts the file in its place.
fn store<T>(
    home: &Path,
    bytes: &[u8],
    record: impl FnOnce(&str, &dyn Fn() -> std::io::Result<()>) -> crate::db::DbResult<T>,
) -> Result<T> {
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "a file over {} MB can't be attached", MAX_BYTES / (1024 * 1024));
    let sha: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let folder = dir(home);
    std::fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    let target = folder.join(&sha);
    // Written under another name and renamed, so a file named after its content always holds it.
    // Not at all when the file is there already (the same picture pasted twice): a file is named after
    // what it holds, so writing it again would only be a copy of up to 50 MB thrown away.
    let partial = folder.join(format!("{}.partial", uuid::Uuid::new_v4().simple()));
    let written = !target.is_file();
    if written {
        std::fs::write(&partial, bytes).context("writing the file")?;
    }
    let recorded = record(&sha, &|| {
        if target.is_file() {
            return Ok(());
        }
        if !written {
            // It was there a moment ago and was removed since (see `drop_unused`): write it now.
            std::fs::write(&partial, bytes)?;
        }
        std::fs::rename(&partial, &target)
    });
    let _ = std::fs::remove_file(&partial); // gone already if it was renamed
    Ok(recorded?)
}

/// Attach a file to the note `item_id`.
pub fn add(db: &Db, home: &Path, item_id: &str, name: &str, kind: &str, bytes: &[u8]) -> Result<Attachment> {
    let name = clean_name(name, kind);
    let mime = mime_of(&name, kind);
    store(home, bytes, |sha, place| db.add_attachment(item_id, &name, &mime, bytes.len(), sha, place))
}

/// Take in a file of an export, keeping the id the notes' text refers to it by.
#[allow(clippy::too_many_arguments)]
pub fn bring_in(db: &Db, home: &Path, id: &str, item_id: &str, name: &str, kind: &str, bytes: &[u8]) -> Result<()> {
    let name = clean_name(name, kind);
    let mime = mime_of(&name, kind);
    store(home, bytes, |sha, place| db.import_attachment(id, item_id, &name, &mime, bytes.len(), sha, place))
}

/// Whether the app has the attachment `id`, file and all.
pub fn is_here(db: &Db, home: &Path, id: &str) -> bool {
    matches!(db.attachment(id), Ok(Some(a)) if locate(home, &a.sha256).is_some())
}

/// The file on disk: the app's own, or a backup's name for it (after an older copy of the notes was
/// put back, which can list files removed since).
pub fn locate(home: &Path, sha: &str) -> Option<PathBuf> {
    [dir(home), backup_dir(home)].into_iter().map(|d| d.join(sha)).find(|p| p.is_file())
}

/// Remove the files nothing leads back to any more. Called after something was removed for good.
pub fn drop_unused(db: &Db, home: &Path) -> Result<usize> {
    Ok(db.drop_unused_attachments(|a, shared| {
        if !shared {
            let _ = std::fs::remove_file(dir(home).join(&a.sha256));
        }
        let _ = remove_tree(&opened_dir(home).join(&a.id));
    })?)
}

/// Remove every file, when the notes are erased.
pub fn remove_all(home: &Path) -> Result<()> {
    let mut result = Ok(());
    for folder in [dir(home), opened_dir(home)] {
        let removed = remove_tree(&folder).with_context(|| format!("removing {}", folder.display()));
        result = result.and(removed);
    }
    result
}

/// `remove_dir_all`, for a folder that may hold the read-only copies, and carrying on past what
/// can't be removed (the first such failure is returned). A missing folder is fine.
pub(crate) fn remove_tree(path: &Path) -> std::io::Result<()> {
    let mut failed = None;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries {
            let removed = entry.and_then(|entry| {
                if entry.file_type()?.is_dir() {
                    remove_tree(&entry.path())
                } else {
                    make_writable(&entry.path());
                    std::fs::remove_file(entry.path())
                }
            });
            failed = failed.or(removed.err());
        }
    }
    if let Some(e) = failed {
        return Err(e);
    }
    match std::fs::remove_dir(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Windows will not remove a read-only file; elsewhere it is the folder that decides.
pub(crate) fn make_writable(path: &Path) {
    #[cfg(windows)]
    if let Ok(meta) = std::fs::metadata(path) {
        let mut allowed = meta.permissions();
        allowed.set_readonly(false);
        let _ = std::fs::set_permissions(path, allowed);
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Give the backups of the database what they need: a second name (a hard link, which takes no room;
/// a copy where that can't be made) for every file in use, kept for as long as the notes or one of
/// the backups lists it. So a file removed from the app is still there for an older copy of the notes.
pub fn back_up(db: &Db, home: &Path) -> Result<()> {
    let mut wanted = db.attachment_hashes()?;
    let safe = backup_dir(home);
    for sha in &wanted {
        let (from, to) = (dir(home).join(sha), safe.join(sha));
        if to.exists() || !from.is_file() {
            continue;
        }
        std::fs::create_dir_all(&safe).with_context(|| format!("creating {}", safe.display()))?;
        if std::fs::hard_link(&from, &to).is_err() {
            let partial = safe.join(format!("{sha}.partial"));
            std::fs::copy(&from, &partial)?;
            std::fs::rename(&partial, &to)?;
        }
    }
    let Ok(kept) = std::fs::read_dir(&safe) else { return Ok(()) };
    for backup in std::fs::read_dir(crate::backup::backups_dir(home))?.flatten() {
        if crate::backup::is_copy_name(&backup.file_name().to_string_lossy()) {
            // A backup that can't be read stops here: better to keep too much.
            wanted.extend(Db::attachment_hashes_in(&backup.path())?);
        }
    }
    for file in kept.flatten() {
        if !wanted.contains(file.file_name().to_string_lossy().as_ref()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ serving

/// The attachment id a path of the `ui://` protocol asks for, if it asks for an attachment.
pub fn requested(path: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    let rest = decoded.trim_start_matches('/').strip_prefix(URL_PREFIX)?;
    Some(rest.split('/').next().unwrap_or_default().to_string())
}

/// Anything a web view would read as a page or run as script is served as plain text. (SVG stays a
/// picture: in an `<img>` it runs nothing, and it is never opened as a page.)
fn served_type(mime: &str) -> &str {
    let page_or_script = mime.starts_with("text/")
        || mime == "application/xml"
        || mime == "application/xhtml+xml"
        || mime.ends_with("javascript");
    if page_or_script {
        "text/plain; charset=utf-8"
    } else {
        mime
    }
}

/// The most one answer to a `Range` request holds. The whole answer is built in memory, and a player
/// that asks for `bytes=0-` of a long video means "from here, as much as you like": it asks again for the
/// next part when it needs it, so a short answer costs it nothing and keeps the app from reading 50 MB.
const MAX_RANGE_BYTES: u64 = 4 * 1024 * 1024;

/// The part a `Range` header asks of `size` bytes, as first and last, shortened to [`MAX_RANGE_BYTES`].
/// `None`: send all of it.
fn range(header: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = header.strip_prefix("bytes=")?.split_once('-')?;
    let last = size.checked_sub(1)?;
    let (from, to) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(from), Ok(to)) => (from, to.min(last)),
        (Ok(from), Err(_)) if to.is_empty() => (from, last),
        (Err(_), Ok(tail)) if from.is_empty() => (size.saturating_sub(tail), last),
        _ => return None,
    };
    (from <= to).then_some((from, to.min(from.saturating_add(MAX_RANGE_BYTES - 1))))
}

fn respond(status: StatusCode, mime: &str, length: u64) -> tauri::http::response::Builder {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, length)
        // Not kept by the web view: erased files must not live on in its cache.
        .header(header::CACHE_CONTROL, "no-store")
        .header("Content-Security-Policy", "sandbox; default-src 'none'")
        .header("X-Content-Type-Options", "nosniff")
}

fn plain(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    respond(status, "text/plain; charset=utf-8", msg.len() as u64).body(msg.as_bytes().to_vec()).unwrap()
}

/// What [`serve`] read of a file.
struct Piece {
    /// What is sent: nothing for a HEAD.
    body: Vec<u8>,
    /// How long the answer is (a HEAD says so without sending it).
    length: u64,
    /// The part asked for, as first and last byte.
    part: Option<(u64, u64)>,
    /// The whole file's size.
    size: u64,
}

/// Answer a request for one attachment. Players ask for parts of a video or a sound (`Range`).
pub fn serve(db: &Db, home: &Path, id: &str, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return plain(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let Ok(Some(found)) = db.attachment(id) else { return plain(StatusCode::NOT_FOUND, "not found") };
    let asked = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
    let head = request.method() == Method::HEAD;
    let read = || -> std::io::Result<Piece> {
        let path = locate(home, &found.sha256).ok_or(std::io::ErrorKind::NotFound)?;
        let mut file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        let part = asked.and_then(|h| range(h, size));
        let length = part.map_or(size, |(from, to)| to - from + 1);
        let mut body = Vec::new();
        if !head {
            if let Some((from, _)) = part {
                file.seek(SeekFrom::Start(from))?;
            }
            body.reserve_exact(length as usize);
            file.take(length).read_to_end(&mut body)?;
        }
        let length = if head { length } else { body.len() as u64 };
        Ok(Piece { body, length, part, size })
    };
    let Ok(Piece { body, length, part, size }) = read() else { return plain(StatusCode::NOT_FOUND, "the file is missing") };
    let status = if part.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
    let mut answer = respond(status, served_type(&found.mime), length).header(header::ACCEPT_RANGES, "bytes");
    if let Some((from, to)) = part {
        answer = answer.header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{size}"));
    }
    answer.body(body).unwrap()
}

// ------------------------------------------------------------------ opening

/// Whether the app opens a file of this name, or only shows where it is.
pub fn may_open(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| OPENABLE.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
}

/// A copy of the file under its own name, for another program. It is read-only, so that changes
/// aren't saved into a copy the app never reads, and marked as from elsewhere (Windows), so that
/// programs treat it with the caution they give a download.
fn copy_out(home: &Path, attached: &Attachment) -> Result<PathBuf> {
    let source = locate(home, &attached.sha256).context("the file is missing")?;
    let folder = opened_dir(home).join(&attached.id);
    let target = folder.join(clean_name(&attached.name, &attached.mime));
    if std::fs::metadata(&target).is_ok_and(|m| m.len() == attached.size as u64) {
        return Ok(target);
    }
    std::fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    make_writable(&target);
    std::fs::copy(source, &target).context("copying the file")?;
    #[cfg(windows)]
    {
        let mut mark = target.clone().into_os_string();
        mark.push(":Zone.Identifier");
        let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    let mut allowed = std::fs::metadata(&target)?.permissions();
    allowed.set_readonly(true);
    std::fs::set_permissions(&target, allowed)?;
    Ok(target)
}

/// Open the file, or show it in its folder if it is of a kind that is not opened ([`may_open`]).
/// Only for the card, after the user agreed.
pub fn open_outside(home: &Path, attached: &Attachment) -> Result<()> {
    let copy = copy_out(home, attached)?;
    hand_over(&copy, may_open(&attached.name)).context("it could not be opened")
}

#[cfg(windows)]
fn hand_over(path: &Path, open: bool) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer reads its command line itself; a Windows path can't hold a quote mark.
    let select = if open { "" } else { "/select," };
    std::process::Command::new("explorer")
        .raw_arg(format!("{select}\"{}\"", path.display()))
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
fn hand_over(path: &Path, open: bool) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        if !open {
            c.arg("-R");
        }
        c.arg(path);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if open { path } else { path.parent().unwrap_or(path) });
        c
    };
    command.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ItemUpsertInput;

    fn setup() -> (tempfile::TempDir, Db, String) {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&home.path().join("notes.db")).unwrap();
        let note = db.upsert(ItemUpsertInput { body: Some("text".into()), ..Default::default() }).unwrap();
        (home, db, note.id)
    }

    fn get(db: &Db, home: &Path, id: &str, range: Option<&str>) -> Response<Vec<u8>> {
        let mut request = Request::builder().uri(format!("http://ui.localhost/{URL_PREFIX}{id}"));
        if let Some(r) = range {
            request = request.header(header::RANGE, r);
        }
        serve(db, home, id, &request.body(Vec::new()).unwrap())
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(clean_name("holiday photo.JPG", ""), "holiday photo.JPG");
        assert_eq!(clean_name("..\\..\\Windows\\win.ini", ""), "win.ini");
        assert_eq!(clean_name("a:b<c>,d?.txt", ""), "a_b_c__d_.txt");
        assert_eq!(clean_name("invoice\u{202e}fdp.exe", ""), "invoicefdp.exe");
        assert_eq!(clean_name("con.txt", ""), "_con.txt");
        assert_eq!(clean_name(" . ", "image/png"), "file.png");
        assert_eq!(clean_name("", "image/jpeg"), "file.jpg");
        assert_eq!(clean_name("", "nonsense"), "file");
        let long = clean_name(&format!("{}.pdf", "é".repeat(300)), "");
        assert!(long.chars().count() <= MAX_NAME_CHARS && long.ends_with(".pdf"), "{long}");
    }

    #[test]
    fn only_kinds_that_cannot_run_are_opened() {
        for ok in ["a.pdf", "a.PNG", "a.docx", "a.txt", "a.mp4"] {
            assert!(may_open(ok), "{ok}");
        }
        for not in ["a.exe", "a.bat", "a.js", "a.html", "a.svg", "a.lnk", "a.docm", "a.pdf.exe", "pdf", "a"] {
            assert!(!may_open(not), "{not}");
        }
    }

    #[test]
    fn a_file_is_kept_once_and_served_back() {
        let (home, db, note) = setup();
        let a = add(&db, home.path(), &note, "pic.png", "", b"0123456789").unwrap();
        let b = add(&db, home.path(), &note, "same.png", "", b"0123456789").unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(std::fs::read_dir(dir(home.path())).unwrap().count(), 1);

        let all = get(&db, home.path(), &a.id, None);
        assert_eq!(all.status(), 200);
        assert_eq!(all.body(), b"0123456789");
        assert_eq!(all.headers()["content-type"], "image/png");
        assert!(all.headers()["content-security-policy"].to_str().unwrap().starts_with("sandbox"));
        let part = get(&db, home.path(), &a.id, Some("bytes=2-4"));
        assert_eq!((part.status().as_u16(), part.body().as_slice()), (206, &b"234"[..]));
        assert_eq!(part.headers()["content-range"], "bytes 2-4/10");
        assert_eq!(get(&db, home.path(), &a.id, Some("bytes=-3")).body(), b"789");
        assert_eq!(get(&db, home.path(), &a.id, Some("bytes=7-")).body(), b"789");
        assert_eq!(get(&db, home.path(), &a.id, Some("bytes=50-60")).status(), 200);
        assert_eq!(get(&db, home.path(), "nothing", None).status(), 404);
    }

    #[test]
    fn an_answer_to_a_range_request_is_never_longer_than_a_few_megabytes() {
        let (home, db, note) = setup();
        let size = MAX_RANGE_BYTES as usize + 1_000_000;
        let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let a = add(&db, home.path(), &note, "film.mp4", "", &bytes).unwrap();
        let cap = MAX_RANGE_BYTES as usize;

        // "From here to the end", the way a player asks for a film.
        let open = get(&db, home.path(), &a.id, Some("bytes=0-"));
        assert_eq!(open.status(), 206);
        assert_eq!(open.body().as_slice(), &bytes[..cap]);
        assert_eq!(open.headers()["content-length"], cap.to_string().as_str());
        assert_eq!(open.headers()["content-range"], format!("bytes 0-{}/{size}", cap - 1).as_str());
        // ...and it asks again for the rest.
        let rest = get(&db, home.path(), &a.id, Some(&format!("bytes={cap}-")));
        assert_eq!((rest.status().as_u16(), rest.body().as_slice()), (206, &bytes[cap..]));
        // An explicit range that is too long is cut the same way; a short one is as it was.
        let long = get(&db, home.path(), &a.id, Some(&format!("bytes=100-{}", size - 1)));
        assert_eq!(long.body().len(), cap);
        assert_eq!(long.headers()["content-range"], format!("bytes 100-{}/{size}", 100 + cap - 1).as_str());
        assert_eq!(get(&db, home.path(), &a.id, Some("bytes=5-9")).body().as_slice(), &bytes[5..10]);
        assert_eq!(get(&db, home.path(), &a.id, Some("bytes=-4")).body().as_slice(), &bytes[size - 4..]);
        // Without a Range the whole file is sent: nothing is said about asking again.
        assert_eq!(get(&db, home.path(), &a.id, None).body().len(), size);
    }

    #[test]
    fn a_head_request_says_how_long_the_file_is_without_sending_it() {
        let (home, db, note) = setup();
        let a = add(&db, home.path(), &note, "pic.png", "", b"0123456789").unwrap();
        let request = Request::builder()
            .method(Method::HEAD)
            .uri(format!("http://ui.localhost/{URL_PREFIX}{}", a.id))
            .header(header::RANGE, "bytes=2-4")
            .body(Vec::new())
            .unwrap();
        let answer = serve(&db, home.path(), &a.id, &request);
        assert_eq!((answer.status().as_u16(), answer.body().len()), (206, 0));
        assert_eq!(answer.headers()["content-length"], "3");
        assert_eq!(answer.headers()["content-range"], "bytes 2-4/10");
    }

    #[test]
    fn a_file_that_is_already_kept_is_not_written_again() {
        let (home, _db, _note) = setup();
        let folder = dir(home.path());
        let partials = || {
            std::fs::read_dir(&folder)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".partial"))
                .count()
        };
        let keep = |bytes: &[u8]| {
            // `record` runs after the point where a copy would have been written.
            let mut seen = None;
            store(home.path(), bytes, |_, place| {
                seen = Some(partials());
                place().unwrap();
                Ok(())
            })
            .unwrap();
            seen.unwrap()
        };
        assert_eq!(keep(b"new picture"), 1, "a file that is new is written, then put in place");
        assert_eq!(keep(b"new picture"), 0, "the same bytes again need no copy");
        assert_eq!(partials(), 0, "nothing is left behind");

        // The file went (removed for good by someone else) after the check but before the row was written:
        // it is written then, so the record never points at nothing.
        let mut seen = None;
        store(home.path(), b"new picture", |sha, place| {
            std::fs::remove_file(dir(home.path()).join(sha)).unwrap();
            place().unwrap();
            seen = Some(dir(home.path()).join(sha));
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(seen.unwrap()).unwrap(), b"new picture");
        assert_eq!(partials(), 0);
    }

    #[test]
    fn a_page_among_the_files_is_served_as_text() {
        let (home, db, note) = setup();
        for name in ["x.html", "x.js", "x.xml"] {
            let a = add(&db, home.path(), &note, name, "", b"<script>1</script>").unwrap();
            let served = get(&db, home.path(), &a.id, None);
            assert_eq!(served.headers()["content-type"], "text/plain; charset=utf-8", "{name}");
        }
    }

    #[test]
    fn an_attachment_path_is_told_apart_however_it_is_written() {
        assert_eq!(requested("/_attachments/abc"), Some("abc".into()));
        assert_eq!(requested("/_attachments/abc/photo.png"), Some("abc".into()));
        assert_eq!(requested("//%5Fattachments/abc"), Some("abc".into()));
        assert_eq!(requested("/index.html"), None);
        assert_eq!(requested("/features/_attachments/x"), None);
    }

    #[test]
    fn removing_for_good_takes_the_file_and_a_backup_can_still_give_it_back() {
        let (home, db, note) = setup();
        let a = add(&db, home.path(), &note, "a.txt", "", b"keep me").unwrap();
        let backups = crate::backup::backups_dir(home.path());
        crate::backup::run_if_due(&db, &backups, "2026-01-01", 7).unwrap();
        back_up(&db, home.path()).unwrap();

        db.delete(&note).unwrap();
        db.empty_trash().unwrap();
        assert_eq!(drop_unused(&db, home.path()).unwrap(), 1);
        assert!(!dir(home.path()).join(&a.sha256).exists());
        // The day's backup lists it, so its name for the file stays.
        back_up(&db, home.path()).unwrap();
        let older = Db::open(&backups.join("notes-2026-01-01.db")).unwrap();
        assert_eq!(get(&older, home.path(), &a.id, None).body(), b"keep me");

        // Once no backup lists it, that goes too.
        drop(older);
        for entry in std::fs::read_dir(&backups).unwrap().flatten() {
            if entry.path().is_file() {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
        back_up(&db, home.path()).unwrap();
        assert!(locate(home.path(), &a.sha256).is_none());
    }

    #[test]
    fn a_copy_for_another_program_is_read_only_and_goes_with_the_attachment() {
        let (home, db, note) = setup();
        let a = add(&db, home.path(), &note, "report.pdf", "", b"%PDF").unwrap();
        let copy = copy_out(home.path(), &a).unwrap();
        assert_eq!(copy, opened_dir(home.path()).join(&a.id).join("report.pdf"));
        assert!(std::fs::metadata(&copy).unwrap().permissions().readonly());
        assert_eq!(copy_out(home.path(), &a).unwrap(), copy, "a second time");
        remove_all(home.path()).unwrap();
        assert!(!copy.exists() && !dir(home.path()).exists());
        remove_all(home.path()).unwrap();
    }
}
