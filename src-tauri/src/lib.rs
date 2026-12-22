//! Malleable Notes: an immutable Rust core (data, sandbox, snapshots, MCP/ACP)
//! hosting a hot-reloadable UI that AI agents rewrite at runtime.

pub mod acp;
pub mod ai;
pub mod appearance;
pub mod applog;
pub mod attachments;
pub mod backup;
pub mod command_bar;
pub mod commands;
pub mod config;
pub mod db;
pub mod dialogs;
pub mod import;
pub mod jail;
pub mod leaving;
pub mod libraries;
pub mod links;
pub mod mcp;
pub mod menu;
pub mod nudges;
pub mod onboarding;
pub mod panel_theme;
pub mod paths;
pub mod protocol;
pub mod redact;
pub mod reload;
pub mod reminders;
pub mod snapshot;
pub mod state;
pub mod usage;
pub mod speech;
pub mod voice;
pub mod watcher;
pub mod webview_args;
pub mod welcome_note;

use std::sync::Arc;

use anyhow::Context;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::config::Config;
use crate::paths::{ui_base_url, Paths};
use crate::reload::ReloadBus;
use crate::snapshot::Snapshots;
use crate::state::AppState;

const BOOTSTRAP: &str = include_str!("bootstrap.js");
const CONFIG_PLACEHOLDER: &str = "/*__MALLEABLE_CONFIG__*/ { hotkeys: {} }";
const TITLEBAR: &str = include_str!("titlebar.js");
const TITLEBAR_PLACEHOLDER: &str = "/*__MALLEABLE_TITLEBAR__*/ { hotkeys: {} }";

/// Windows draws its own title bar inside the window (menus, drag area and window
/// buttons in one row, in the app's style). Elsewhere the native frame and menu stay:
/// macOS needs its menu for the standard editing shortcuts.
pub const CUSTOM_TITLEBAR: bool = cfg!(windows);

/// Only the mutable UI's own origin may be shown in the main window. This
/// blocks exfiltration through `location = "https://…?data"`.
pub fn is_ui_url(url: &Url) -> bool {
    match url.scheme() {
        "ui" => true,
        "http" | "https" => url.host_str() == Some("ui.localhost"),
        "about" => url.as_str() == "about:blank",
        _ => false,
    }
}

/// Navigation guard for the main window: the AI-written UI's origin, plus the
/// bundled setup page, but only by the core's own address and only while the core
/// has asked for setup (so the mutable UI can never navigate itself onto it).
pub fn allow_navigation(url: &Url, setup: &onboarding::SetupMode) -> bool {
    // An attached file is something a page shows, never a page itself.
    (is_ui_url(url) && attachments::requested(url.path()).is_none())
        || setup.admits(url)
}

fn bootstrap_script(config: &Config) -> String {
    let cfg = serde_json::json!({ "hotkeys": config.hotkeys }).to_string();
    let mut script = BOOTSTRAP.replace(CONFIG_PLACEHOLDER, &cfg);
    if CUSTOM_TITLEBAR {
        script.push_str("\n");
        script.push_str(&TITLEBAR.replace(TITLEBAR_PLACEHOLDER, &cfg));
    }
    script
}

pub fn bridge_exe_path() -> std::path::PathBuf {
    let name = if cfg!(windows) { "malleable-notes-mcp.exe" } else { "malleable-notes-mcp" };
    std::env::current_exe()
        .map(|p| p.with_file_name(name))
        .unwrap_or_else(|_| name.into())
}

fn open_folder(path: &std::path::Path) {
    let cmd = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(cmd).arg(path).spawn();
}

fn copy(app: &AppHandle, text: String) {
    if let Err(e) = app.clipboard().write_text(text) {
        tracing::warn!("clipboard write failed: {e}");
    }
}

/// Do what a menu item says. Called by the native menu (macOS, Linux) and by the
/// in-window title bar (Windows) through the `menu_action` command.
pub fn run_menu_action(app: &AppHandle, id: &str) {
    let Some(state) = app.try_state::<Arc<AppState>>() else { return };
    let state = state.inner().clone();
    let result: anyhow::Result<()> = (|| {
        match id {
            // Each opens a window outside the app, and the notes page can run these: not in a stream.
            "file.open_ui" => {
                if state.throttle("open_ui", std::time::Duration::from_secs(2)) {
                    open_folder(state.ui_dir());
                }
            }
            "file.open_data" => {
                if state.throttle("open_data", std::time::Duration::from_secs(2)) {
                    open_folder(&state.paths.home);
                }
            }
            // Only asks: the screen's button makes the export (onboarding.rs, `export_notes`), so the
            // notes page can't have one copy after another written.
            "file.export" => onboarding::open(app, onboarding::Step::Export)?,
            "file.import" => onboarding::open(app, onboarding::Step::Import)?,
            "file.backups" => onboarding::open(app, onboarding::Step::Backups)?,
            "file.start_over" => onboarding::open(app, onboarding::Step::Reset)?,
            // Screens of the core: opening one changes nothing, so an interface may ask for it.
            "file.history" => onboarding::open_note_history(app, None)?,
            "file.trash" => onboarding::open(app, onboarding::Step::Trash)?,
            "file.quit" => leaving::quit(app),
            "ui.revert" => {
                if state.throttle("revert", std::time::Duration::from_millis(400)) {
                    state.revert(1)?;
                }
            }
            // Only asks: the reset itself happens on that screen, after a word is typed and a
            // button is clicked twice (onboarding.rs, `reset_ui`).
            "ui.reset" => onboarding::open(app, onboarding::Step::ResetUi)?,
            "ui.reload" => {
                if state.throttle("reload", std::time::Duration::from_millis(300)) {
                    state.reload.request();
                }
            }
            "ui.devtools" => {
                if let Some(w) = app.get_webview("main") {
                    w.open_devtools();
                }
            }
            "ai.command_bar" => {
                if state.throttle("command_bar", std::time::Duration::from_millis(250)) {
                    command_bar::show(app)?;
                }
            }
            "ai.setup" => onboarding::open(app, onboarding::Step::AiSettings)?,
            "ai.local_models" => onboarding::open(app, onboarding::Step::LocalModels)?,
            "help.welcome" => onboarding::open(app, onboarding::Step::Welcome)?,
            // Small dialogs over the page that is showing, not screens of their own.
            "help.shortcuts" => dialogs::show(app, &dialogs::shortcuts(&state.config.hotkeys, CUSTOM_TITLEBAR))?,
            "help.about" => {
                let renamed = !state.ai.custom_app_name().is_empty();
                let version = app.package_info().version.to_string();
                dialogs::show(app, &dialogs::about(&state.ai.app_name(), renamed, &version, &state.config.hotkeys))?
            }
            "help.usage" => onboarding::open(app, onboarding::Step::Usage)?,
            "help.ideas" => onboarding::open(app, onboarding::Step::Ideas)?,
            "ui.libraries" => onboarding::open(app, onboarding::Step::Libraries)?,
            menu::ALL_CHANGES_ID => onboarding::open(app, onboarding::Step::History)?,
            "ui.tidy" => {
                // Older UIs lack the feature registry the request relies on.
                state.ensure_feature_registry()?;
                command_bar::show_with(app, Some(command_bar::TIDY_PROMPT.to_string()))?
            }
            "ai.copy_claude" => copy(app, mcp_setup::claude_command()),
            "ai.copy_json" => copy(app, mcp_setup::json_config()),
            // Not a copy: the token is a secret, and on Windows the menu is page code that the
            // AI-written UI could run without the user. A screen shows it and copies on a click.
            "ai.http" => onboarding::open(app, onboarding::Step::Http)?,
            other => {
                if let Some(commit) = other.strip_prefix("ui.restore:") {
                    // The notes page can run this with any text, which must not end up quoted on one
                    // of the app's own screens (or in its log).
                    if commit.chars().all(|c| c.is_ascii_hexdigit()) {
                        state.restore(commit)?;
                    } else {
                        tracing::warn!("asked to restore something that is not a version");
                    }
                } else if let Some(note) = other.strip_prefix("file.history:") {
                    onboarding::open_note_history(app, Some(note))?;
                } else if let Some(name) = other.strip_prefix(menu::THEME_PREFIX) {
                    // UI, Theme: the same choice the welcome flow's Appearance step makes.
                    let chosen = appearance::Appearance::parse(name)
                        .ok_or_else(|| anyhow::anyhow!("unknown theme {name:?}"))?;
                    // A menu has nowhere of its own to say why nothing happened.
                    if let Err(e) = state.ai.set_appearance(chosen) {
                        return onboarding::show_problem(app, None, format!("{e:#}"));
                    }
                    appearance::apply(app, chosen);
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        tracing::warn!("menu action {id} failed: {e:#}");
        state.reload.report_error(&format!("[MenuAction] {id} failed: {e:#}"));
        // A menu has nowhere of its own to say why nothing happened.
        let heading = match id {
            "ui.revert" => Some(onboarding::NOT_UNDONE),
            _ if id.starts_with("ui.restore:") => Some("Nothing was restored"),
            _ => None,
        };
        if heading.is_some() {
            if let Err(e) = onboarding::show_problem(app, heading, format!("{e:#}")) {
                tracing::warn!("could not say so: {e:#}");
            }
        }
    }
}

/// Snippets for connecting external agents (filled in by the MCP layer).
pub mod mcp_setup {
    use super::*;

    pub fn claude_command() -> String {
        format!(
            "claude mcp add malleable-notes -- \"{}\"",
            bridge_exe_path().display()
        )
    }

    pub fn json_config() -> String {
        let cfg = serde_json::json!({
            "mcpServers": {
                "malleable-notes": {
                    "command": bridge_exe_path().to_string_lossy(),
                    "args": []
                }
            }
        });
        serde_json::to_string_pretty(&cfg).unwrap()
    }

    /// The HTTP endpoint's address.
    pub fn http_url(state: &AppState) -> String {
        format!("http://127.0.0.1:{}/mcp", state.config.mcp.http_port)
    }

    /// What "Copy address and token" puts on the clipboard: the address, the header with the
    /// token, and the Claude Code command. The token lets any program read and change the notes
    /// and the interface, so only the HTTP setup screen (through `setup_call`) uses this; no
    /// command the notes page can reach hands it out.
    pub fn http_info(state: &AppState) -> anyhow::Result<String> {
        let token = config::load_or_create_token(&state.paths.token_path)?;
        let url = http_url(state);
        Ok(format!(
            "URL: {url}\nHeader: Authorization: Bearer {token}\n\nClaude Code:\nclaude mcp add --transport http malleable-notes {url} --header \"Authorization: Bearer {token}\""
        ))
    }
}

pub fn run() {
    applog::init(Paths::resolve().ok().map(|p| p.home).as_deref());
    if let Err(e) = try_run() {
        applog::start_failed(&format!("{e:#}"));
    }
}

fn try_run() -> anyhow::Result<()> {
    let paths = Paths::resolve()?;
    let fresh = paths.ensure()?;
    if fresh {
        tracing::info!("extracted default UI to {}", paths.ui_dir.display());
    }
    let (config, config_problem) = Config::load_or_recover(&paths.config_path)?;
    let protocol_root = paths.ui_dir.clone();
    // The base look, shared with the `ui://` handler (which tags HTML with it).
    let look = appearance::Shared::new(config.appearance);
    let protocol_look = look.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // `get_window`, not `get_webview_window`: the main window also hosts the AI panel's
            // web view, and Tauri then no longer counts it as a webview window.
            // A second launch while the app is closing keeps it open instead of showing a window
            // that is about to go.
            leaving::cancel(app);
            if let Some(w) = app.get_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .register_asynchronous_uri_scheme_protocol("ui", move |ctx, request, responder| {
            let root = protocol_root.clone();
            let look = protocol_look.get();
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                // `/_attachments/<id>` is a file of the user's; everything else, the interface's.
                let attached = attachments::requested(request.uri().path())
                    .zip(app.try_state::<Arc<AppState>>());
                responder.respond(match attached {
                    Some((id, state)) => attachments::serve(&state.db, &state.paths.home, &id, &request),
                    None => protocol::handle(&root, &request, look),
                });
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::items_list,
            commands::items_get,
            commands::items_upsert,
            commands::items_delete,
            commands::items_search,
            commands::attachment_add,
            commands::attachments_list,
            commands::voice_transcribe,
            commands::speech_speak,
            commands::speech_voices,
            commands::ui_revert,
            commands::ui_reload,
            commands::ui_ready,
            commands::report_ui_error,
            commands::command_bar_toggle,
            commands::app_status,
            commands::app_usage,
            commands::menu_action,
            commands::ui_history,
            commands::window_control,
            links::link_open,
            links::attachment_open,
            links::link_pending,
            links::link_answer,
            command_bar::command_bar_hide,            command_bar::command_bar_resize,
            command_bar::dock_width,
            panel_theme::panel_theme,
            command_bar::acp_prompt,
            command_bar::acp_cancel,
            command_bar::acp_undo_stopped,
            command_bar::acp_new_session,
            command_bar::acp_permission_respond,
            command_bar::acp_status,
            command_bar::acp_subscribe,
            command_bar::acp_options,
            command_bar::acp_set_option,
            command_bar::acp_startup,
            command_bar::acp_held,
            command_bar::acp_release,
            command_bar::command_bar_take_prefill,
            command_bar::note_open,
            command_bar::note_open_reply,
            onboarding::setup_call,
        ])
        .on_menu_event(|app, event| run_menu_action(app, event.id().as_ref()))
        .on_window_event(|window, event| {
            // Alt+F4, the title bar's close button and the like: the page saves first.
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    leaving::quit(window.app_handle());
                }
            }
            // The AI panel is docked inside the main window, so it follows the window's size.
            if window.label() == "main"
                && matches!(
                    event,
                    tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. }
                )
            {
                if let Err(e) = command_bar::layout(window.app_handle()) {
                    tracing::debug!("AI panel layout failed: {e:#}");
                }
                if let Err(e) = links::layout(window.app_handle()) {
                    tracing::debug!("link card layout failed: {e:#}");
                }
            }
        })
        .setup(move |app| {
            // Not returned to Tauri, which would panic with only half of the reason.
            if let Err(e) = set_up(app, paths, config, config_problem, look) {
                applog::start_failed(&format!("{e:#}"));
            }
            applog::started();
            Ok(())
        })
        .build(tauri::generate_context!())
        .context("building the Tauri application")?
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                // Tell the agent to shut down. Nothing is waited for: a command-line agent is
                // ended by Windows with the app (see acp/process.rs), however the app ends.
                if let Some(hub) = app.try_state::<Arc<acp::AgentHub>>() {
                    hub.new_session();
                }
            }
        });
    Ok(())
}

/// Open the notes and the rest, start what runs alongside, and make the main window.
fn set_up(
    app: &mut tauri::App,
    paths: Paths,
    config: Config,
    config_problem: Option<String>,
    look: appearance::Shared,
) -> anyhow::Result<()> {
    let handle = app.handle().clone();
    // A damaged database is set aside rather than stopping the app (backup.rs).
    let (db, damaged) = backup::open_notes(&paths.home, &paths.db_path).context("opening notes.db")?;
    let snapshots = Arc::new(Snapshots::open_or_init(&paths.ui_dir)?);
    // After the app was updated: what changed in its default interface, brought into this one as one
    // version (snapshot/update.rs). What clashed with the AI's changes is left for it, in UPDATE.md.
    let update_prompt = match snapshots.update_default(&crate::paths::DefaultUi::embedded()) {
        Ok(Some(done)) => {
            tracing::info!(
                "default interface {}: {} replaced, {} merged, {} added, {} removed, {} left for the AI",
                done.release,
                done.replaced.len(),
                done.merged.len(),
                done.added.len(),
                done.removed.len(),
                done.left.len()
            );
            done.prompt()
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("could not bring in the new default interface: {e:#}");
            None
        }
    };

    let reload_handle = handle.clone();
    let reload = ReloadBus::new(
        Arc::new(move || onboarding::reload_notes(&reload_handle)),
        paths.errors_log.clone(),
    );
    let menu_handle = handle.clone();
    let on_change: state::Hook = Arc::new(move || menu::refresh_history(&menu_handle));
    let state = Arc::new(AppState::new(
        paths.clone(),
        config.clone(),
        db,
        snapshots.clone(),
        reload.clone(),
        on_change.clone(),
    ));
    app.manage(state.clone());
    app.manage(Arc::new(usage::DiskCache::default())); // the size readout's kept disk figures
    backup::start(state.clone()); // a daily copy of the notes database
    snapshot::start_housekeeping(snapshots.clone()); // packs the interface history's files now and then
    reminders::start(state.clone(), app.config().identifier.clone()); // desktop notifications
    let hub = acp::AgentHub::new(handle.clone(), state.clone());
    // When an AI asks for notes it may not read yet, the panel asks the user. (A weak
    // reference: the hub holds the state, and the state holds this hook.)
    let asker = Arc::downgrade(&hub);
    let _ = state.on_notes_refused.set(Arc::new(move |who| {
        if let Some(hub) = asker.upgrade() {
            hub.notes_consent_needed(who);
        }
    }));
    // When a tool from outside is held back from changing the app, open the panel and ask.
    let app_handle = handle.clone();
    let _ = state.on_change_held.set(Arc::new(move || {
        let app = app_handle.clone();
        // Not on this thread: opening the panel for the first time creates its web view.
        tauri::async_runtime::spawn_blocking(move || {
            if !command_bar::is_open(&app) {
                if let Err(e) = command_bar::show(&app) {
                    tracing::warn!("could not open the AI panel to ask about a change: {e:#}");
                }
            }
            if let Some(hub) = app.try_state::<Arc<acp::AgentHub>>() {
                hub.change_consent_needed();
            }
        });
    }));
    app.manage(hub);
    app.manage(look.clone());
    // A settings file that could not be read is said so on screen, before anything else.
    let mut problems: Vec<String> =
        config_problem.into_iter().chain(ai::secrets_problem(&paths.secrets_path)).collect();
    let intent = onboarding::Intent::new();
    if !problems.is_empty() {
        // Both at once is rare: the settings screen then also says where the notes are.
        if let Some(said) = &damaged {
            problems.push(format!("{said} Choose File, Restore a Backup to get your notes back."));
        }
        tracing::warn!("{}", problems.join(" "));
        *intent.0.lock().unwrap() = onboarding::Step::Problem;
    } else if damaged.is_some() {
        *intent.0.lock().unwrap() = onboarding::Step::Backups;
    }
    // First launch starts on the welcome screen, inside the main window.
    let setup_mode = onboarding::SetupMode::new(
        !state.ai.welcome_done() || !problems.is_empty() || damaged.is_some(),
    );
    app.manage(intent);
    app.manage(onboarding::Problem(std::sync::Mutex::new((None, problems.join("\n\n")))));
    app.manage(onboarding::Damaged(std::sync::Mutex::new(damaged)));
    app.manage(onboarding::HistoryNote::default());
    app.manage(command_bar::PendingPrefill::default());
    app.manage(command_bar::PendingOpen::default());
    app.manage(command_bar::Dock::default());
    app.manage(panel_theme::Current::default());
    app.manage(links::Pending::default());
    app.manage(setup_mode.clone());

    let watcher = watcher::start(snapshots, reload, on_change)?;
    app.manage(std::sync::Mutex::new(Some(watcher)));

    // MCP: local socket (for the stdio bridge) and loopback HTTP. Both want the token,
    // so it is read (or made) once, here, before either starts: the bridge reads the
    // same file when it connects, and two first-run reads could each make a different one.
    let token = config::load_or_create_token(&paths.token_path)?;
    let socket_state = state.clone();
    let socket_token = token.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = mcp::socket::serve(socket_state, socket_token).await {
            tracing::error!("MCP socket server stopped: {e:#}");
        }
    });
    if config.mcp.http_enabled {
        let http_state = state.clone();
        let port = config.mcp.http_port;
        tauri::async_runtime::spawn(async move {
            if let Err(e) = mcp::http::serve(http_state, port, token).await {
                tracing::error!("MCP HTTP server stopped: {e:#}");
            }
        });
    }

    let in_setup = setup_mode.is_active();
    let start = if in_setup {
        WebviewUrl::External(setup_mode.url())
    } else {
        WebviewUrl::CustomProtocol(Url::parse(ui_base_url())?.join("index.html")?)
    };
    let base = state.ai.appearance();
    let mut main = WebviewWindowBuilder::new(app, "main", start)
        .title(state.ai.app_name())
        .inner_size(1180.0, 780.0)
        .min_inner_size(520.0, 380.0)
        // Force the frame (title bar, menu bar) to the chosen look; None follows the system.
        .theme(base.window_theme())
        .initialization_script_for_all_frames(webview_args::NO_WEBRTC)
        .initialization_script(bootstrap_script(&config))
        // No route to the network: the first is for Windows, the second for macOS and Linux.
        .additional_browser_args(webview_args::BROWSER_ARGS)
        .proxy_url(webview_args::dead_proxy())
        .on_navigation(move |url| {
            let ok = allow_navigation(url, &setup_mode);
            if !ok {
                tracing::warn!("blocked navigation to {}", applog::site(url));
            }
            ok
        })
        .on_new_window(|url, _| {
            tracing::warn!("blocked new window for {}", applog::site(&url));
            NewWindowResponse::Deny
        })
        // Let the page use HTML5 drag and drop (Kanban boards etc.).
        .disable_drag_drop_handler();
    if let Some(bg) = base.background() {
        main = main.background_color(bg); // no white flash before the first paint
    }
    if CUSTOM_TITLEBAR {
        // The page draws its own bar (menus, drag area, window buttons): see titlebar.js.
        main = main.decorations(false);
    } else {
        main = main.menu(menu::build(&handle, &state)?);
        menu::refresh_history(&handle);
    }
    main.build()?;

    // An update left changes for the AI: the panel opens with the request in its box, not sent. Not
    // over a setup screen; the request is also in UPDATE.md, which the AI sees among the files.
    if let Some(prompt) = update_prompt.filter(|_| !in_setup) {
        let app = handle.clone();
        // Not on this thread: opening the panel for the first time creates its web view.
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = command_bar::show_with(&app, Some(prompt)) {
                tracing::warn!("could not open the AI panel after the update: {e:#}");
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ui_origin_is_navigable() {
        for ok in ["http://ui.localhost/index.html", "ui://localhost/x", "about:blank"] {
            assert!(is_ui_url(&Url::parse(ok).unwrap()), "{ok}");
        }
        for bad in [
            "https://example.com/?d=1",
            "http://ui.localhost.evil.com/",
            "file:///C:/Windows/win.ini",
            "http://ipc.localhost/x",
        ] {
            assert!(!is_ui_url(&Url::parse(bad).unwrap()), "{bad}");
        }
    }

    #[test]
    fn setup_page_is_reachable_only_when_the_core_asked_for_it() {
        let (on, off) = (onboarding::SetupMode::new(true), onboarding::SetupMode::new(false));
        assert!(allow_navigation(&on.url(), &on));
        assert!(!allow_navigation(&off.url(), &off), "the UI can't send itself to the setup page");
        let mut bare = on.url();
        bare.set_query(None);
        assert!(!allow_navigation(&bare, &on), "only by the address the core made");
        bare.set_query(Some("key=guess"));
        assert!(!allow_navigation(&bare, &on));
        let ui = Url::parse("http://ui.localhost/index.html").unwrap();
        assert!(allow_navigation(&ui, &off) && allow_navigation(&ui, &on));
        for bad in [
            "https://example.com/",
            "http://tauri.localhost/command-bar.html",
            "http://ipc.localhost/x",
            "http://ui.localhost/_attachments/abc",
            "ui://localhost/%5Fattachments/abc",
        ] {
            let u = Url::parse(bad).unwrap();
            assert!(!allow_navigation(&u, &on), "{bad}");
        }
    }

    #[test]
    fn bootstrap_gets_config() {
        let s = bootstrap_script(&Config::default());
        // The placeholders are the `/*…*/` comments; titlebar.js also uses the bare name as a window flag.
        assert!(!s.contains("/*__MALLEABLE_CONFIG__*/"));
        assert!(!s.contains("/*__MALLEABLE_TITLEBAR__*/"));
        assert!(s.contains("CmdOrCtrl+Shift+Z"));
        assert_eq!(s.contains("mn-titlebar"), CUSTOM_TITLEBAR);
    }
}
