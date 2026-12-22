//! Giving the notes page the chance to save before it goes.
//!
//! A reload lets a page send what it holds from `pagehide`. Closing the app does not, and neither
//! does one of the app's own screens taking its place: whatever the page sends then is lost. So in
//! those two cases the core sends it a `pagehide` of its own first, while it can still act on it,
//! and waits a moment. A page that is broken or stuck costs only that moment.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager, Url, Webview};

use crate::onboarding::SetupMode;
use crate::state::AppState;

const PAGEHIDE: &str = "window.dispatchEvent(new PageTransitionEvent('pagehide'))";

/// What the page is given before one of the app's screens takes its place.
const BEFORE_A_SCREEN: Duration = Duration::from_millis(150);
/// What it is given before the app closes: long enough also for an interface that only saves after
/// a short pause in typing and does nothing on `pagehide`. The window is already hidden by then, so
/// the user does not sit through it; and a hidden page's timers can be held back to one a second,
/// which is why this is longer than the 400 ms pause itself.
const BEFORE_CLOSING: Duration = Duration::from_millis(1200);
/// How long a save still being written is waited for.
const LONGEST_WRITE: Duration = Duration::from_secs(3);

/// Set while the app is closing; `quit` does nothing a second time.
static CLOSING: AtomicBool = AtomicBool::new(false);
/// Which close is the current one. `cancel` moves it on, and a close that finds it moved does not exit.
static CLOSE_ID: AtomicU64 = AtomicU64::new(0);
/// Whether the notes page was told it is going, so a cancelled close knows to start it afresh.
static PAGE_TOLD: AtomicBool = AtomicBool::new(false);

fn tell(page: &Webview) {
    if let Err(e) = page.eval(PAGEHIDE) {
        tracing::debug!("could not tell the page it is going: {e}");
    }
}

/// Close the app, after the notes page has had its chance to save.
///
/// The window goes at once: the wait for the page to save, and the shutdown of the web views, happen
/// behind it, so clicking the close button feels instant.
pub fn quit(app: &AppHandle) {
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let id = CLOSE_ID.fetch_add(1, Ordering::SeqCst) + 1;
    let mut wait = Duration::ZERO; // the app's own screens have nothing to save
    PAGE_TOLD.store(false, Ordering::SeqCst);
    if app.try_state::<SetupMode>().is_none_or(|mode| !mode.is_active()) {
        if let Some(page) = app.get_webview("main") {
            tell(&page);
            PAGE_TOLD.store(true, Ordering::SeqCst);
            wait = BEFORE_CLOSING;
        }
    }
    // After the page has been told: the script is already on its way.
    if let Some(window) = app.get_window("main") {
        if let Err(e) = window.hide() {
            tracing::debug!("could not hide the window while closing: {e}");
        }
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(wait).await;
        if let Some(state) = app.try_state::<Arc<AppState>>() {
            // The database does one thing at a time, so this comes after a save being written.
            let written = state.inner().blocking(|s| Ok(s.db.count()?));
            let _ = tokio::time::timeout(LONGEST_WRITE, written).await;
        }
        if CLOSE_ID.load(Ordering::SeqCst) == id {
            app.exit(0);
        }
    });
}

/// The user started the app again while it was closing (a second launch reaches the running copy,
/// which is the one on its way out). Keep it, and put the window back. The page has saved and
/// been told it is leaving, so it is loaded again rather than left half shut down.
pub fn cancel(app: &AppHandle) {
    if !CLOSING.load(Ordering::SeqCst) {
        return;
    }
    CLOSE_ID.fetch_add(1, Ordering::SeqCst);
    CLOSING.store(false, Ordering::SeqCst);
    if PAGE_TOLD.swap(false, Ordering::SeqCst) {
        if let Some(page) = app.get_webview("main") {
            if let Err(e) = page.eval("window.location.reload()") {
                tracing::debug!("could not reload the page after a cancelled close: {e}");
            }
        }
    }
}

/// Put one of the app's screens in the page's place, after the page has had its chance to save.
pub fn to_screen(app: &AppHandle, page: Webview, screen: Url) {
    tell(&page);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(BEFORE_A_SCREEN).await;
        // Not if the screen has been left again meanwhile.
        if app.try_state::<SetupMode>().is_some_and(|mode| mode.is_active()) {
            if let Err(e) = page.navigate(screen) {
                tracing::warn!("could not open the screen: {e}");
            }
        }
    });
}
