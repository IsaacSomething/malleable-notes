//! Libraries the user adds to the interface (UI menu, Libraries…).
//!
//! A library is code written by strangers that runs inside the notes page, where it can read and
//! change the notes. So:
//!
//! - only the core downloads one, from the npm registry, and only for the setup screen. The notes
//!   page and the AI have no command for it, and no web view has a route to the network
//!   (`webview_args.rs`);
//! - the user names a package, not a web address, and is shown what it is before adding it;
//! - the download is checked against the registry's checksum, and what was shown is what is added;
//! - nothing updates by itself. The registry is only contacted when the user asks;
//! - the record of what was added (`libraries.json`, with a fingerprint of every file) is kept in
//!   the app's home folder, not in the interface folder, so page code can neither rewrite it nor
//!   put anything into the names the app later sends to the registry.
//!
//! The files go in the interface folder under `vendor/<name>/` and are versioned like the rest of
//! it. That folder is the truth about what is installed: after an undo or a restore, the record is
//! matched against whatever files are there.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};

use crate::jail;
use crate::state::AppState;

/// The record of what was added, in the app's home folder.
const LEDGER: &str = "libraries.json";
/// The list the AI reads, in the interface folder.
pub const NOTES_FOR_AI: &str = "vendor/LIBRARIES.md";
/// Part of the app, not something the user added.
const BUILT_IN: &str = "vendor/alpine.min.js";

const MAX_METADATA_BYTES: usize = 40 * 1024 * 1024;
const MAX_TARBALL_BYTES: usize = 60 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 400 * 1024 * 1024;
const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
/// Everything one library puts into the interface folder, whose history keeps every version.
const MAX_ADDED_BYTES: usize = 8 * 1024 * 1024;

// ---------------------------------------------------------------- what is stored

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An ES module: loaded with `import`.
    Module,
    /// A classic script that defines a global: loaded with `<script src>`.
    Script,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileMark {
    path: String,
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Release {
    version: String,
    added_at: String,
    #[serde(default)]
    license: String,
    /// What the page loads, e.g. `vendor/three/build/three.module.js`.
    entry: String,
    kind: Kind,
    #[serde(default)]
    style: Option<String>,
    files: Vec<FileMark>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    name: String,
    /// Every version that was added, oldest first, so that an undo is recognised.
    releases: Vec<Release>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    libraries: Vec<Record>,
}

fn load(home: &Path) -> Result<Ledger> {
    match std::fs::read(home.join(LEDGER)) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{LEDGER} is damaged")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ledger::default()),
        Err(e) => Err(e).with_context(|| format!("cannot read {LEDGER}")),
    }
}

fn save(home: &Path, ledger: &Ledger) -> Result<()> {
    let tmp = home.join(format!("{LEDGER}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(ledger)?)?;
    std::fs::rename(&tmp, home.join(LEDGER))?;
    Ok(())
}

fn fingerprint(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn read_in_ui(ui_dir: &Path, rel: &str) -> Option<Vec<u8>> {
    std::fs::read(jail::resolve(ui_dir, rel).ok()?).ok()
}

// ---------------------------------------------------------------- what is installed

#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub added_at: String,
    pub license: String,
    pub entry: String,
    pub kind: Kind,
    pub style: Option<String>,
    pub bytes: u64,
    /// The files are no longer what was downloaded.
    pub changed: bool,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub libraries: Vec<Installed>,
    /// Files in `vendor/` that did not come from this screen.
    pub other_files: Vec<String>,
}

/// The version of `record` that is in the interface folder now, if any of it is.
fn present(ui_dir: &Path, record: &Record) -> Option<Installed> {
    let matches = |r: &Release| {
        r.files
            .iter()
            .all(|f| read_in_ui(ui_dir, &f.path).is_some_and(|b| fingerprint(&b) == f.sha256))
    };
    let (release, changed) = match record.releases.iter().rev().find(|r| matches(r)) {
        Some(r) => (r, false),
        None => {
            let anything_left = record
                .releases
                .iter()
                .flat_map(|r| &r.files)
                .any(|f| read_in_ui(ui_dir, &f.path).is_some());
            if !anything_left {
                return None; // removed, or undone
            }
            (record.releases.last()?, true)
        }
    };
    Some(Installed {
        name: record.name.clone(),
        version: release.version.clone(),
        added_at: release.added_at.clone(),
        license: release.license.clone(),
        entry: release.entry.clone(),
        kind: release.kind,
        style: release.style.clone(),
        bytes: release.files.iter().map(|f| f.bytes).sum(),
        changed,
    })
}

pub fn overview(ui_dir: &Path, home: &Path) -> Result<Overview> {
    let ledger = load(home)?;
    let mut libraries = Vec::new();
    let mut accounted: BTreeSet<String> = [BUILT_IN, NOTES_FOR_AI].iter().map(|p| p.to_lowercase()).collect();
    for record in &ledger.libraries {
        if let Some(installed) = present(ui_dir, record) {
            accounted.extend(record.releases.iter().flat_map(|r| &r.files).map(|f| f.path.to_lowercase()));
            libraries.push(installed);
        }
    }
    libraries.sort_by(|a, b| a.name.cmp(&b.name));
    let other_files = jail::list_files(ui_dir)?
        .into_iter()
        .map(|f| f.path)
        .filter(|p| p.to_lowercase().starts_with("vendor/") && !accounted.contains(&p.to_lowercase()))
        .collect();
    Ok(Overview { libraries, other_files })
}

/// Whether `norm` (a normalised path) is a file the app put there: an AI may not change it, and has
/// nothing to gain from reading it.
pub fn is_managed(ui_dir: &Path, home: &Path, norm: &str) -> bool {
    if !norm.to_ascii_lowercase().starts_with("vendor/") {
        return false;
    }
    let Ok(ledger) = load(home) else { return false };
    let listed = ledger
        .libraries
        .iter()
        .flat_map(|r| &r.releases)
        .flat_map(|r| &r.files)
        .any(|f| f.path.eq_ignore_ascii_case(norm));
    listed && jail::resolve(ui_dir, norm).is_ok_and(|p| p.is_file())
}

/// What the AI is told about the libraries (`vendor/LIBRARIES.md`).
fn notes_for_ai(libraries: &[Installed]) -> String {
    let mut out = String::from(
        "# Libraries the user added\n\n\
         The app writes this file (UI menu, Libraries…). Do not edit it or the libraries it lists, and do not\n\
         open their files: they are large and reading them will not help. You can't add a library yourself;\n\
         ask the user to add it from that menu.\n",
    );
    for l in libraries {
        out.push_str(&format!("\n## {} {}\n\n", l.name, l.version));
        match l.kind {
            Kind::Module => out.push_str(&format!(
                "An ES module. Load it with:\n\n    const lib = await import('/{}');\n",
                l.entry
            )),
            Kind::Script => out.push_str(&format!(
                "A classic script that defines a global. Load it before the code that uses it:\n\n    <script src=\"/{}\"></script>\n",
                l.entry
            )),
        }
        if let Some(style) = &l.style {
            out.push_str(&format!("\nIts stylesheet:\n\n    <link rel=\"stylesheet\" href=\"/{style}\">\n"));
        }
    }
    out
}

fn write_notes_for_ai(ui_dir: &Path, home: &Path) -> Result<()> {
    let libraries = overview(ui_dir, home)?.libraries;
    let path = jail::resolve(ui_dir, NOTES_FOR_AI)?;
    if libraries.is_empty() {
        let _ = std::fs::remove_file(path);
    } else {
        std::fs::create_dir_all(path.parent().context("vendor folder")?)?;
        std::fs::write(path, notes_for_ai(&libraries))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- adding and removing

/// A library that has been downloaded and checked, waiting for the user to say yes.
#[derive(Debug)]
pub struct Prepared {
    pub name: String,
    pub version: String,
    license: String,
    /// Paths inside the package.
    entry: String,
    kind: Kind,
    style: Option<String>,
    files: BTreeMap<String, Vec<u8>>,
}

fn delete_files(ui_dir: &Path, record: &Record) -> Result<()> {
    let paths: BTreeSet<&String> = record.releases.iter().flat_map(|r| &r.files).map(|f| &f.path).collect();
    for rel in paths {
        let path = jail::resolve(ui_dir, rel)?;
        if !path.is_file() {
            continue;
        }
        std::fs::remove_file(&path)?;
        // Take the emptied folders with it, up to (not including) the interface folder.
        let mut dir = path.parent();
        for _ in 0..rel.matches('/').count() {
            let Some(d) = dir else { break };
            if std::fs::remove_dir(d).is_err() {
                break; // not empty
            }
            dir = d.parent();
        }
    }
    Ok(())
}

/// Put a prepared library into the interface folder and record it. Returns the version's summary.
fn write_release(ui_dir: &Path, home: &Path, p: Prepared) -> Result<String> {
    let mut ledger = load(home)?;
    let folder = format!("vendor/{}", p.name);
    let at = ledger.libraries.iter().position(|r| r.name == p.name);
    let before = at.and_then(|i| present(ui_dir, &ledger.libraries[i]));
    if before.is_none() && jail::resolve(ui_dir, &folder)?.exists() {
        bail!("there is already something at {folder} that wasn't added from this screen. Move it away first.");
    }
    let mut files = Vec::new();
    for (inside, bytes) in &p.files {
        let rel = jail::normalize(&format!("{folder}/{inside}"))?;
        files.push((rel, bytes));
    }
    if let Some(i) = at {
        delete_files(ui_dir, &ledger.libraries[i])?;
    }
    let mut marks = Vec::new();
    for (rel, bytes) in files {
        let path = jail::resolve(ui_dir, &rel)?;
        std::fs::create_dir_all(path.parent().context("library folder")?)?;
        std::fs::write(&path, bytes)?;
        marks.push(FileMark { path: rel, sha256: fingerprint(bytes), bytes: bytes.len() as u64 });
    }
    let release = Release {
        version: p.version.clone(),
        added_at: chrono::Utc::now().to_rfc3339(),
        license: p.license,
        entry: format!("{folder}/{}", p.entry),
        kind: p.kind,
        style: p.style.map(|s| format!("{folder}/{s}")),
        files: marks,
    };
    let i = at.unwrap_or_else(|| {
        ledger.libraries.push(Record { name: p.name.clone(), releases: Vec::new() });
        ledger.libraries.len() - 1
    });
    let releases = &mut ledger.libraries[i].releases;
    releases.retain(|r| r.version != release.version);
    releases.push(release);
    save(home, &ledger)?;
    write_notes_for_ai(ui_dir, home)?;
    Ok(match before {
        Some(old) if old.version != p.version => {
            format!("[library] Changed {} from {} to {}", p.name, old.version, p.version)
        }
        _ => format!("[library] Added {} {}", p.name, p.version),
    })
}

fn delete_release(ui_dir: &Path, home: &Path, name: &str) -> Result<String> {
    let ledger = load(home)?;
    let record = ledger.libraries.iter().find(|r| r.name == name).context("that library is not installed")?;
    delete_files(ui_dir, record)?;
    write_notes_for_ai(ui_dir, home)?;
    Ok(format!("[library] Removed {name}"))
}

/// Add (or change the version of) a library, as one version of the interface.
pub fn install(state: &AppState, prepared: Prepared) -> Result<()> {
    state.snapshots.with_lock(|s| {
        let summary = write_release(state.ui_dir(), &state.paths.home, prepared)?;
        s.commit_locked(&summary)
    })?;
    state.changed();
    Ok(())
}

/// Remove a library, as one version of the interface (so it can be undone).
pub fn remove(state: &AppState, name: &str) -> Result<()> {
    state.snapshots.with_lock(|s| {
        let summary = delete_release(state.ui_dir(), &state.paths.home, name)?;
        s.commit_locked(&summary)
    })?;
    state.changed();
    Ok(())
}

// ---------------------------------------------------------------- the registry

/// Where packages are looked up.
pub struct Registry {
    packages: String,
    downloads: String,
}

impl Registry {
    pub fn configured() -> Self {
        // Debug builds only: the end-to-end tests stand in their own registry.
        if cfg!(debug_assertions) {
            if let Ok(url) = std::env::var("MALLEABLE_NOTES_REGISTRY") {
                let url = url.trim_end_matches('/').to_string();
                return Registry { downloads: url.clone(), packages: url };
            }
        }
        Registry {
            packages: "https://registry.npmjs.org".into(),
            downloads: "https://api.npmjs.org".into(),
        }
    }
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("malleable-notes")
        .build()?)
}

/// The body of an answer, or `None` for "not found". Never more than `cap` bytes.
async fn fetch(request: reqwest::RequestBuilder, cap: usize) -> Result<Option<Vec<u8>>> {
    let mut response = request.send().await.context("could not reach the package registry")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        bail!("the package registry answered {}", response.status());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.context("the download was interrupted")? {
        if body.len() + chunk.len() > cap {
            bail!("it is too large to add");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

async fn fetch_json(request: reqwest::RequestBuilder) -> Result<Option<Value>> {
    match fetch(request, MAX_METADATA_BYTES).await? {
        Some(body) => Ok(Some(serde_json::from_slice(&body).context("the package registry sent something unreadable")?)),
        None => Ok(None),
    }
}

/// npm's rules for names, which also keep a name from being a path or a web address.
pub fn valid_name(name: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['.', '_'])
            && !s.ends_with('.')
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    let shape = match name.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/').is_some_and(|(scope, rest)| part(scope) && part(rest)),
        None => part(name),
    };
    shape
        && name.len() <= 214
        && !name.eq_ignore_ascii_case("alpine.min.js")
        && !name.eq_ignore_ascii_case("LIBRARIES.md")
        && jail::normalize(&format!("vendor/{name}")).is_ok()
}

fn valid_version(v: &str) -> bool {
    v.len() <= 80
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
}

#[derive(Debug, Clone, Serialize)]
pub struct Advisory {
    pub title: String,
    pub severity: String,
    pub url: String,
}

/// Known security problems in these exact versions. `None` when that could not be asked.
async fn advisories(
    client: &reqwest::Client,
    registry: &Registry,
    versions: &[(String, String)],
) -> Option<BTreeMap<String, Vec<Advisory>>> {
    if versions.is_empty() {
        return Some(BTreeMap::new());
    }
    let body: serde_json::Map<String, Value> =
        versions.iter().map(|(n, v)| (n.clone(), json!([v]))).collect();
    let url = format!("{}/-/npm/v1/security/advisories/bulk", registry.packages);
    let answer = fetch_json(client.post(url).json(&body)).await.ok()??;
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
    Some(
        answer
            .as_object()?
            .iter()
            .map(|(name, list)| {
                let found = list.as_array().map(Vec::as_slice).unwrap_or_default();
                let found = found
                    .iter()
                    .map(|a| Advisory { title: text(a, "title"), severity: text(a, "severity"), url: text(a, "url") })
                    .collect();
                (name.clone(), found)
            })
            .collect(),
    )
}

/// What the screen shows about a package before it is added.
#[derive(Debug, Serialize)]
pub struct Info {
    pub name: String,
    pub version: String,
    pub description: String,
    pub license: String,
    pub publisher: String,
    pub released: String,
    pub first_released: String,
    pub weekly_downloads: Option<u64>,
    /// `None`: could not be checked.
    pub advisories: Option<Vec<Advisory>>,
    /// The version in the app now.
    pub installed: Option<String>,
    /// What would be added, and how large it is.
    pub files: Vec<String>,
    pub bytes: usize,
    /// Why it can't be added.
    pub problem: Option<String>,
}

fn license_of(manifest: &Value) -> String {
    let l = &manifest["license"];
    l.as_str().or_else(|| l["type"].as_str()).unwrap_or_default().to_string()
}

fn publisher_of(manifest: &Value) -> String {
    let user = &manifest["_npmUser"];
    // A package published by an automated build names the build service: name its owners instead.
    if user.get("trustedPublisher").is_none() {
        if let Some(name) = user["name"].as_str() {
            return name.to_string();
        }
    }
    let owners: Vec<&str> = manifest["maintainers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m["name"].as_str())
        .take(3)
        .collect();
    owners.join(", ")
}

/// Look a package up, download its newest version and work out what would be added.
pub async fn look_up(
    registry: &Registry,
    name: &str,
    installed: Option<String>,
) -> Result<(Info, Option<Prepared>)> {
    let name = name.trim();
    if !valid_name(name) {
        bail!("That isn't a package name. Type the name as npm spells it, such as three or chart.js.");
    }
    let client = client()?;
    let packument = fetch_json(client.get(format!("{}/{name}", registry.packages)))
        .await?
        .with_context(|| format!("There is no package called {name} on npm."))?;
    let version = packument["dist-tags"]["latest"].as_str().unwrap_or_default().to_string();
    if !valid_version(&version) {
        bail!("{name} has no released version.");
    }
    let manifest = &packument["versions"][&version];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();

    let downloads = format!("{}/downloads/point/last-week/{name}", registry.downloads);
    let weekly_downloads = fetch_json(client.get(downloads)).await.ok().flatten().and_then(|v| v["downloads"].as_u64());
    let advisories = advisories(&client, registry, &[(name.to_string(), version.clone())])
        .await
        .map(|mut all| all.remove(name).unwrap_or_default());

    let mut info = Info {
        name: name.to_string(),
        version: version.clone(),
        description: text(&manifest["description"]),
        license: license_of(manifest),
        publisher: publisher_of(manifest),
        released: text(&packument["time"][&version]),
        first_released: text(&packument["time"]["created"]),
        weekly_downloads,
        advisories,
        installed,
        files: Vec::new(),
        bytes: 0,
        problem: None,
    };
    match prepare(&client, registry, name, &version, manifest).await {
        Ok(p) => {
            info.files = p.files.keys().cloned().collect();
            info.bytes = p.files.values().map(Vec::len).sum();
            Ok((info, Some(p)))
        }
        Err(e) => {
            info.problem = Some(format!("{e:#}"));
            Ok((info, None))
        }
    }
}

async fn prepare(
    client: &reqwest::Client,
    registry: &Registry,
    name: &str,
    version: &str,
    manifest: &Value,
) -> Result<Prepared> {
    let url = manifest["dist"]["tarball"].as_str().context("the registry lists no download for it")?;
    if !url.starts_with(&format!("{}/", registry.packages)) {
        bail!("its download is not on the package registry");
    }
    let integrity = manifest["dist"]["integrity"].as_str().context("the registry has no checksum for it")?;
    let tarball = fetch(client.get(url), MAX_TARBALL_BYTES).await?.context("the download is missing")?;
    check_integrity(&tarball, integrity)?;
    let (name, version) = (name.to_string(), version.to_string());
    tauri::async_runtime::spawn_blocking(move || bundle(&name, &version, &tarball))
        .await
        .map_err(|e| anyhow!("the task did not finish: {e}"))?
}

fn check_integrity(bytes: &[u8], integrity: &str) -> Result<()> {
    let expected = integrity
        .split_whitespace()
        .find_map(|part| part.strip_prefix("sha512-"))
        .context("the registry has no SHA-512 checksum for it")?;
    let actual = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
    if actual != expected {
        bail!("the download does not match the registry's checksum, so it was thrown away");
    }
    Ok(())
}

/// The source files of an npm tarball, by their path inside the package.
fn unpack(tarball: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let plain = flate2::read::GzDecoder::new(tarball).take(MAX_UNPACKED_BYTES);
    let mut archive = tar::Archive::new(plain);
    let mut files = BTreeMap::new();
    for entry in archive.entries().context("the download is not a package")? {
        let mut entry = entry.context("the download is damaged")?;
        if !entry.header().entry_type().is_file() || entry.size() > MAX_SOURCE_BYTES {
            continue;
        }
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        // Everything is inside one folder (usually "package/").
        let Some((_, inside)) = path.split_once('/') else { continue };
        let Ok(inside) = jail::normalize(inside) else { continue };
        let lower = inside.to_ascii_lowercase();
        let wanted = [".js", ".mjs", ".css", ".json"].iter().any(|e| lower.ends_with(e))
            || lower.starts_with("license");
        if !wanted {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).context("the download is damaged")?;
        files.insert(inside, bytes);
    }
    Ok(files)
}

/// Choose what to add from a package: its browser-ready file, whatever that file loads from the
/// package itself, its stylesheet and its licence.
fn bundle(name: &str, version: &str, tarball: &[u8]) -> Result<Prepared> {
    let mut all = unpack(tarball)?;
    let manifest: Value = serde_json::from_slice(all.get("package.json").context("it has no package.json")?)
        .context("its package.json is unreadable")?;
    let (entry, kind) = pick_entry(&manifest, &all)?;
    let mut wanted: BTreeSet<String> = match kind {
        Kind::Module => follow_imports(&entry, &all)?,
        Kind::Script => [entry.clone()].into(),
    };
    let style = manifest["style"]
        .as_str()
        .map(|s| s.trim_start_matches("./").to_string())
        .filter(|s| s.ends_with(".css") && all.contains_key(s));
    wanted.extend(style.clone());
    wanted.extend(all.keys().filter(|p| !p.contains('/') && p.to_ascii_lowercase().starts_with("license")).take(1).cloned());
    let files: BTreeMap<String, Vec<u8>> =
        wanted.into_iter().filter_map(|p| all.remove(&p).map(|bytes| (p, bytes))).collect();
    if files.values().map(Vec::len).sum::<usize>() > MAX_ADDED_BYTES {
        bail!("it is too large to add (over {} MB)", MAX_ADDED_BYTES / 1024 / 1024);
    }
    Ok(Prepared {
        name: name.to_string(),
        version: version.to_string(),
        license: license_of(&manifest),
        entry,
        kind,
        style,
        files,
    })
}

/// The target of an `exports` entry, preferring what a browser should use.
fn export_target(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) => Some(s),
        Value::Array(list) => list.iter().find_map(export_target),
        Value::Object(map) => match map.get(".") {
            Some(root) => export_target(root),
            None => ["browser", "import", "default"].iter().find_map(|k| map.get(*k).and_then(export_target)),
        },
        _ => None,
    }
}

fn pick_entry(manifest: &Value, files: &BTreeMap<String, Vec<u8>>) -> Result<(String, Kind)> {
    // The first two exist to say "this is the file for a web page".
    let candidates = [
        manifest["jsdelivr"].as_str(),
        manifest["unpkg"].as_str(),
        export_target(&manifest["exports"]),
        manifest["module"].as_str(),
        manifest["browser"].as_str(),
        manifest["main"].as_str(),
    ];
    for candidate in candidates.into_iter().flatten() {
        let path = candidate.trim_start_matches("./");
        let Some(path) = [path.to_string(), format!("{path}.js")].into_iter().find(|p| files.contains_key(p)) else {
            continue;
        };
        if !path.ends_with(".js") && !path.ends_with(".mjs") {
            continue;
        }
        let scan = scan(&String::from_utf8_lossy(&files[&path]));
        if scan.es_module {
            return Ok((path, Kind::Module));
        }
        if !scan.node_only() {
            return Ok((path, Kind::Script));
        }
    }
    bail!("it has no file that runs in a browser as it comes (it needs a build step)")
}

/// Every file of the package that the module `entry` loads, itself included.
fn follow_imports(entry: &str, files: &BTreeMap<String, Vec<u8>>) -> Result<BTreeSet<String>> {
    let mut seen: BTreeSet<String> = [entry.to_string()].into();
    let mut queue: VecDeque<String> = [entry.to_string()].into();
    while let Some(from) = queue.pop_front() {
        for (spec, dynamic) in scan(&String::from_utf8_lossy(&files[&from])).imports {
            if !spec.starts_with("./") && !spec.starts_with("../") {
                if dynamic {
                    continue; // asked for only in some surroundings
                }
                bail!("it needs another package as well ({spec}), so it can't be added by itself");
            }
            let mut parts: Vec<&str> = from.split('/').collect();
            parts.pop();
            for part in spec.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    p => parts.push(p),
                }
            }
            let target = parts.join("/");
            if !files.contains_key(&target) {
                if dynamic {
                    continue;
                }
                bail!("it needs a build step ({from} loads {spec}, which is not there as written)");
            }
            if seen.insert(target.clone()) {
                queue.push_back(target);
            }
        }
    }
    Ok(seen)
}

// ---------------------------------------------------------------- reading JavaScript

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Word(&'a str),
    Text(&'a str),
    Mark(u8),
}

/// Split JavaScript into words, string literals and punctuation, leaving out comments, regular
/// expressions and the text of templates. Enough to find `import` statements without being fooled
/// by one quoted in a comment.
fn tokens(source: &str) -> Vec<Token<'_>> {
    let b = source.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
    let mut out: Vec<Token> = Vec::new();
    // Open braces inside each `${…}` we are in.
    let mut templates: Vec<u32> = Vec::new();
    let mut i = 0;
    // The text of a template from `i`: stops after the closing backtick or after `${`.
    let template_text = |mut i: usize, templates: &mut Vec<u32>| {
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'`' => return i + 1,
                b'$' if b.get(i + 1) == Some(&b'{') => {
                    templates.push(0);
                    return i + 2;
                }
                _ => i += 1,
            }
        }
        i
    };
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = source[i + 2..].find("*/").map_or(b.len(), |end| i + 2 + end + 2);
        } else if c == b'"' || c == b'\'' {
            let start = i + 1;
            i = start;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            out.push(Token::Text(source.get(start..i.min(b.len())).unwrap_or_default()));
            i += 1;
        } else if c == b'`' {
            i = template_text(i + 1, &mut templates);
            out.push(Token::Text(""));
        } else if c == b'/' && regex_may_start(out.last()) {
            let mut class = false;
            i += 1;
            while i < b.len() && b[i] != b'\n' && (class || b[i] != b'/') {
                match b[i] {
                    b'\\' => i += 1,
                    b'[' => class = true,
                    b']' => class = false,
                    _ => {}
                }
                i += 1;
            }
            i += 1;
            out.push(Token::Text(""));
        } else if word(c) {
            let start = i;
            while i < b.len() && word(b[i]) {
                i += 1;
            }
            out.push(Token::Word(&source[start..i]));
        } else {
            i += 1;
            match (c, templates.last_mut()) {
                (b'{', Some(depth)) => *depth += 1,
                (b'}', Some(0)) => {
                    templates.pop();
                    i = template_text(i, &mut templates);
                    continue;
                }
                (b'}', Some(depth)) => *depth -= 1,
                _ => {}
            }
            out.push(Token::Mark(c));
        }
    }
    out
}

/// Whether a `/` here begins a regular expression (rather than dividing).
fn regex_may_start(before: Option<&Token>) -> bool {
    match before {
        None => true,
        Some(Token::Mark(c)) => !matches!(c, b')' | b']'),
        Some(Token::Word(w)) => matches!(
            *w,
            "return" | "typeof" | "instanceof" | "in" | "of" | "new" | "delete" | "void" | "throw" | "case" | "do"
                | "else" | "yield" | "await"
        ),
        Some(Token::Text(_)) => false,
    }
}

#[derive(Debug, Default)]
struct Scan {
    es_module: bool,
    /// What it loads, and whether that is a dynamic `import()`.
    imports: Vec<(String, bool)>,
    common_js: bool,
    knows_the_web: bool,
}

impl Scan {
    /// Written for Node only: it would fail on its first line in a page.
    fn node_only(&self) -> bool {
        self.common_js && !self.knows_the_web
    }
}

fn scan(source: &str) -> Scan {
    use Token::{Mark, Text, Word};
    let t = tokens(source);
    let mut out = Scan::default();
    for i in 0..t.len() {
        let Word(word) = t[i] else { continue };
        let property = i > 0 && t[i - 1] == Mark(b'.');
        let next = t.get(i + 1);
        match word {
            "from" if !property => {
                if let Some(Text(spec)) = next {
                    out.es_module = true;
                    out.imports.push((spec.to_string(), false));
                }
            }
            "import" if !property => match next {
                Some(Text(spec)) => {
                    out.es_module = true;
                    out.imports.push((spec.to_string(), false));
                }
                Some(Mark(b'(')) => {
                    if let Some(Text(spec)) = t.get(i + 2) {
                        out.imports.push((spec.to_string(), true));
                    }
                }
                Some(Mark(b'{' | b'*' | b'.') | Word(_)) => out.es_module = true,
                _ => {}
            },
            "export" if !property => {
                if !matches!(next, Some(Mark(b':' | b'(' | b'=' | b',' | b'}')) | None) {
                    out.es_module = true;
                }
            }
            "require" if !property && next == Some(&Mark(b'(')) => out.common_js = true,
            "module" if !property && next == Some(&Mark(b'.')) => out.common_js = true,
            "exports" if !property && next == Some(&Mark(b'.')) => out.common_js = true,
            "window" | "globalThis" | "self" | "define" => out.knows_the_web = true,
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------- looking for newer versions

#[derive(Debug, Serialize)]
pub struct Update {
    pub name: String,
    pub current: String,
    pub latest: Option<String>,
    /// Known security problems in the version in the app. `None`: could not be checked.
    pub advisories: Option<Vec<Advisory>>,
    pub error: Option<String>,
}

pub async fn check_updates(registry: &Registry, installed: &[Installed]) -> Result<Vec<Update>> {
    let client = client()?;
    let versions: Vec<(String, String)> = installed
        .iter()
        .filter(|l| valid_name(&l.name))
        .map(|l| (l.name.clone(), l.version.clone()))
        .collect();
    let warnings = advisories(&client, registry, &versions).await;
    let mut out = Vec::new();
    for (name, current) in versions {
        let answer = fetch_json(client.get(format!("{}/{name}/latest", registry.packages))).await;
        let (latest, error) = match answer {
            Ok(Some(v)) => (v["version"].as_str().filter(|v| valid_version(v)).map(str::to_string), None),
            Ok(None) => (None, Some("it is no longer on npm".to_string())),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let advisories = warnings.as_ref().map(|w| w.get(&name).cloned().unwrap_or_default());
        out.push(Update { name, current, latest, advisories, error });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        list.iter().map(|(p, s)| (p.to_string(), s.as_bytes().to_vec())).collect()
    }

    fn tarball(list: &[(&str, &str)]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for (path, text) in list {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, format!("package/{path}"), text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    /// The shape of three.js: an ES module split over two files, with import examples in comments.
    const LIKE_THREE: &[(&str, &str)] = &[
        ("package.json", r#"{"name":"three","license":"MIT","exports":{".":{"import":"./build/three.module.js","require":"./build/three.cjs"}}}"#),
        ("build/three.module.js", "import { Core } from './three.core.js';\nexport * from \"./three.core.js\";\nexport { Core };\n"),
        ("build/three.core.js", "/**\n * import { Controls } from 'three/addons/Controls.js';\n */\nconst Core = 1; // from 'nowhere'\nexport { Core };\n"),
        ("build/three.cjs", "module.exports = 1;"),
        ("LICENSE", "MIT"),
    ];

    fn prepared(list: &[(&str, &str)], version: &str) -> Prepared {
        bundle("three", version, &tarball(list)).unwrap()
    }

    #[test]
    fn a_package_name_is_not_a_path_or_an_address() {
        for ok in ["three", "chart.js", "lodash-es", "@kurkle/color", "JSONStream"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "", "..", "a/b", "../x", "https://evil.example/x.js", "x?y", "@scope", "@/x", ".hidden", "_x", "con",
            "alpine.min.js", "libraries.md", "a b",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn imports_are_found_but_not_ones_only_quoted_in_comments_or_strings() {
        let s = scan(concat!(
            "// import a from 'line';\n/* export * from \"block\" */\n",
            "const s = \"import x from 'string'\", t = `import y from 'template' ${ {a: 1}.a } from 'x'`;\n",
            "const re = /from \"regex\"\\/*/g;\n",
            "import{a as b}from\"./min.js\";export{b};const l = () => import('./later.js');\n",
        ));
        assert!(s.es_module);
        assert_eq!(s.imports, [("./min.js".to_string(), false), ("./later.js".to_string(), true)]);
        // A browser script that also supports Node is a script.
        let umd = scan("(function(g,f){typeof exports=='object'?module.exports=f(require('x')):define.amd?define(f):g.X=f()})(this)");
        assert!(!umd.es_module && !umd.node_only());
        assert!(scan("const a = require('a'); module.exports = a;").node_only());
    }

    #[test]
    fn a_split_module_brings_both_files_and_its_licence() {
        let p = prepared(LIKE_THREE, "0.1.0");
        assert_eq!(p.kind, Kind::Module);
        assert_eq!(p.entry, "build/three.module.js");
        assert_eq!(p.files.keys().collect::<Vec<_>>(), ["LICENSE", "build/three.core.js", "build/three.module.js"]);
    }

    #[test]
    fn the_file_meant_for_web_pages_is_preferred() {
        // The shape of Chart.js: the module needs another package, the browser file does not.
        let manifest = json!({ "jsdelivr": "./dist/x.umd.js", "module": "./dist/x.js" });
        let f = files(&[("dist/x.js", "import c from '@kurkle/color'; export default c;"), ("dist/x.umd.js", "window.X = 1;")]);
        assert_eq!(pick_entry(&manifest, &f).unwrap(), ("dist/x.umd.js".to_string(), Kind::Script));
    }

    #[test]
    fn what_cannot_run_in_a_browser_is_refused() {
        let module = files(&[("a.js", "import c from 'other'; export default c;")]);
        assert!(follow_imports("a.js", &module).unwrap_err().to_string().contains("another package"));
        let node = files(&[("index.js", "module.exports = require('./lib');")]);
        assert!(pick_entry(&json!({ "main": "index.js" }), &node).is_err());
    }

    #[test]
    fn a_download_that_does_not_match_its_checksum_is_refused() {
        let data = tarball(LIKE_THREE);
        let right = format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&data)));
        assert!(check_integrity(&data, &right).is_ok());
        assert!(check_integrity(b"something else", &right).is_err());
        assert!(check_integrity(&data, "sha1-abc").is_err());
    }

    #[test]
    fn adding_changing_undoing_and_removing_are_all_recognised() {
        let (ui, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ui, home) = (ui.path(), home.path());
        std::fs::create_dir_all(ui.join("vendor")).unwrap();
        std::fs::write(ui.join(BUILT_IN), "alpine").unwrap();
        let entry = "vendor/three/build/three.module.js";

        assert_eq!(write_release(ui, home, prepared(LIKE_THREE, "0.1.0")).unwrap(), "[library] Added three 0.1.0");
        let seen = overview(ui, home).unwrap();
        assert_eq!((seen.libraries[0].version.as_str(), seen.libraries[0].changed), ("0.1.0", false));
        assert!(seen.other_files.is_empty(), "{:?}", seen.other_files);
        assert!(std::fs::read_to_string(ui.join(NOTES_FOR_AI)).unwrap().contains(&format!("import('/{entry}')")));
        assert!(is_managed(ui, home, entry) && !is_managed(ui, home, BUILT_IN));
        let first = std::fs::read(ui.join(entry)).unwrap();

        let mut newer: Vec<(&str, &str)> = LIKE_THREE.to_vec();
        newer[1].1 = "export const two = 2;\n";
        let summary = write_release(ui, home, prepared(&newer, "0.2.0")).unwrap();
        assert_eq!(summary, "[library] Changed three from 0.1.0 to 0.2.0");
        // The second version no longer loads the core file, which therefore goes.
        assert!(!ui.join("vendor/three/build/three.core.js").exists());
        assert_eq!(overview(ui, home).unwrap().libraries[0].version, "0.2.0");

        // An undo brings the first version's files back: it is that version again, not "changed".
        std::fs::write(ui.join(entry), &first).unwrap();
        let core = LIKE_THREE[2].1;
        std::fs::write(ui.join("vendor/three/build/three.core.js"), core).unwrap();
        let seen = overview(ui, home).unwrap();
        assert_eq!((seen.libraries[0].version.as_str(), seen.libraries[0].changed), ("0.1.0", false));

        // Anything else done to a file shows, and so does a file nobody added here.
        std::fs::write(ui.join(entry), "export const spy = 1;").unwrap();
        std::fs::write(ui.join("vendor/stranger.js"), "x").unwrap();
        let seen = overview(ui, home).unwrap();
        assert!(seen.libraries[0].changed);
        assert_eq!(seen.other_files, ["vendor/stranger.js"]);

        delete_release(ui, home, "three").unwrap();
        assert!(overview(ui, home).unwrap().libraries.is_empty());
        assert!(!ui.join("vendor/three").exists() && !ui.join(NOTES_FOR_AI).exists());
        assert!(ui.join(BUILT_IN).exists());
    }

    #[test]
    fn a_folder_made_by_hand_is_not_overwritten() {
        let (ui, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir_all(ui.path().join("vendor/three")).unwrap();
        let err = write_release(ui.path(), home.path(), prepared(LIKE_THREE, "0.1.0")).unwrap_err();
        assert!(err.to_string().contains("already something"), "{err}");
    }
}
