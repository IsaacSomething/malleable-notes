//! Native menu bar (macOS and Linux; Windows draws the same menus in its in-window
//! title bar, see `titlebar.js`): the escape hatch that keeps working even when the
//! AI-written UI is blank or broken.

use std::sync::Arc;

use anyhow::Result;
use tauri::menu::{Menu, MenuBuilder, MenuItem, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::appearance::Appearance;
use crate::state::AppState;

pub const HISTORY_MENU_ID: &str = "ui.history";
/// How many versions the "Restore Version" menu lists. The rest are on the "All changes"
/// screen, which the last item of that menu opens.
pub const MENU_VERSIONS: usize = 6;
/// The menu item that opens the screen with every version. (`titlebar.js` uses the same id.)
pub const ALL_CHANGES_ID: &str = "ui.history_all";

/// Holds the "Restore version" submenu so it can be rebuilt after commits.
pub struct HistoryMenu(pub Submenu<Wry>);

/// Holds the "About …" item, whose text carries the app's name, so it can follow a rename.
pub struct AboutItem(pub MenuItem<Wry>);

/// Holds the items of the "Theme" submenu, so the one in use can be marked.
pub struct ThemeItems(pub Vec<(Appearance, MenuItem<Wry>)>);

/// Menu item ids of the Theme submenu are this prefix plus the theme's name (`ui.theme:dark`).
pub const THEME_PREFIX: &str = "ui.theme:";

fn about_label(name: &str) -> String {
    format!("&About {name}")
}

pub fn build(app: &AppHandle, state: &AppState) -> Result<Menu<Wry>> {
    let hk = &state.config.hotkeys;
    let file = SubmenuBuilder::new(app, "&File")
        .item(&MenuItemBuilder::with_id("file.open_ui", "Open &UI Folder").build(app)?)
        .item(&MenuItemBuilder::with_id("file.open_data", "Open &Data Folder").build(app)?)
        .item(&MenuItemBuilder::with_id("file.export", "&Export Notes").build(app)?)
        .item(&MenuItemBuilder::with_id("file.import", "&Import Notes…").build(app)?)
        .item(&MenuItemBuilder::with_id("file.backups", "Restore a &Backup…").build(app)?)
        .item(&MenuItemBuilder::with_id("file.history", "Note &History…").build(app)?)
        .item(&MenuItemBuilder::with_id("file.trash", "&Trash…").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("file.start_over", "Start &Over…").build(app)?)
        .item(&PredefinedMenuItem::quit(app, Some("&Quit"))?)
        .build()?;

    let history = SubmenuBuilder::with_id(app, HISTORY_MENU_ID, "Restore &Version").build()?;
    // The three themes (and "follow the system"); the one in use is marked by `refresh_theme`.
    let mut theme_items = Vec::new();
    let mut theme_menu = SubmenuBuilder::new(app, "&Theme");
    for a in Appearance::ALL {
        let item = MenuItemBuilder::with_id(format!("{THEME_PREFIX}{}", a.name()), a.label()).build(app)?;
        theme_menu = theme_menu.item(&item);
        theme_items.push((a, item));
    }
    let theme = theme_menu.build()?;
    let ui = SubmenuBuilder::new(app, "&UI")
        .item(
            &MenuItemBuilder::with_id("ui.revert", "&Revert Last UI Change")
                .accelerator(&hk.revert)
                .build(app)?,
        )
        .item(&history)
        .item(&MenuItemBuilder::with_id("ui.reset", "Reset to &Default UI…").build(app)?)
        .item(&MenuItemBuilder::with_id("ui.tidy", "Tidy &Up UI…").build(app)?)
        .separator()
        .item(&theme)
        .item(&MenuItemBuilder::with_id("ui.libraries", "L&ibraries…").build(app)?)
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
        .item(&MenuItemBuilder::with_id("ai.http", "&HTTP Endpoint and Token…").build(app)?)
        .build()?;

    let about = MenuItemBuilder::with_id("help.about", about_label(&state.ai.app_name())).build(app)?;
    let help = SubmenuBuilder::new(app, "&Help")
        .item(&MenuItemBuilder::with_id("help.welcome", "&Welcome Tour…").build(app)?)
        .item(&MenuItemBuilder::with_id("help.ollama", "Set Up &Ollama…").build(app)?)
        .item(&MenuItemBuilder::with_id("help.shortcuts", "&Keyboard Shortcuts…").build(app)?)
        .item(&MenuItemBuilder::with_id("help.usage", "App &Size and Usage…").build(app)?)
        .item(&MenuItemBuilder::with_id("help.ideas", "&Ideas to Build…").build(app)?)
        .separator()
        .item(&about)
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
    app.manage(AboutItem(about));
    app.manage(ThemeItems(theme_items));
    refresh_theme(app);
    Ok(menu)
}

/// Mark the theme in use in the Theme submenu: its item reads "(current)" and can't be picked.
/// Does nothing where the menus are drawn by the in-window title bar (Windows), which reads the
/// theme from the page itself.
pub fn refresh_theme(app: &AppHandle) {
    let Some(items) = app.try_state::<ThemeItems>() else { return };
    let current = crate::appearance::current(app);
    for (theme, item) in &items.0 {
        let on = *theme == current;
        let text = if on { format!("{}   (current)", theme.label()) } else { theme.label().to_string() };
        if let Err(e) = item.set_text(text).and_then(|_| item.set_enabled(!on)) {
            tracing::warn!("could not update the Theme menu: {e}");
        }
    }
}

/// Put the app's current name in the "About …" item. Does nothing where the menus are drawn
/// by the in-window title bar (Windows), which asks for the name itself.
pub fn refresh_about(app: &AppHandle) {
    let (Some(state), Some(item)) = (app.try_state::<Arc<AppState>>(), app.try_state::<AboutItem>()) else {
        return;
    };
    if let Err(e) = item.0.set_text(about_label(&state.ai.app_name())) {
        tracing::warn!("could not rename the About menu item: {e}");
    }
}

/// Rebuild the "Restore Version" submenu from git history: the newest few versions, then
/// "View All Changes…".
pub fn refresh_history(app: &AppHandle) {
    let (Some(state), Some(menu)) = (
        app.try_state::<Arc<AppState>>(),
        app.try_state::<HistoryMenu>(),
    ) else {
        return;
    };
    let Ok(history) = state.snapshots.history(MENU_VERSIONS) else {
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
    if let (Ok(separator), Ok(all)) = (
        PredefinedMenuItem::separator(app),
        MenuItemBuilder::with_id(ALL_CHANGES_ID, "View &All Changes…").build(app),
    ) {
        let _ = sub.append(&separator);
        let _ = sub.append(&all);
    }
}
