//! The welcome / "connect your AI" screen.
//!
//! It is a bundled page (`shell/onboarding.html`) that the **main window itself**
//! navigates to and away from, so setup never opens a second window.
//!
//! Setup needs operations the AI-written UI must never have: they take a server
//! address and make this app contact it (which would let a rogue UI send note text
//! anywhere, defeating the CSP), and they change which AI is used. Tauri scopes
//! command access per window, not per page, and here both pages share one window.
//! So all of it goes through the single [`setup_call`] command.
//!
//! What the window is showing does not say who sent a request: the notes page can
//! ask for a screen and still have requests on their way when it arrives. So the
//! core puts a random key in the setup page's address ([`SetupMode::url`]), which
//! the notes page has no way to read, and the command's first line refuses a request
//! from the main window without it. It also wants the window to be showing the setup
//! page *and* setup to be active, and the navigation guard only lets the window reach
//! that page, by that address, when the core asked for it.
//!
//! The one other caller is the AI panel's own settings view (`shell/command-bar.js`),
//! which connects, switches and removes an AI without leaving the panel. It is a separate
//! web view that only ever loads the bundled panel page, so it is recognised by its label
//! and its address, and it may run only the connection operations ([`PANEL_OPS`]).

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State, Url, Webview};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::acp::{AgentHub, BAR};
use crate::ai::probe::{self, TestOutcome};
use crate::ai::{self, SaveInput};
use crate::appearance::{self, Appearance};
use crate::config::{NotesAccess, DEFAULT_APP_NAME, DEFAULT_OLLAMA_CONTEXT, MAX_APP_NAME_CHARS};
use crate::db::Db;
use crate::paths::ui_base_url;
use crate::state::AppState;

/// File name of the bundled page.
pub const PAGE: &str = "onboarding.html";
/// File name of the bundled AI panel page (`command_bar.rs` loads it).
const PANEL_PAGE: &str = "command-bar.html";

/// What the AI panel's settings view may ask for: look at, test, add, switch and remove an AI.
/// Everything else (the welcome flow, the look, Start Over, leaving the screen) stays on the
/// setup page.
const PANEL_OPS: &[&str] = &[
    "overview",
    "detect",
    "list_models",
    "test_provider",
    "save_provider",
    "remove_provider",
    "set_active",
    "open_external",
    // Whether an AI may read the notes: asked in the panel (a card) and set in its AI settings.
    "set_notes_access",
];

/// Which part of the screen to show.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// The introduction (first run, or "Welcome tour").
    Welcome,
    /// Choosing, adding and removing AIs (AI menu, Set Up AI). A screen of its own, apart from the
    /// welcome flow's "Connect your AI" step (which is only reached inside the page): no step
    /// count, no Skip, and connecting one leaves you here instead of moving on to "Try it".
    AiSettings,
    /// The "Start over" confirmation (File menu).
    Reset,
    /// The "Reset to the default interface" confirmation (UI menu): a word to type, then a button
    /// that asks to be clicked twice. The menu item opens this; it does not reset anything itself.
    ResetUi,
    /// Every version of the interface (UI menu, Restore Version, View All Changes).
    History,
    /// The HTTP endpoint and its token, for connecting another AI tool (AI menu).
    Http,
    /// How big the app is and what it takes to run (Help menu, App Size and Usage).
    Usage,
    /// Things the app could become, for someone to build (Help menu, Ideas to Build). A fixed
    /// list on the page itself: it asks the core for nothing, so there is no operation for it.
    Ideas,
    /// The models that run on this computer (AI menu, Local Models): a language model through
    /// Ollama, step by step, which uses the same operations as connecting any AI, a voice model
    /// (Whisper) for speech to text (`voice_*`) and one for reading aloud, text to speech (`speech_*`),
    /// which have operations of their own.
    LocalModels,
    /// Adding, removing and checking code libraries (UI menu, Libraries). See `libraries.rs`.
    Libraries,
    /// Deleted notes: restore them or remove them for good (File menu, Trash).
    Trash,
    /// Earlier versions of notes (File menu, Note History, or an interface's History button).
    NoteHistory,
    /// Bringing notes in from an export or from text files (File menu, Import Notes).
    Import,
    /// Copying the notes out to files (File menu, Export Notes). The button on it makes the export.
    Export,
    /// Putting a backup of the notes back (File menu, Restore a Backup). The app also opens here
    /// when it found its database damaged ([`Damaged`]).
    Backups,
    /// A settings file could not be read, or written: what happened and what to do ([`Problem`]).
    /// The core opens it itself; there is no menu item.
    Problem,
}

/// What the [`Step::Problem`] screen says: a heading (none: it is about the settings) and the text.
#[derive(Default)]
pub struct Problem(pub Mutex<(Option<&'static str>, String)>);

/// The heading for an undo that failed.
pub const NOT_UNDONE: &str = "Nothing was undone";

/// Show the setup screen with a message about a settings file, or, under a `heading`, about
/// something the user asked for that did not happen.
pub fn show_problem(app: &AppHandle, heading: Option<&'static str>, message: String) -> Result<()> {
    let problem = app.try_state::<Problem>().context("setup state is missing")?;
    *problem.0.lock().unwrap() = (heading, message);
    open(app, Step::Problem)
}

/// What [`Step::Backups`] says about a database found damaged at startup, until a backup is put back.
#[derive(Default)]
pub struct Damaged(pub Mutex<Option<String>>);

/// The note the [`Step::NoteHistory`] screen opens on (`None`: the list of notes).
#[derive(Default)]
pub struct HistoryNote(pub Mutex<Option<String>>);

/// Show the note history, for one note or for choosing one.
pub fn open_note_history(app: &AppHandle, id: Option<&str>) -> Result<()> {
    let note = app.try_state::<HistoryNote>().context("setup state is missing")?;
    *note.0.lock().unwrap() = id.map(str::to_string);
    open(app, Step::NoteHistory)
}

/// How many versions the "All changes" screen lists at most.
const HISTORY_PAGE: usize = 500;

/// The word the "Start over" and "Reset to the default interface" screens ask to have typed. Any
/// case, and the core checks it as well as the page, so the typing step cannot be left out by
/// skipping the page.
const CONFIRM_WORD: &str = "RESET";

fn confirmed(typed: &str) -> Result<(), String> {
    if typed.trim().eq_ignore_ascii_case(CONFIRM_WORD) {
        Ok(())
    } else {
        Err(format!("Type {CONFIRM_WORD} to confirm."))
    }
}

/// The step the page should open on (read by the page when it loads).
pub struct Intent(pub Mutex<Step>);

impl Intent {
    pub fn new() -> Self {
        Intent(Mutex::new(Step::Welcome))
    }
}

/// Whether the main window is meant to be showing the setup page, and the key that
/// page is given. Shared with the navigation guard.
#[derive(Clone)]
pub struct SetupMode {
    active: Arc<Mutex<bool>>,
    /// Made afresh each time the app starts, and only ever put in the setup page's address.
    key: Arc<str>,
}

impl SetupMode {
    pub fn new(active: bool) -> Self {
        SetupMode { active: Arc::new(Mutex::new(active)), key: uuid::Uuid::new_v4().simple().to_string().into() }
    }
    pub fn is_active(&self) -> bool {
        *self.active.lock().unwrap()
    }
    pub fn set(&self, active: bool) {
        *self.active.lock().unwrap() = active;
    }
    /// The address the core loads the setup page by: the bundled page and the key.
    pub fn url(&self) -> Url {
        let mut url = bare_setup_url();
        url.query_pairs_mut().append_pair("key", &self.key);
        url
    }
    /// Whether `key` is the one in that address.
    fn holds(&self, key: Option<&str>) -> bool {
        key == Some(&*self.key)
    }
    /// Whether the main window may go to `url` as the setup page.
    pub fn admits(&self, url: &Url) -> bool {
        self.is_active() && *url == self.url()
    }
    /// Run `work` only while setup is off, holding back [`set`](Self::set) until it returns.
    /// `work` must not wait for the main thread, which may be the one waiting in `set`.
    fn unless_active(&self, work: impl FnOnce()) {
        let active = self.active.lock().unwrap();
        if !*active {
            work();
        }
    }
}

/// Reload the notes page after a change to the interface, unless one of the app's own screens is
/// showing or on its way. A reload cancels a navigation that has not arrived yet, so one that
/// lands just after a screen was opened, or just after leaving one, would undo it.
pub fn reload_notes(app: &AppHandle) {
    let (Some(mode), Ok(page)) = (app.try_state::<SetupMode>(), main_window(app)) else { return };
    // The address is that of the page showing, so just after leaving a screen it is still the
    // screen's. The notes are loading fresh then anyway. (Asked before `unless_active`: the answer
    // comes from the main thread.)
    if page.url().is_ok_and(|u| is_setup_url(&u)) {
        return;
    }
    // A screen can't be opened between this check and the reload being sent, so the reload is
    // ahead of that screen's navigation, which then wins.
    mode.unless_active(|| {
        if let Err(e) = page.reload() {
            tracing::warn!("reload failed: {e}");
        }
    });
}

/// Where the bundled setup page is served from.
fn bare_setup_url() -> Url {
    let text = if cfg!(any(windows, target_os = "android")) {
        format!("http://tauri.localhost/{PAGE}")
    } else {
        format!("tauri://localhost/{PAGE}")
    };
    Url::parse(&text).expect("valid setup url")
}

/// True only for the bundled setup page, whatever key its address carries: this says what is
/// showing, not who may do anything. The mutable UI's own origin never matches, whatever path it
/// serves.
fn is_setup_url(url: &Url) -> bool {
    let mut bare = url.clone();
    bare.set_query(None);
    is_bundled_page(&bare, PAGE)
}

/// True only for the bundled AI panel page.
fn is_panel_url(url: &Url) -> bool {
    is_bundled_page(url, PANEL_PAGE)
}

pub(crate) fn is_bundled_page(url: &Url, page: &str) -> bool {
    let app_origin = match url.scheme() {
        "http" => url.host_str() == Some("tauri.localhost"),
        "tauri" => url.host_str() == Some("localhost"),
        _ => false,
    };
    app_origin && url.path() == format!("/{page}") && url.query().is_none() && url.port().is_none()
}

/// The main window's page (the UI, or this setup screen). Not the AI panel beside it.
fn main_window(app: &AppHandle) -> Result<Webview> {
    app.get_webview("main").context("main window not found")
}

/// Show the setup screen in the main window on `step`.
pub fn open(app: &AppHandle, step: Step) -> Result<()> {
    if let Some(intent) = app.try_state::<Intent>() {
        *intent.0.lock().unwrap() = step;
    }
    let mode = app.try_state::<SetupMode>().context("setup state is missing")?;
    let was_active = mode.is_active();
    mode.set(true);
    let _ = crate::command_bar::hide(app);
    crate::links::dismiss(app); // a question about a link belongs to the page being left
    let main = main_window(app)?;
    // Just after leaving, the address still says setup although the notes are on their way.
    if was_active && main.url().is_ok_and(|u| is_setup_url(&u)) {
        // Already there: just switch step.
        app.emit_to("main", "setup:goto", step)?;
    } else {
        crate::leaving::to_screen(app, main, mode.url());
    }
    Ok(())
}

/// Leave the setup screen and go back to the notes UI.
fn leave(app: &AppHandle) -> Result<()> {
    if let Some(mode) = app.try_state::<SetupMode>() {
        mode.set(false);
    }
    let url = Url::parse(ui_base_url())?.join("index.html")?;
    main_window(app)?.navigate(url)?;
    Ok(())
}

/// Open an https page in the system browser. Only exact addresses from a
/// fixed list (each provider's "get a key" page, the Ollama and LM Studio
/// download pages) are allowed.
fn open_in_browser(url: &str) -> Result<()> {
    if !ai::is_allowed_external_url(url) {
        bail!("that address can't be opened from here");
    }
    crate::links::launch(url).context("starting the browser")?;
    Ok(())
}

// ------------------------------------------------------------- the command

type S<'a> = State<'a, Arc<AppState>>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn parse_args<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("bad arguments: {e}"))
}

fn out<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(err)
}

/// A provider as typed into the form, before (or without) saving it.
#[derive(Debug, Deserialize)]
struct Target {
    /// An already-saved provider whose stored key may be used.
    name: Option<String>,
    protocol: Option<String>,
    base_url: String,
    model: Option<String>,
    api_key: Option<String>,
    api_key_env: Option<String>,
    context_length: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Named {
    name: String,
}

#[derive(Debug, Deserialize)]
struct UrlArg {
    url: String,
}

#[derive(Debug, Deserialize)]
struct Look {
    appearance: String,
}

/// A version of the interface, by the id the "All changes" screen got from `history`.
#[derive(Debug, Deserialize)]
struct VersionId {
    id: String,
}

/// An entry of the Trash or of a note's history, by the number its screen was given.
#[derive(Debug, Deserialize)]
struct Key {
    key: i64,
}

#[derive(Debug, Deserialize)]
struct NoteId {
    id: String,
}

/// The name the user typed for the app (empty goes back to the default).
#[derive(Debug, Deserialize)]
struct AppName {
    name: String,
}

/// Show the app's current name where the core owns it: the window title (what the taskbar
/// and Alt+Tab show) and the About item of the native menu. The in-window title bar and the
/// setup pages ask the core for it themselves.
fn apply_app_name(app: &AppHandle, name: &str) {
    if let Some(window) = app.get_window("main") {
        if let Err(e) = window.set_title(name) {
            tracing::warn!("could not set the window title: {e}");
        }
    }
    crate::menu::refresh_about(app);
}

/// A package name as typed on the Libraries screen.
#[derive(Debug, Deserialize)]
struct PackageName {
    name: String,
}

/// The exact library the Libraries screen showed.
#[derive(Debug, Deserialize)]
struct LibraryRef {
    name: String,
    version: String,
}

/// What the Libraries screen lists.
async fn libraries_overview(state: &Arc<AppState>) -> Result<Value, String> {
    out(state
        .blocking(|s| crate::libraries::overview(s.ui_dir(), &s.paths.home))
        .await
        .map_err(err)?)
}

/// A library is a change to the interface, which an AI at work would fold into its own.
fn require_idle_ai(state: &AppState) -> Result<(), String> {
    if state.request_active() {
        return Err("The AI is working. Try again when it has finished.".into());
    }
    Ok(())
}

/// What the "Start over" screen asked to be erased, and the word the user typed.
#[derive(Debug, Deserialize)]
struct StartOver {
    confirm: String,
    erase_notes: bool,
    reset_ui: bool,
    /// With `reset_ui`: also delete every earlier version of the interface, so there is nothing to
    /// restore. Without it, the interface in use stays under UI, Restore Version.
    #[serde(default)]
    forget_history: bool,
    forget_ai: bool,
}

/// What the user chose about AIs reading their notes: "ask", "allow" or "deny".
#[derive(Debug, Deserialize)]
struct NotesMode {
    mode: String,
}

/// What the "Reset to the default interface" screen sends: the word the user typed.
#[derive(Debug, Deserialize)]
struct ResetUi {
    confirm: String,
}

/// The backup the user asked to have put back: a file name from the list it was given.
#[derive(Debug, Deserialize)]
struct CopyName {
    name: String,
}

/// Which of the Import screen's two buttons was pressed.
#[derive(Debug, Deserialize)]
struct ImportPick {
    files: bool,
}

#[derive(Debug, Deserialize)]
struct Finish {
    open_bar: bool,
    prefill: Option<String>,
}

/// Whether `op` may be run by the web view `label` showing `url`. The setup page (the main
/// window's web view, while setup is active) may run anything, if it sent the key from its
/// address (`keyed`). The AI-written UI is that web view too, and a request of its can be looked
/// at after the setup page has taken its place, so the key is what tells them apart. The AI
/// panel's bundled page may run only [`PANEL_OPS`]; it has a web view to itself, whose label the
/// UI cannot take.
fn caller_allowed(label: &str, url: Option<&Url>, setup_active: bool, keyed: bool, op: &str) -> bool {
    let Some(url) = url else { return false };
    if label == "main" {
        keyed && setup_active && is_setup_url(url)
    } else if label == BAR {
        is_panel_url(url) && PANEL_OPS.contains(&op)
    } else {
        false
    }
}

/// Refuse unless the caller is allowed to run `op` (see [`caller_allowed`]).
fn require_caller(webview: &Webview, mode: &SetupMode, key: Option<&str>, op: &str) -> Result<(), String> {
    let url = webview.url().ok();
    if caller_allowed(webview.label(), url.as_ref(), mode.is_active(), mode.holds(key), op) {
        Ok(())
    } else {
        Err("that is only available on the setup screen".into())
    }
}

/// What "Erase my notes" removes: the notes, their files and every copy of them. Once the notes
/// are gone, every removal is tried even if one before it fails: a file that another program holds
/// open must not leave the backups behind.
fn erase_notes(db: &Db, home: &Path) -> Result<()> {
    db.erase_all()?;
    let files = crate::attachments::remove_all(home);
    // The automatic backups hold the same notes: they must not outlive them.
    let backups = crate::backup::remove_all(home);
    backups.and(files).context(
        "Your notes were erased, but not every copy of them could be deleted. Close any program          that has one of these files open, and try again",
    )
}

/// Every setup operation. One entry point, one gate: the operations below are
/// plain functions and cannot be invoked from a page directly.
#[tauri::command]
pub async fn setup_call(
    webview: Webview,
    app: AppHandle,
    state: S<'_>,
    hub: State<'_, Arc<AgentHub>>,
    mode: State<'_, SetupMode>,
    intent: State<'_, Intent>,
    disk_cache: State<'_, Arc<crate::usage::DiskCache>>,
    op: String,
    args: Option<Value>,
    // From the setup page's address. The AI panel has none to send.
    key: Option<String>,
) -> Result<Value, String> {
    require_caller(&webview, &mode, key.as_deref(), &op)?;
    let a = args.unwrap_or(Value::Null);
    match op.as_str() {
        "context" => out(json!({
            "step": *intent.0.lock().unwrap(),
            "first_run": !state.ai.welcome_done(),
            // The page paints itself in this look from its first frame, so
            // reopening setup from the menu keeps the user's choice.
            "appearance": state.ai.appearance(),
            // And in the interface's colours and font, where it has readable ones of its own.
            "theme": crate::panel_theme::vars(&app),
            // What the app is called now, what it is called without a name of the user's
            // own, and the user's own (empty while there is none: the name step shows it
            // in its text field).
            "app_name": state.ai.app_name(),
            "default_app_name": DEFAULT_APP_NAME,
            "custom_app_name": state.ai.custom_app_name(),
            "max_app_name_chars": MAX_APP_NAME_CHARS,
            // What the "problem" screen says (empty unless there is one).
            "problem": app.try_state::<Problem>().map(|p| p.0.lock().unwrap().1.clone()),
            "problem_heading": app.try_state::<Problem>().and_then(|p| p.0.lock().unwrap().0),
            // The note the history screen was asked for, if it was asked for one.
            "history_note": app.try_state::<HistoryNote>().and_then(|n| n.0.lock().unwrap().clone()),
            // What the Restore a Backup screen says if the database was found damaged.
            "damaged": app.try_state::<Damaged>().and_then(|d| d.0.lock().unwrap().clone()),
        })),
        // What "Start over" would delete, for the confirmation text.
        "reset_info" => out(json!({ "items": state.db.count().map_err(err)? })),
        // The "Export notes" screen, and the copy "Start over" offers first. The folder is not
        // opened here, only when asked for.
        "export_notes" => {
            let done = state.inner().blocking(|s| crate::backup::export_now(&s.db, &s.paths.home)).await.map_err(err)?;
            out(json!({ "items": done.items, "folder": done.dir }))
        }
        "show_exports" => {
            crate::open_folder(&crate::backup::exports_dir(&state.paths.home));
            Ok(Value::Null)
        }
        "start_over" => {
            let o: StartOver = parse_args(a)?;
            confirmed(&o.confirm)?;
            // The only irreversible step goes last, so a failure before it leaves the notes alone.
            // The old interface stays in the history, unless the user asked for that to go too.
            if o.reset_ui {
                let forget = o.forget_history;
                state
                    .inner()
                    .blocking(move |s| {
                        let done = if forget { s.snapshots.reset_and_forget_history() } else { s.snapshots.reset_to_default().map(|_| ()) };
                        // Also when the old history could not be deleted in full: the interface was replaced.
                        (s.on_ui_change)();
                        done
                    })
                    .await
                    .map_err(err)?;
            }
            state.ai.start_over(o.forget_ai).map_err(err)?;
            hub.new_session(); // drop the old agent session and its settings
            appearance::apply(&app, Appearance::System);
            apply_app_name(&app, &state.ai.app_name()); // `start_over` took the user's name away
            if o.erase_notes {
                state.inner().blocking(|s| erase_notes(&s.db, &s.paths.home)).await.map_err(err)?;
            }
            open(&app, Step::Welcome).map_err(err)?;
            Ok(Value::Null)
        }
        // The "Reset to the default interface" screen, after its word was typed and its button
        // clicked twice. The interface in use is saved as a version first (it stays under UI,
        // Restore Version), so only the interface is replaced; notes are never touched. The notes
        // page is not showing, so it is not reloaded here: leaving this screen loads it fresh.
        "reset_ui" => {
            let r: ResetUi = parse_args(a)?;
            confirmed(&r.confirm)?;
            state.inner().blocking(|s| s.reset_to_default()).await.map_err(err)?;
            Ok(Value::Null)
        }
        // The Trash and the note history (db/history.rs). Only these screens can bring notes back
        // or remove them for good; none of it is for the AI panel or the notes page.
        "trash" => out(state.inner().blocking(|s| Ok(s.db.trash()?)).await.map_err(err)?),
        "trash_restore" => {
            let k: Key = parse_args(a)?;
            let item = state.inner().blocking(move |s| Ok(s.db.restore_from_trash(k.key)?)).await.map_err(err)?;
            item.ok_or("That note is no longer in the Trash.")?;
            Ok(Value::Null)
        }
        "trash_delete" => {
            let k: Key = parse_args(a)?;
            state
                .inner()
                .blocking(move |s| {
                    s.db.remove_from_trash(k.key)?;
                    crate::attachments::drop_unused(&s.db, &s.paths.home)
                })
                .await
                .map_err(err)?;
            Ok(Value::Null)
        }
        "trash_empty" => {
            state
                .inner()
                .blocking(|s| {
                    s.db.empty_trash()?;
                    crate::attachments::drop_unused(&s.db, &s.paths.home)
                })
                .await
                .map_err(err)?;
            Ok(Value::Null)
        }
        "history_notes" => out(state.inner().blocking(|s| Ok(s.db.notes_with_history()?)).await.map_err(err)?),
        "note_versions" => {
            let n: NoteId = parse_args(a)?;
            out(state.inner().blocking(move |s| Ok(s.db.versions(&n.id)?)).await.map_err(err)?)
        }
        "note_restore" => {
            let k: Key = parse_args(a)?;
            let item = state.inner().blocking(move |s| Ok(s.db.restore_version(k.key)?)).await.map_err(err)?;
            item.ok_or("That version is no longer there.")?;
            Ok(Value::Null)
        }
        // The "Restore a backup" screen (backup.rs). A restore replaces every note, so it is for
        // this screen alone; the copy it makes first lets it be undone.
        "backups" => out(state.inner().blocking(|s| Ok(crate::backup::copies(&s.db, &s.paths.home))).await.map_err(err)?),
        "backup_restore" => {
            let c: CopyName = parse_args(a)?;
            let kept = state
                .inner()
                .blocking(move |s| crate::backup::restore(&s.db, &s.paths.home, &c.name))
                .await
                .map_err(err)?;
            if let Some(damaged) = app.try_state::<Damaged>() {
                *damaged.0.lock().unwrap() = None;
            }
            out(json!({ "kept": kept }))
        }
        // The "Import notes" screen. The folder or files are chosen in the system's dialog, opened
        // from here, so a page never names a path. Nothing is added until `import_run`.
        "import_pick" => {
            let p: ImportPick = parse_args(a)?;
            *state.import_pending.lock().unwrap() = None;
            let Some(picked) = crate::import::pick(&app, &state.paths.home, p.files).await else {
                return Ok(Value::Null);
            };
            let (plan, found) = state
                .inner()
                .blocking(move |s| {
                    let plan = picked.read()?;
                    let found = crate::import::preview(&s.db, &s.paths.home, &plan)?;
                    Ok((plan, found))
                })
                .await
                .map_err(err)?;
            *state.import_pending.lock().unwrap() = Some(plan);
            out(found)
        }
        "import_run" => {
            let plan = state.import_pending.lock().unwrap().take().ok_or("Choose what to import again.")?;
            out(state
                .inner()
                .blocking(move |s| crate::import::run(&s.db, &s.paths.home, &plan))
                .await
                .map_err(err)?)
        }
        // Leave without changing anything (Cancel on the "Start over" screen).
        "close" => {
            leave(&app).map_err(err)?;
            Ok(Value::Null)
        }
        "set_appearance" => {
            let look: Look = parse_args(a)?;
            let chosen = Appearance::parse(&look.appearance)
                .ok_or_else(|| format!("unknown appearance {:?}", look.appearance))?;
            state.ai.set_appearance(chosen).map_err(err)?;
            appearance::apply(&app, chosen);
            Ok(Value::Null)
        }
        // The "All changes" screen: every version, newest first, with those an undo took away.
        "history" => {
            let mut versions = state
                .inner()
                .blocking(|s| s.snapshots.all_versions(HISTORY_PAGE + 1))
                .await
                .map_err(err)?;
            let more = versions.len() > HISTORY_PAGE;
            versions.truncate(HISTORY_PAGE);
            out(json!({ "versions": versions, "more": more }))
        }
        // Bring an older version back. It becomes a new version, so nothing is lost and it can be
        // undone. The notes page is not reloaded here: it is not showing, and leaving this screen
        // loads it fresh.
        "restore_version" => {
            let v: VersionId = parse_args(a)?;
            state.inner().blocking(move |s| s.restore(&v.id)).await.map_err(err)?;
            Ok(Value::Null)
        }
        // The "Libraries" screen (UI menu). None of these are for the AI panel or the notes page.
        "libraries" => libraries_overview(state.inner()).await,
        // Contacts the package registry, and downloads the newest version to show what it is.
        "library_lookup" => {
            let n: PackageName = parse_args(a)?;
            let name = n.name.trim().to_string();
            let have = state
                .inner()
                .blocking(|s| crate::libraries::overview(s.ui_dir(), &s.paths.home))
                .await
                .map_err(err)?;
            // An altered copy does not count: adding the same version again puts it right.
            let installed = have.libraries.into_iter().find(|l| l.name == name && !l.changed).map(|l| l.version);
            let registry = crate::libraries::Registry::configured();
            let (info, prepared) = crate::libraries::look_up(&registry, &name, installed).await.map_err(err)?;
            *state.library_pending.lock().unwrap() = prepared;
            out(info)
        }
        "library_add" => {
            let l: LibraryRef = parse_args(a)?;
            require_idle_ai(&state)?;
            let prepared = state
                .library_pending
                .lock()
                .unwrap()
                .take()
                .filter(|p| p.name == l.name && p.version == l.version)
                .ok_or("Look the library up again.")?;
            state.inner().blocking(move |s| crate::libraries::install(s, prepared)).await.map_err(err)?;
            libraries_overview(state.inner()).await
        }
        "library_remove" => {
            let n: PackageName = parse_args(a)?;
            require_idle_ai(&state)?;
            state.inner().blocking(move |s| crate::libraries::remove(s, &n.name)).await.map_err(err)?;
            libraries_overview(state.inner()).await
        }
        "library_updates" => {
            let have = state
                .inner()
                .blocking(|s| crate::libraries::overview(s.ui_dir(), &s.paths.home))
                .await
                .map_err(err)?;
            let registry = crate::libraries::Registry::configured();
            out(crate::libraries::check_updates(&registry, &have.libraries).await.map_err(err)?)
        }
        // The "App size and usage" screen (Help menu). `refresh` measures the disk again instead of
        // reusing the figures kept for 30 seconds.
        "usage" => {
            let refresh = a.get("refresh").and_then(Value::as_bool).unwrap_or(false);
            let dir = app.path().app_local_data_dir().ok();
            let cache = Arc::clone(disk_cache.inner());
            let usage = state
                .inner()
                .blocking(move |s| Ok(crate::usage::collect(s, &cache, dir, refresh)))
                .await
                .map_err(err)?;
            out(usage)
        }
        // The "HTTP endpoint and token" screen. The token itself never comes to a page: the
        // screen shows where it is kept, and Copy has the core put it on the clipboard.
        "http_info" => out(json!({
            "enabled": state.config.mcp.http_enabled,
            "url": crate::mcp_setup::http_url(&state),
            "token_path": state.paths.token_path.to_string_lossy(),
        })),
        "copy_http" => {
            if !state.config.mcp.http_enabled {
                return Err("The HTTP connection is turned off.".into());
            }
            let text = crate::mcp_setup::http_info(&state).map_err(err)?;
            app.clipboard().write_text(text).map_err(err)?;
            Ok(Value::Null)
        }
        "set_app_name" => {
            let n: AppName = parse_args(a)?;
            let before = state.ai.custom_app_name();
            let shown = state.ai.set_app_name(&n.name).map_err(err)?;
            if state.ai.custom_app_name() != before {
                apply_app_name(&app, &shown);
                hub.new_session(); // the AI's instructions mention the name
            }
            out(json!({ "app_name": shown, "custom_app_name": state.ai.custom_app_name() }))
        }
        // Whether an AI may read what the user's notes say. The tools check this at every call, so
        // nothing needs restarting for it to take effect.
        "set_notes_access" => {
            let m: NotesMode = parse_args(a)?;
            let mode = NotesAccess::parse(&m.mode)
                .ok_or_else(|| format!("{:?} is not one of ask, allow, deny", m.mode))?;
            state.ai.set_notes_access(mode).map_err(err)?;
            out(json!({ "notes_access": state.ai.notes_access() }))
        }
        "overview" => out(state.ai.overview()),
        "detect" => out(probe::detect().await),
        // The speech-to-text model (AI, Local Models). Only this page can look at, try, set or remove
        // one: the notes page only gets to use it, through `voice_transcribe`.
        "voice_get" => out(state.ai.voice()),
        "voice_detect" => out(crate::voice::detect(&state.paths.home).await),
        "voice_test" => {
            let cfg: crate::config::VoiceConfig = parse_args(a)?;
            out(crate::voice::test(cfg, &state.paths.home).await)
        }
        "voice_save" => {
            let cfg: crate::config::VoiceConfig = parse_args(a)?;
            out(state.ai.set_voice(cfg).map_err(err)?)
        }
        "voice_remove" => {
            state.ai.remove_voice().map_err(err)?;
            out(state.ai.voice())
        }
        // The text-to-speech voice (AI, Local Models), the same way: only this page chooses it, the notes
        // page only gets to use it, through `speech_speak`.
        "speech_get" => out(state.ai.speech()),
        "speech_detect" => out(crate::speech::detect(&state.paths.home).await),
        "speech_test" => {
            let cfg: crate::config::SpeechConfig = parse_args(a)?;
            out(crate::speech::test(cfg, &state.paths.home).await)
        }
        "speech_save" => {
            let cfg: crate::config::SpeechConfig = parse_args(a)?;
            out(state.ai.set_speech(cfg).map_err(err)?)
        }
        "speech_remove" => {
            state.ai.remove_speech().map_err(err)?;
            out(state.ai.speech())
        }
        "speech_voices" => {
            let cfg: crate::config::SpeechConfig = parse_args(a)?;
            let cfg = crate::speech::clean(cfg).map_err(err)?;
            out(crate::speech::voices(&cfg, &state.paths.home).await)
        }
        "list_models" => {
            let t: Target = parse_args(a)?;
            let protocol = ai::parse_protocol(t.protocol.as_deref()).map_err(err)?;
            let key = state.ai.key_for_test(t.name.as_deref(), t.api_key.as_deref(), t.api_key_env.as_deref());
            out(probe::list_models(protocol, &t.base_url, key.as_deref()).await.map_err(err)?)
        }
        "test_provider" => {
            let t: Target = parse_args(a)?;
            let protocol = ai::parse_protocol(t.protocol.as_deref()).map_err(err)?;
            let key = state.ai.key_for_test(t.name.as_deref(), t.api_key.as_deref(), t.api_key_env.as_deref());
            let ctx = t.context_length.filter(|n| *n != 0).unwrap_or(DEFAULT_OLLAMA_CONTEXT);
            let outcome: TestOutcome =
                probe::test_chat(protocol, &t.base_url, t.model.as_deref().unwrap_or(""), key.as_deref(), ctx).await;
            out(outcome)
        }
        "save_provider" => {
            let input: SaveInput = parse_args(a)?;
            state.ai.save(input).map_err(err)?;
            hub.new_session(); // pick up the new settings on the next prompt
            crate::command_bar::warm_start(&app); // refill the panel's model and thinking-level pickers
            out(state.ai.overview())
        }
        "remove_provider" => {
            let n: Named = parse_args(a)?;
            state.ai.remove(&n.name).map_err(err)?;
            hub.new_session();
            crate::command_bar::warm_start(&app);
            out(state.ai.overview())
        }
        "set_active" => {
            let n: Named = parse_args(a)?;
            state.ai.set_active(&n.name).map_err(err)?;
            hub.new_session();
            crate::command_bar::warm_start(&app);
            out(state.ai.overview())
        }
        "open_external" => {
            let u: UrlArg = parse_args(a)?;
            open_in_browser(&u.url).map_err(err)?;
            Ok(Value::Null)
        }
        "finish" => {
            let f: Finish = parse_args(a)?;
            // Finishing (or skipping) the first-run flow leaves one note that explains the
            // app, named and keyed as set up just now. Not on a later Welcome Tour. A failure
            // here must not keep anyone on the setup screen.
            if !state.ai.welcome_done() {
                match crate::welcome_note::add_if_missing(&state.db, &state.ai.app_name(), &state.config.hotkeys) {
                    Ok(added) => tracing::info!("welcome note added: {added}"),
                    Err(e) => tracing::warn!("could not add the welcome note: {e:#}"),
                }
            }
            state.ai.set_welcome_done(true).map_err(err)?;
            leave(&app).map_err(err)?;
            if f.open_bar {
                crate::command_bar::show_with(&app, f.prefill).map_err(err)?;
            }
            Ok(Value::Null)
        }
        other => Err(format!("unknown setup operation {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn erasing_removes_the_backups_even_when_a_file_cannot_be_deleted() {
        use std::os::windows::fs::OpenOptionsExt;
        // Held the way a program that shares nothing holds it: it can't be deleted meanwhile.
        let hold = |path: &Path| std::fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
        let home = tempfile::tempdir().unwrap();
        let file = |rel: &str| {
            let path = home.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "secret").unwrap();
            path
        };
        let db = Db::open_in_memory().unwrap();
        db.upsert(crate::db::ItemUpsertInput { title: Some("Mine".into()), ..Default::default() }).unwrap();
        let held = file("attachments/aaaa");
        let others = [file("attachments/bbbb"), file("opened/x/photo.png"), file("backups/attachments/bbbb")];
        let backups = [file("backups/notes-2026-01-01.db"), file("backups/notes-2026-01-02.db")];

        let open = (hold(&held), hold(&backups[0]));
        let said = format!("{:#}", erase_notes(&db, home.path()).unwrap_err());
        assert!(said.contains("notes were erased"), "{said}");
        assert_eq!(db.count().unwrap(), 0);
        for path in others.iter().chain(&backups[1..]) {
            assert!(!path.exists(), "{} is still there", path.display());
        }

        // Once nothing holds them, the rest goes too.
        drop(open);
        erase_notes(&db, home.path()).unwrap();
        for folder in ["attachments", "opened", "backups"] {
            assert!(!home.path().join(folder).exists(), "{folder}");
        }
    }

    #[test]
    fn only_the_bundled_page_counts_as_the_setup_page() {
        assert!(is_setup_url(&url("http://tauri.localhost/onboarding.html")));
        assert!(is_setup_url(&url("tauri://localhost/onboarding.html")));
        assert!(is_setup_url(&SetupMode::new(true).url()));
        for bad in [
            // The AI-written UI's own origin, even at the same path.
            "http://ui.localhost/onboarding.html",
            "ui://localhost/onboarding.html",
            // Look-alikes.
            "http://tauri.localhost.evil.com/onboarding.html",
            "https://tauri.localhost/onboarding.html",
            "http://tauri.localhost:8080/onboarding.html",
            "http://tauri.localhost/other.html",
            "http://tauri.localhost/onboarding.html/../index.html",
            "file:///C:/onboarding.html",
        ] {
            assert!(!is_setup_url(&url(bad)), "{bad}");
        }
    }

    #[test]
    fn only_the_bundled_panel_page_counts_as_the_panel() {
        assert!(is_panel_url(&url("http://tauri.localhost/command-bar.html")));
        assert!(is_panel_url(&url("tauri://localhost/command-bar.html")));
        for bad in [
            "http://ui.localhost/command-bar.html",
            "http://tauri.localhost.evil.com/command-bar.html",
            "http://tauri.localhost/command-bar.html?x=1",
            "http://tauri.localhost/onboarding.html",
            "https://tauri.localhost/command-bar.html",
        ] {
            assert!(!is_panel_url(&url(bad)), "{bad}");
        }
        // The two bundled pages are not interchangeable.
        assert!(!is_setup_url(&url("http://tauri.localhost/command-bar.html")));
    }

    #[test]
    fn the_panel_may_run_only_the_connection_operations() {
        let panel = url("http://tauri.localhost/command-bar.html");
        for op in PANEL_OPS {
            assert!(caller_allowed(BAR, Some(&panel), false, false, op), "{op}");
        }
        // Not the welcome flow, the look, Start Over, or leaving the screen.
        for op in [
            "context", "set_appearance", "set_app_name", "history", "restore_version", "reset_info", "export_notes", "show_exports", "start_over", "reset_ui", "close", "finish",
            "http_info", "copy_http", "usage", "libraries", "library_lookup", "library_add", "library_remove",
            "library_updates", "import_pick", "import_run", "backups", "backup_restore", "voice_get", "voice_detect", "voice_test",
            "voice_save", "voice_remove", "speech_get", "speech_detect", "speech_test", "speech_save", "speech_remove", "speech_voices", "nope",
        ] {
            assert!(!PANEL_OPS.contains(&op), "{op} must stay on the setup page");
            assert!(!caller_allowed(BAR, Some(&panel), true, true, op), "{op}");
        }
        // The panel label alone is not enough: the page has to be the bundled panel.
        let other = url("http://ui.localhost/index.html");
        assert!(!caller_allowed(BAR, Some(&other), false, false, "save_provider"));
        assert!(!caller_allowed(BAR, None, false, false, "save_provider"));
    }

    #[test]
    fn the_notes_ui_never_gets_setup_operations() {
        let setup = SetupMode::new(true).url();
        let ui = url("http://ui.localhost/index.html");
        let panel = url("http://tauri.localhost/command-bar.html");
        // The setup page, with its key, while setup is active, may run anything.
        assert!(caller_allowed("main", Some(&setup), true, true, "start_over"));
        assert!(caller_allowed("main", Some(&setup), true, true, "reset_ui"));
        assert!(caller_allowed("main", Some(&setup), true, true, "set_notes_access"));
        assert!(caller_allowed("main", Some(&setup), true, true, "save_provider"));
        // A request the notes page sent, looked at once the setup page has taken its place: the
        // window and the mode say yes, and it is the missing key that says no.
        for op in ["start_over", "reset_ui", "set_notes_access", "save_provider"] {
            assert!(!caller_allowed("main", Some(&setup), true, false, op), "{op}");
        }
        // Not when setup is off, and not from the UI's own page, whatever it sent.
        assert!(!caller_allowed("main", Some(&setup), false, true, "save_provider"));
        assert!(!caller_allowed("main", Some(&ui), true, true, "save_provider"));
        assert!(!caller_allowed("main", Some(&ui), false, false, "save_provider"));
        // The main web view showing the panel's address is still not the panel.
        assert!(!caller_allowed("main", Some(&panel), true, true, "save_provider"));
        // Any other web view is refused.
        assert!(!caller_allowed("other", Some(&setup), true, true, "save_provider"));
    }

    #[test]
    fn the_setup_page_gets_a_key_of_this_run() {
        let mode = SetupMode::new(true);
        let key = mode.url().query_pairs().find(|(name, _)| name == "key").unwrap().1.into_owned();
        assert_eq!(key.len(), 32);
        assert!(mode.holds(Some(&key)));
        for wrong in [None, Some(""), Some(&key[1..]), Some("0")] {
            assert!(!mode.holds(wrong), "{wrong:?}");
        }
        // The next start of the app has another one.
        assert!(!SetupMode::new(true).holds(Some(&key)));
    }

    #[test]
    fn screen_names_match_what_the_page_expects() {
        // shell/onboarding.js `stepFrom` knows these names.
        assert_eq!(serde_json::to_value(Step::AiSettings).unwrap(), json!("aisettings"));
        assert_eq!(serde_json::to_value(Step::History).unwrap(), json!("history"));
        assert_eq!(serde_json::to_value(Step::Http).unwrap(), json!("http"));
        assert_eq!(serde_json::to_value(Step::Usage).unwrap(), json!("usage"));
        assert_eq!(serde_json::to_value(Step::Ideas).unwrap(), json!("ideas"));
        assert_eq!(serde_json::to_value(Step::LocalModels).unwrap(), json!("localmodels"));
        assert_eq!(serde_json::to_value(Step::Libraries).unwrap(), json!("libraries"));
        assert_eq!(serde_json::to_value(Step::Problem).unwrap(), json!("problem"));
        assert_eq!(serde_json::to_value(Step::Import).unwrap(), json!("import"));
        assert_eq!(serde_json::to_value(Step::Export).unwrap(), json!("export"));
        assert_eq!(serde_json::to_value(Step::ResetUi).unwrap(), json!("resetui"));
    }

    #[test]
    fn starting_over_and_resetting_need_the_word_typed() {
        // Any case, and stray spaces around it don't matter.
        for ok in ["RESET", "reset", "Reset", "  reset  ", "rEsEt\n"] {
            assert!(confirmed(ok).is_ok(), "{ok:?}");
        }
        // Nothing else will do: not empty, not part of the word, not with more around it.
        for bad in ["", "   ", "res", "resets", "reset it", "re set", "yes", "RESET RESET", "reset\u{200b}"] {
            assert!(confirmed(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn setup_mode_is_a_shared_switch() {
        let a = SetupMode::new(false);
        let b = a.clone();
        assert!(!b.is_active());
        a.set(true);
        assert!(b.is_active());
    }

    #[test]
    fn a_screen_waits_for_a_reload_that_is_being_sent() {
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let mode = SetupMode::new(false);
        let (opener, (opened_tx, opened)) = (mode.clone(), channel());
        mode.unless_active(|| {
            std::thread::spawn(move || {
                opener.set(true);
                opened_tx.send(()).unwrap();
            });
            assert!(opened.recv_timeout(Duration::from_millis(200)).is_err(), "opened during the reload");
        });
        opened.recv_timeout(Duration::from_secs(5)).expect("opens once the reload is sent");
        mode.unless_active(|| panic!("reloaded while a screen is open"));
    }
}
