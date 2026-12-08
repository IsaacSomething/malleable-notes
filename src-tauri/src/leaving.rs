//! Giving the notes page the chance to save before it goes.
//!
//! A reload lets a page send what it holds from `pagehide`. Closing the app does not, and neither
//! does one of the app's own screens taking its place: whatever the page sends then is lost. So in
//! those two cases the core sends it a `pagehide` of its own first, while it can still act on it,
//! and waits a moment. A page that is broken or stuck costs only that moment.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager, Url, Webview};

use crate::onboarding::SetupMode;
use crate::state::AppState;

const PAGEHIDE: &str = "window.dispatchEvent(new PageTransitionEvent('pagehide'))";

/// What the page is given before one of the app's screens takes its place.
const BEFORE_A_SCREEN: Duration = Duration::from_millis(150);
/// What it is given before the app closes: long enough also for an interface that only saves after
/// a short pause in typing and does nothing on `pagehide`.
const BEFORE_CLOSING: Duration = Duration::from_millis(600);
/// How long a save still being written is waited for.
const LONGEST_WRITE: Duration = Duration::from_secs(3);

fn tell(page: &Webview) {
    if let Err(e) = page.eval(PAGEHIDE) {
        tracing::debug!("could not tell the page it is going: {e}");
    }
}

/// Close the app, after the notes page has had its chance to save.
pub fn quit(app: &AppHandle) {
    static CLOSING: AtomicBool = AtomicBool::new(false);
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut wait = Duration::ZERO; // the app's own screens have nothing to save
    if app.try_state::<SetupMode>().is_none_or(|mode| !mode.is_active()) {
        if let Some(page) = app.get_webview("main") {
            tell(&page);
            wait = BEFORE_CLOSING;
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
        app.exit(0);
    });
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
