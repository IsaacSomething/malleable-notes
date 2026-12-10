//! The AI panel (Ctrl+K): a column docked to the left edge of the main window for its
//! full height, with the notes UI narrowed to make room, like a side bar. On Windows it
//! covers the left end of the in-window title bar, and `titlebar.js` moves the logo and
//! the menus over beside it.
//!
//! It is a second web view inside the main window. It loads the bundled, immutable
//! shell page, so a broken AI-written UI can never break it, and it has its own
//! capability file, so the UI's own code never gets the commands that drive the agent.
//! Of a restyle it takes only colours and a font, checked first (`panel_theme.rs`).
//! The two web views share one window and one native frame, so it moves, resizes,
//! minimises and closes with the app.
//!
//! The UI page stays full width underneath. The core tells it how many pixels the panel
//! covers (`window.__MALLEABLE_DOCK__`, see `bootstrap.js`) and the page keeps its
//! content clear of that strip with a left margin.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tauri::webview::WebviewBuilder;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, State, Webview, WebviewUrl,
    Window,
};

use crate::acp::options::OptionView;
use crate::acp::startup::Report as StartupReport;
use crate::acp::{AgentHub, Status, BAR};
use crate::ai::chat::Image;

/// Panel widths are CSS pixels (logical), so they look the same on every display.
const DEFAULT_WIDTH: f64 = 360.0;
const MIN_WIDTH: f64 = 280.0;
const MAX_WIDTH: f64 = 720.0;
/// Room the notes UI always keeps beside the panel.
const MIN_APP_WIDTH: f64 = 320.0;
/// How long the panel takes to slide out and away. Closing is a little quicker, since
/// the user is already done with it.
const OPEN_MS: f64 = 220.0;
const CLOSE_MS: f64 = 160.0;
/// Pause between animation frames (the work of a frame comes on top of this).
const FRAME: Duration = Duration::from_millis(8);

/// What "UI → Tidy Up…" puts in the panel (the user reviews it and presses Enter).
pub const TIDY_PROMPT: &str = "Tidy up this app's UI without changing what it does. \
Read FEATURES.md (create it if it is missing) and list the UI files first. Then: (1) give every feature its own folder \
features/<name>/ with its own JS and CSS, registered with Features.register (core/features.js already exists), and keep \
index.html a thin shell; put design tokens in core/theme.css and shared rules in core/base.css; (2) split any file over \
300 lines; (3) remove dead code, unused CSS rules and duplicated styles; (4) rewrite FEATURES.md so it matches the code \
exactly. Work one piece at a time, make no visible or behavioural change, and check every tool result for errors.";

#[derive(Debug, Clone, Copy)]
struct DockState {
    /// Where the panel is headed: open, or closed. It may still be sliding there.
    open: bool,
    /// The width the user asked for. The width actually used is clamped to the window.
    width: f64,
    /// How far the panel has slid out: 0 is closed, 1 is fully open. This is what the
    /// layout follows, so the panel and the notes page move together.
    shown: f64,
    /// Counts slides. Each one remembers its number and stops when it is no longer the
    /// latest, so a quick Ctrl+K, Ctrl+K reverses smoothly instead of two slides fighting.
    slide: u64,
}

/// Whether the panel is open, how far it has slid out, and how wide it wants to be.
pub struct Dock(Mutex<DockState>);

impl Default for Dock {
    fn default() -> Self {
        Dock(Mutex::new(DockState { open: false, width: DEFAULT_WIDTH, shown: 0.0, slide: 0 }))
    }
}

/// The panel's width for a window `window_width` CSS pixels wide.
fn clamp_width(wanted: f64, window_width: f64) -> f64 {
    let room = (window_width - MIN_APP_WIDTH).max(160.0);
    wanted.clamp(MIN_WIDTH.min(room), room.min(MAX_WIDTH))
}

struct Geometry {
    /// 0 (closed) to 1 (fully open), see `DockState::shown`.
    shown: f64,
    /// CSS pixels, when fully open.
    width: f64,
    scale: f64,
    window: PhysicalSize<u32>,
}

impl Geometry {
    /// Pixels of the page the panel covers (0 while it is closed, less while it slides).
    fn reserved(&self) -> f64 {
        (self.width * self.shown).round()
    }
}

/// How far along the slide is, for `t` (0 to 1) of the way through its time. Opening
/// starts fast and settles; closing picks up speed as it leaves.
fn ease(opening: bool, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if opening {
        1.0 - (1.0 - t).powi(3)
    } else {
        t * t
    }
}

// The main window holds two web views (the page, label "main", and this panel), so Tauri no
// longer counts it as a "webview window": look up the window and the page separately.
fn main_window(app: &AppHandle) -> Result<Window> {
    app.get_window("main").context("main window not found")
}

fn main_page(app: &AppHandle) -> Result<Webview> {
    app.get_webview("main").context("main page not found")
}

fn geometry(app: &AppHandle) -> Result<Geometry> {
    let main = main_window(app)?;
    let scale = main.scale_factor()?;
    let window = main.inner_size()?;
    let (shown, wanted) = app
        .try_state::<Dock>()
        .map(|d| {
            let s = d.0.lock().unwrap();
            (s.shown, s.width)
        })
        .unwrap_or((0.0, DEFAULT_WIDTH));
    Ok(Geometry { shown, width: clamp_width(wanted, window.width as f64 / scale), scale, window })
}

/// Put the panel where it belongs (the window's full height) and tell the page
/// how much room to leave. Called whenever the panel opens, closes or is resized, on every
/// frame while it slides, and whenever the window changes size.
///
/// The panel keeps its full width the whole time and slides in from beyond the window's
/// left edge (the window clips it), so its contents never re-wrap while it moves.
pub fn layout(app: &AppHandle) -> Result<()> {
    let g = geometry(app)?;
    if g.window.width == 0 || g.window.height == 0 {
        return Ok(()); // minimised: the restore brings a real size
    }
    if let Some(panel) = app.get_webview(BAR) {
        let width = (g.width * g.scale).round();
        let left = -(width * (1.0 - g.shown)).round();
        panel.set_bounds(Rect {
            position: PhysicalPosition::new(left as i32, 0).into(),
            size: PhysicalSize::new(width as u32, g.window.height).into(),
        })?;
    }
    let _ = main_page(app)?.eval(format!(
        "window.__MALLEABLE_DOCK__&&window.__MALLEABLE_DOCK__({})",
        g.reserved()
    ));
    Ok(())
}

fn focus_main(app: &AppHandle) {
    if let Ok(window) = main_window(app) {
        let _ = window.set_focus();
    }
    if let Ok(page) = main_page(app) {
        let _ = page.set_focus();
    }
}

/// Text to put in the panel's input the next time it shows (for example the
/// "Tidy up" request). The panel fetches it on load and whenever it is shown, so
/// it works whether or not the panel already existed.
#[derive(Default)]
pub struct PendingPrefill(pub Mutex<Option<String>>);

/// Show the panel, optionally pre-filling (not sending) a request.
pub fn show_with(app: &AppHandle, prefill: Option<String>) -> Result<()> {
    if let Some(slot) = app.try_state::<PendingPrefill>() {
        *slot.0.lock().unwrap() = prefill;
    }
    show(app)
}

/// The panel's web view, created on first use. Creating a web view must not happen
/// on the main thread on Windows, which is why every caller is an async command.
fn ensure_panel(app: &AppHandle) -> Result<Webview> {
    if let Some(panel) = app.get_webview(BAR) {
        return Ok(panel);
    }
    let window = app.get_window("main").context("main window not found")?;
    let look = crate::appearance::current(app);
    let (theme, theme_bg) = crate::panel_theme::for_new_panel(app);
    let mut builder = WebviewBuilder::new(BAR, WebviewUrl::App("command-bar.html".into()))
        .initialization_script(crate::appearance::script(look))
        .initialization_script(theme)
        // The same as the main web view's, which it has to be: they share a data folder.
        .additional_browser_args(crate::webview_args::BROWSER_ARGS)
        .proxy_url(crate::webview_args::dead_proxy())
        // Images are dropped on the panel to send them to the AI. Tauri's own drop handler would
        // take the drop away from the page on Windows (it replaces WebView2's), so the page
        // handles drops itself, and refuses every drop that isn't an image it can attach.
        .disable_drag_drop_handler()
        .on_new_window(|url, _| {
            tracing::warn!("blocked new window for {}", crate::applog::site(&url));
            tauri::webview::NewWindowResponse::Deny
        });
    if let Some(bg) = theme_bg.or_else(|| look.background()) {
        builder = builder.background_color(bg); // no white flash before the first paint
    }
    // The real bounds are set right after, by `layout`.
    Ok(window.add_child(builder, PhysicalPosition::new(0, 0), PhysicalSize::new(1, 1))?)
}

/// Record where the panel is headed. Returns whether that changed anything.
fn set_open(app: &AppHandle, open: bool) -> bool {
    let Some(dock) = app.try_state::<Dock>() else { return false };
    let mut s = dock.0.lock().unwrap();
    std::mem::replace(&mut s.open, open) != open
}

/// Slide the panel open or closed. Runs on its own thread, one frame at a time: each frame
/// moves the panel and the notes page's left margin together. Starting a slide from
/// wherever the last one got to means reversing mid-way is smooth, and a slide that is
/// replaced by a newer one just stops.
fn slide(app: &AppHandle, opening: bool) {
    let Some(dock) = app.try_state::<Dock>() else { return };
    let (id, from) = {
        let mut s = dock.0.lock().unwrap();
        s.slide += 1;
        (s.slide, s.shown)
    };
    let to = if opening { 1.0 } else { 0.0 };
    // A slide that starts part-way takes proportionally less time.
    let secs = (if opening { OPEN_MS } else { CLOSE_MS }) / 1000.0 * (to - from).abs();
    let app = app.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            let t = if secs > 0.0 { (start.elapsed().as_secs_f64() / secs).min(1.0) } else { 1.0 };
            {
                let Some(dock) = app.try_state::<Dock>() else { return };
                let mut s = dock.0.lock().unwrap();
                if s.slide != id {
                    return; // a newer slide has taken over
                }
                s.shown = if t >= 1.0 { to } else { from + (to - from) * ease(opening, t) };
            }
            if let Err(e) = layout(&app) {
                tracing::debug!("AI panel layout failed: {e:#}");
            }
            if t >= 1.0 {
                break;
            }
            std::thread::sleep(FRAME);
        }
        if !opening {
            finish_closing(&app);
        }
    });
}

/// The panel has slid out of sight: take its view out of the window, unless it was asked
/// to open again in the meantime.
fn finish_closing(app: &AppHandle) {
    let is_open = || {
        app.try_state::<Dock>().is_some_and(|d| {
            let s = d.0.lock().unwrap();
            s.open
        })
    };
    if is_open() {
        return;
    }
    if let Some(panel) = app.get_webview(BAR) {
        let _ = panel.hide();
        // `show` may have run between the check and the hide: its view must not stay hidden.
        if is_open() {
            let _ = panel.show();
        }
    }
}

/// Open the panel and put the cursor in its input. If it is already open, this just
/// moves focus there (Ctrl+K inside the panel closes it).
pub fn show(app: &AppHandle) -> Result<()> {
    let panel = ensure_panel(app)?;
    let opening = set_open(app, true);
    crate::panel_theme::apply(app);
    // Park it at its current slide position (out of sight if it was closed) before showing it.
    layout(app)?;
    panel.show()?;
    panel.set_focus()?;
    if opening {
        slide(app, true);
    }
    let _ = app.emit_to(BAR, "command-bar:shown", ());
    if opening {
        warm_start(app);
    }
    Ok(())
}

/// Whether the panel is (or is sliding) open.
pub fn is_open(app: &AppHandle) -> bool {
    app.try_state::<Dock>().is_some_and(|d| d.0.lock().unwrap().open)
}

/// While the panel is open, have the active command-line agent started in the background, so its
/// model and thinking-level pickers are filled before the first message. Also called after the AI
/// changes (see `setup_call`). A no-op when the panel is closed or the AI needs no process.
pub fn warm_start(app: &AppHandle) {
    if !is_open(app) {
        return;
    }
    if let Some(hub) = app.try_state::<Arc<AgentHub>>() {
        hub.inner().warm_start();
    }
}

/// Close the panel and give the notes UI the room back.
pub fn hide(app: &AppHandle) -> Result<()> {
    if set_open(app, false) {
        slide(app, false);
    }
    focus_main(app);
    Ok(())
}

type Hub<'a> = State<'a, Arc<AgentHub>>;
type App<'a> = State<'a, Arc<crate::state::AppState>>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub async fn command_bar_hide(app: AppHandle) -> Result<(), String> {
    hide(&app).map_err(err)
}
/// The panel's drag handle: `width` is the new width in CSS pixels.
#[tauri::command]
pub async fn command_bar_resize(app: AppHandle, width: f64) -> Result<(), String> {
    if !width.is_finite() {
        return Err("the width must be a number".into());
    }
    if let Some(dock) = app.try_state::<Dock>() {
        dock.0.lock().unwrap().width = width;
    }
    layout(&app).map_err(err)
}

/// How many pixels the panel covers on the page's left edge (0 while it is closed).
/// The page asks when it loads, so a reload never flashes at the wrong width.
#[tauri::command]
pub async fn dock_width(app: AppHandle) -> Result<f64, String> {
    Ok(geometry(&app).map_err(err)?.reserved())
}

#[tauri::command]
pub async fn command_bar_take_prefill(slot: State<'_, PendingPrefill>) -> Result<Option<String>, String> {
    Ok(slot.0.lock().unwrap().take())
}

/// A click on the name of a note in an answer is waiting for the notes page to say whether it showed
/// the note (`note_open`, `note_open_reply`).
#[derive(Default)]
pub struct PendingOpen(Mutex<Option<tokio::sync::oneshot::Sender<bool>>>);

/// How long the notes page has to answer. It holds a request that nothing has registered for yet for at
/// most 3 s before it answers no (`bootstrap.js`), so this is longer. A page that never answers (it is not
/// the notes page, or it hangs) gets the note drawn by the core after this.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// The longest id the panel's links may carry.
const MAX_NOTE_ID: usize = 200;

/// The panel's note links: show this note in the notes page. The panel's alone (`capabilities/command-bar.json`).
/// Answers `"opened"` (the interface showed it); `"shown"` (the interface did not take the request, because
/// it has not registered `appStatus.onOpenNote` or did not answer, so the core drew the note itself, read-only,
/// over the page: a link always does something); `"missing"` (there is no such note, perhaps it is in the
/// Trash); or `"replaced"` (a newer click took over).
///
/// The id comes from the text of an AI's reply, so it is looked up before anything is sent, and it
/// goes to the page as a JSON string, never pasted into the script as it is. The note's text goes only
/// to the page the user is already looking at, as a dialog drawn by the core (`dialogs::note`); the
/// panel gets a word.
#[tauri::command]
pub async fn note_open(
    app: AppHandle,
    state: App<'_>,
    pending: State<'_, PendingOpen>,
    id: String,
) -> Result<&'static str, String> {
    let id = id.trim().to_string();
    if id.is_empty() || id.len() > MAX_NOTE_ID {
        return Ok("missing");
    }
    let wanted = id.clone();
    let Some(note) = state.inner().blocking(move |s| Ok(s.db.get(&wanted)?)).await.map_err(err)? else {
        return Ok("missing");
    };
    let (answer, reply) = tokio::sync::oneshot::channel();
    // An older click still waiting is dropped here, and its call returns "replaced".
    *pending.0.lock().unwrap() = Some(answer);
    let script = format!(
        "window.__MALLEABLE_OPEN_NOTE__&&window.__MALLEABLE_OPEN_NOTE__({})",
        serde_json::to_string(&id).map_err(err)?
    );
    main_page(&app).map_err(err)?.eval(script).map_err(err)?;
    focus_main(&app);
    match tokio::time::timeout(OPEN_WAIT, reply).await {
        Ok(Ok(true)) => Ok("opened"),
        Ok(Ok(false)) | Err(_) => {
            // The interface has no way to show a note (an AI-written one from before this existed, or a
            // page that is not the notes), so show it here.
            crate::dialogs::show(&app, &crate::dialogs::note(&note.id, &note.title, &note.updated_at, &note.body))
                .map_err(err)?;
            Ok("shown")
        }
        Ok(Err(_)) => Ok("replaced"),
    }
}

/// The notes page's answer to a request to show a note: whether the interface did. The one command of
/// this kind a page may call. With no click waiting it does nothing, and all it can change is
/// what the panel tells the user after a click.
#[tauri::command]
pub async fn note_open_reply(pending: State<'_, PendingOpen>, handled: bool) -> Result<(), String> {
    if let Some(answer) = pending.0.lock().unwrap().take() {
        let _ = answer.send(handled);
    }
    Ok(())
}

/// Send a request. `images` are what the user pasted or dropped on the panel (base64, already
/// scaled down by the panel); an older panel page sends none.
#[tauri::command]
pub async fn acp_prompt(hub: Hub<'_>, text: String, images: Option<Vec<Image>>) -> Result<(), String> {
    hub.inner().prompt(text, images.unwrap_or_default()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn acp_cancel(hub: Hub<'_>) -> Result<(), String> {
    hub.cancel();
    Ok(())
}

/// Put the app back as it was before the request the user just stopped. The panel offers this
/// when a stopped request had already changed something.
#[tauri::command]
pub async fn acp_undo_stopped(hub: Hub<'_>) -> Result<(), String> {
    hub.undo_stopped().await.map_err(err)
}

#[tauri::command]
pub async fn acp_new_session(hub: Hub<'_>) -> Result<(), String> {
    hub.new_session();
    hub.inner().warm_start(); // the panel is open: refill the model and thinking-level pickers
    Ok(())
}

/// The model and thinking-level pickers of the running session (empty until it is up).
/// The panel asks when it loads and whenever it is shown; changes arrive as its `options` event.
#[tauri::command]
pub async fn acp_options(hub: Hub<'_>) -> Result<Vec<OptionView>, String> {
    Ok(hub.options())
}

/// Pick a model or thinking level. Only a choice the agent itself offered is accepted.
#[tauri::command]
pub async fn acp_set_option(hub: Hub<'_>, id: String, value: String) -> Result<(), String> {
    hub.set_option(id, value).map_err(err)
}

#[tauri::command]
pub async fn acp_permission_respond(
    hub: Hub<'_>,
    id: u64,
    option_id: Option<String>,
) -> Result<(), String> {
    hub.respond_permission(id, option_id);
    Ok(())
}

#[tauri::command]
pub async fn acp_status(hub: Hub<'_>) -> Result<Status, String> {
    Ok(hub.status())
}

/// How the AI's latest start went or is going: its steps, their times, and what the agent printed
/// (`None` before anything was started). The panel shows it in place of the conversation while
/// the AI starts. It asks when it loads and when it is shown; changes arrive as its `startup` event.
#[tauri::command]
pub async fn acp_startup(hub: Hub<'_>) -> Result<Option<StartupReport>, String> {
    Ok(hub.startup())
}

/// Whether a tool from outside is waiting for the user's OK to change the app.
#[tauri::command]
pub async fn acp_held(state: App<'_>) -> Result<bool, String> {
    Ok(state.change_held())
}

/// The user's answer to that.
#[tauri::command]
pub async fn acp_release(state: App<'_>, allow: bool) -> Result<(), String> {
    state.answer_held_change(allow);
    Ok(())
}

/// The start of the agent's event names (`acp:<key>:`), which change every time the app
/// starts. The panel listens for it followed by `update`, `status`, `permission`, `notice`,
/// `done`, `options`, `startup`, `consent` and `held`. Only the panel's capability grants this command: the notes
/// page shares the window, and Tauri would hand it any event it knows the name of.
#[tauri::command]
pub async fn acp_subscribe(hub: Hub<'_>) -> Result<String, String> {
    Ok(hub.event_prefix().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_never_takes_the_whole_window() {
        // A wide window: the asked-for width within the limits.
        assert_eq!(clamp_width(360.0, 1400.0), 360.0);
        assert_eq!(clamp_width(100.0, 1400.0), MIN_WIDTH);
        assert_eq!(clamp_width(5000.0, 1400.0), MAX_WIDTH);
        // A narrow window keeps room for the notes UI.
        assert_eq!(clamp_width(600.0, 800.0), 800.0 - MIN_APP_WIDTH);
        // The smallest window the app allows (520) still gets a usable panel, never a negative one.
        let w = clamp_width(360.0, 520.0);
        assert!((160.0..=520.0 - MIN_APP_WIDTH).contains(&w), "{w}");
        assert!(clamp_width(360.0, 0.0) >= 160.0);
    }

    #[test]
    fn a_closed_panel_reserves_nothing() {
        let g = |shown| Geometry { shown, width: 360.4, scale: 1.0, window: PhysicalSize::new(1000, 800) };
        assert_eq!(g(1.0).reserved(), 360.0);
        assert_eq!(g(0.0).reserved(), 0.0);
        // Part-way through a slide it reserves part of the width.
        assert_eq!(g(0.5).reserved(), 180.0);
    }

    #[test]
    fn the_slide_runs_from_start_to_finish_without_going_backwards() {
        for opening in [true, false] {
            assert_eq!(ease(opening, 0.0), 0.0);
            assert_eq!(ease(opening, 1.0), 1.0);
            let mut last = 0.0;
            for i in 1..=100 {
                let v = ease(opening, i as f64 / 100.0);
                assert!(v >= last, "{opening}: {v} < {last} at step {i}");
                last = v;
            }
            // Out-of-range input is held to the ends, never overshoots.
            assert_eq!(ease(opening, -1.0), 0.0);
            assert_eq!(ease(opening, 2.0), 1.0);
        }
        // Opening is front-loaded, closing back-loaded.
        assert!(ease(true, 0.5) > 0.5);
        assert!(ease(false, 0.5) < 0.5);
    }
}
