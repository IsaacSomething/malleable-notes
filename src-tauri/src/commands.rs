//! Tauri IPC commands. Which window may call which command is enforced by the
//! capability files (see `build.rs` and `capabilities/`).

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, State, Webview, Window};

use crate::acp::{AgentHub, Status};
use crate::db::{Item, ItemUpsertInput, ListFilter};
use crate::snapshot::CommitInfo;
use crate::state::AppState;

type S<'a> = State<'a, Arc<AppState>>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub async fn items_list(state: S<'_>, filter: Option<ListFilter>) -> Result<Vec<Item>, String> {
    state.db.list(&filter.unwrap_or_default()).map_err(err)
}

#[tauri::command]
pub async fn items_get(state: S<'_>, id: String) -> Result<Option<Item>, String> {
    state.db.get(&id).map_err(err)
}

#[tauri::command]
pub async fn items_upsert(state: S<'_>, item: ItemUpsertInput) -> Result<Item, String> {
    state.db.upsert(item).map_err(err)
}

#[tauri::command]
pub async fn items_delete(state: S<'_>, id: String) -> Result<bool, String> {
    state.db.delete(&id).map_err(err)
}

#[tauri::command]
pub async fn items_search(state: S<'_>, query: String) -> Result<Vec<Item>, String> {
    state.db.search(&query).map_err(err)
}

#[tauri::command]
pub async fn ui_revert(state: S<'_>, steps: Option<usize>) -> Result<Option<CommitInfo>, String> {
    if !state.throttle("revert", Duration::from_millis(400)) {
        return Ok(None);
    }
    state.revert(steps.unwrap_or(1)).map(Some).map_err(err)
}

#[tauri::command]
pub async fn ui_reset_default(state: S<'_>) -> Result<(), String> {
    state.reset_to_default().map_err(err)
}

#[tauri::command]
pub async fn ui_reload(state: S<'_>) -> Result<(), String> {
    if state.throttle("reload", Duration::from_millis(300)) {
        state.reload.request();
    }
    Ok(())
}

// These take the calling `Webview`, not a `WebviewWindow`: once the AI panel is docked in the
// main window, that window holds two web views and Tauri no longer treats it as a webview window.

#[tauri::command]
pub async fn ui_ready(state: S<'_>, webview: Webview) -> Result<(), String> {
    if webview.label() == "main" {
        state.reload.mark_ready();
    }
    Ok(())
}

#[tauri::command]
pub async fn report_ui_error(state: S<'_>, webview: Webview, payload: String) -> Result<(), String> {
    if webview.label() == "main" {
        state.reload.report_error(&payload);
    }
    Ok(())
}

/// The last change an AI made to the interface.
#[derive(Serialize)]
pub struct UiChange {
    pub summary: String,
    /// RFC 3339.
    pub time: String,
}

/// What the core knows that an interface may show, for `window.appStatus`
/// (the status bar uses it). Read-only, and nothing secret: the AI's display
/// name and state, never its address, model list or key.
#[derive(Serialize)]
pub struct AppStatus {
    pub ai: Status,
    /// Present only while the newest version of the UI is an AI change (not a
    /// restore, reset or the original), so "Undo" always means that change.
    pub last_ui_change: Option<UiChange>,
    /// What the user calls the app: the name they gave it when setting up, or the default.
    pub app_name: String,
}

fn last_ui_change(state: &AppState) -> Option<UiChange> {
    let newest = state.snapshots.history(1).ok()?.into_iter().next()?;
    let summary = newest.summary.strip_prefix("[agent] ")?.trim().to_string();
    (!summary.is_empty()).then_some(UiChange { summary, time: newest.time })
}

#[tauri::command]
pub async fn app_status(state: S<'_>, hub: State<'_, Arc<AgentHub>>) -> Result<AppStatus, String> {
    Ok(AppStatus { ai: hub.status(), last_ui_change: last_ui_change(&state), app_name: state.ai.app_name() })
}

// The in-window title bar (see `titlebar.js`) lives inside the page, so the page's own
// code can call these too. That is acceptable: every menu action is something the user
// can do from the menu anyway, none of them deletes data (Start Over only opens its
// confirmation screen, which the page cannot press), and none hands out a secret. The
// HTTP token is the one secret, so its menu item only opens a setup screen; that screen
// replaces the page, and its Copy button is a click only the user can make.

/// Run a menu item by its id, exactly as if it had been chosen in the native menu.
#[tauri::command]
pub async fn menu_action(app: AppHandle, id: String) -> Result<(), String> {
    crate::run_menu_action(&app, &id);
    Ok(())
}

/// The newest versions of the UI, for the "Restore Version" menu (newest first). Only the
/// few that menu shows; the "All changes" screen reads the full list through `setup_call`.
#[tauri::command]
pub async fn ui_history(state: S<'_>) -> Result<Vec<CommitInfo>, String> {
    state.snapshots.history(crate::menu::MENU_VERSIONS).map_err(err)
}

/// What the title bar's buttons and drag area ask of the window. Returns whether the
/// window is maximized afterwards. `native_frame` is the title bar's escape hatch:
/// if it cannot start, the window gets its normal frame back.
#[tauri::command]
pub async fn window_control(window: Window, action: String) -> Result<bool, String> {
    match action.as_str() {
        "minimize" => window.minimize().map_err(err)?,
        "toggle_maximize" => {
            if window.is_maximized().map_err(err)? {
                window.unmaximize().map_err(err)?
            } else {
                window.maximize().map_err(err)?
            }
        }
        "close" => window.close().map_err(err)?,
        "drag" => window.start_dragging().map_err(err)?,
        "native_frame" => window.set_decorations(true).map_err(err)?,
        "is_maximized" => {}
        other => return Err(format!("unknown window action {other:?}")),
    }
    window.is_maximized().map_err(err)
}

/// Ctrl+K and the status bar's AI item. Ctrl+K opens the AI panel, or moves focus into it
/// if it is already open (Ctrl+K inside the panel closes it). The status bar's item passes
/// `toggle: true` (`appStatus.openCommandBar()` in `bootstrap.js`): it opens the panel, or
/// closes it if it is open. The throttle keeps a double click from opening and closing it.
#[tauri::command]
pub async fn command_bar_toggle(app: AppHandle, state: S<'_>, toggle: Option<bool>) -> Result<(), String> {
    if state.throttle("command_bar", Duration::from_millis(250)) {
        if toggle == Some(true) && crate::command_bar::is_open(&app) {
            crate::command_bar::hide(&app).map_err(err)?;
        } else {
            crate::command_bar::show(&app).map_err(err)?;
        }
    }
    Ok(())
}
