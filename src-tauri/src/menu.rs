//! Native menu bar (macOS and Linux; Windows draws the same menus in its in-window
//! title bar, see `titlebar.js`): the escape hatch that keeps working even when the
//! AI-written UI is blank or broken.

use std::sync::Arc;

use anyhow::Result;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::state::AppState;

pub const HISTORY_MENU_ID: &str = "ui.history";
const HISTORY_ITEMS: usize = 12;

/// Holds the "Restore version" submenu so it can be rebuilt after commits.
pub struct HistoryMenu(pub Submenu<Wry>);

pub fn build(app: &AppHandle, state: &AppState) -> Result<Menu<Wry>> {
    let hk = &state.config.hotkeys;
    let file = SubmenuBuilder::new(app, "&File")
        .item(&MenuItemBuilder::with_id("file.open_ui", "Open &UI Folder").build(app)?)
        .item(&MenuItemBuilder::with_id("file.open_data", "Open &Data Folder").build(app)?)
        .item(&MenuItemBuilder::with_id("file.export", "&Export Notes").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("file.start_over", "Start &Over…").build(app)?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some("&Quit"))?)
        .build()?;

    let history = SubmenuBuilder::with_id(app, HISTORY_MENU_ID, "Restore &Version").build()?;
    let ui = SubmenuBuilder::new(app, "&UI")
        .item(
            &MenuItemBuilder::with_id("ui.revert", "&Revert Last UI Change")
                .accelerator(&hk.revert)
                .build(app)?,
        )
        .item(&history)
        .item(&MenuItemBuilder::with_id("ui.reset", "Reset to &Default UI").build(app)?)
        .item(&MenuItemBuilder::with_id("ui.tidy", "Tidy &Up UI…").build(app)?)
        .separator()
        .item(
            &MenuItemBuilder::with_id("ui.reload", "Re&load UI")
                .accelerator(&hk.reload)
                .build(app)?,
        )
        .item(&MenuItemBuilder::with_id("ui.devtools", "Developer &Tools").build(app)?)
        .build()?;

    let ai = SubmenuBuilder::new(app, "&AI")
        .item(
            &MenuItemBuilder::with_id("ai.command_bar", "AI &Panel")
                .accelerator(&hk.command_bar)
                .build(app)?,
        )
        .item(&MenuItemBuilder::with_id("ai.setup", "Set &Up AI…").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("ai.copy_claude", "Copy Claude Code &Setup Command").build(app)?)
        .item(&MenuItemBuilder::with_id("ai.copy_json", "Copy MCP Config (&JSON)").build(app)?)
        .item(&MenuItemBuilder::with_id("ai.copy_http", "Copy &HTTP Endpoint and Token").build(app)?)
        .build()?;

    let help = SubmenuBuilder::new(app, "&Help")
        .item(&MenuItemBuilder::with_id("help.welcome", "&Welcome Tour…").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("help.about", "&About Malleable Notes").build(app)?)
        .build()?;

    let mut menu = MenuBuilder::new(app);
    #[cfg(target_os = "macos")]
    {
        let edit = SubmenuBuilder::new(app, "Edit")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .select_all()
            .build()?;
        menu = menu.item(&edit);
    }
    menu = menu.item(&file).item(&ui).item(&ai).item(&help);
    let menu = menu.build()?;
    app.manage(HistoryMenu(history));
    Ok(menu)
}

/// Rebuild the "Restore Version" submenu from git history.
pub fn refresh_history(app: &AppHandle) {
    let (Some(state), Some(menu)) = (
        app.try_state::<Arc<AppState>>(),
        app.try_state::<HistoryMenu>(),
    ) else {
        return;
    };
    let Ok(history) = state.snapshots.history(HISTORY_ITEMS) else {
        return;
    };
    let sub = &menu.0;
    if let Ok(items) = sub.items() {
        for item in items {
            let _ = sub.remove(&item);
        }
    }
    for (i, c) in history.iter().enumerate() {
        let mut label: String = c.summary.chars().take(70).collect();
        if i == 0 {
            label = format!("{label}   (current)");
        }
        let text = format!("{}  {}", c.short_id, label);
        if let Ok(item) = MenuItemBuilder::with_id(format!("ui.restore:{}", c.id), text)
            .enabled(i != 0)
            .build(app)
        {
            let _ = sub.append(&item);
        }
    }
}
