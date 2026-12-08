//! Web links. The web views have no route to the network and may not navigate away, so a page
//! never follows a link itself: it hands the address to the core (`link_open`, see `bootstrap.js`),
//! the core asks the user, and only then is the address given to the system browser.
//!
//! The question is the point of this. Everything in an address is sent to the site, so a page
//! (written by an AI, maybe running a library) that could open one unasked could send note text
//! anywhere. The question is a card of its own: a web view above the page, holding a bundled page,
//! which the AI-written code can neither script nor click.
//!
//! The card is made for each question and closed with the answer, so it is always the newest web
//! view in the window, and therefore on top.
//!
//! The same card asks before an attached file is opened in another program (`attachments.rs`), for
//! the same reason: the page can make a file itself, and what opens it is outside the sandbox.

use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Rect, State, Url, Webview, WebviewUrl};

use crate::db::Attachment;
use crate::state::AppState;

/// The card's web view label (its capability file is `capabilities/link-card.json`).
pub const CARD: &str = "link-card";
const PAGE: &str = "link.html";
/// The card's size in CSS pixels. The window is never smaller than this (see `lib.rs`).
const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 300.0;
/// Longer than this is refused: the user could not be expected to read it.
const MAX_ADDRESS: usize = 2000;

/// What the card is asking about.
#[derive(Clone)]
enum Ask {
    Link(Url),
    File(Attachment),
}

/// The question, from the moment it is asked until it is answered.
#[derive(Default)]
pub struct Pending(Mutex<Option<Ask>>);

/// What the card shows.
#[derive(Debug, Serialize)]
pub struct Question {
    /// `link`, `file` (it will be opened) or `folder` (it will only be shown where it is).
    kind: &'static str,
    /// The host the browser will contact, or the file's name. Non-Latin host names come out in
    /// their `xn--` form, so one that only looks like a known site does not read like it.
    site: String,
    /// The whole address, exactly as it will be opened; or what sort of file it is.
    address: String,
    /// What the card sends back to agree.
    answer: String,
}

/// `address` as it would be opened, if it is a web address the app is willing to offer.
pub fn checked(address: &str) -> Result<Url, &'static str> {
    const TOO_LONG: &str = "that address is too long to open";
    if address.len() > MAX_ADDRESS {
        return Err(TOO_LONG);
    }
    let url = Url::parse(address).map_err(|_| "that is not a web address")?;
    // Nothing else: other schemes start programs, open files or run script.
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https links can be opened");
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("that address names no site");
    }
    // "https://bank.example@evil.example" goes to evil.example.
    if !url.username().is_empty() || url.password().is_some() {
        return Err("addresses with a user name or password in them are not opened");
    }
    // Percent-encoding can make the address that is opened longer than the one given.
    if url.as_str().len() > MAX_ADDRESS {
        return Err(TOO_LONG);
    }
    Ok(url)
}

fn question(url: &Url) -> Question {
    let host = url.host_str().unwrap_or_default();
    let site = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    Question { kind: "link", site, address: url.as_str().to_string(), answer: url.as_str().to_string() }
}

fn file_question(file: &Attachment) -> Question {
    let size = match file.size {
        n if n < 1024 => format!("{n} bytes"),
        n if n < 1024 * 1024 => format!("{} KB", n / 1024),
        n => format!("{:.1} MB", n as f64 / (1024.0 * 1024.0)),
    };
    let sort = match std::path::Path::new(&file.name).extension() {
        Some(e) => format!("{} file", e.to_string_lossy().to_uppercase()),
        None => "File".to_string(),
    };
    Question {
        kind: if crate::attachments::may_open(&file.name) { "file" } else { "folder" },
        site: file.name.clone(),
        address: format!("{sort}, {size}"),
        answer: file.id.clone(),
    }
}

/// Hand an address to the system browser. The caller has decided it may be opened.
pub(crate) fn launch(url: &str) -> std::io::Result<()> {
    // No shell in between: the address is one argument, whatever characters it holds.
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn().map(|_| ())
}

/// Keep the card in the middle of the window. A no-op while there is none.
pub fn layout(app: &AppHandle) -> Result<()> {
    let Some(card) = app.get_webview(CARD) else { return Ok(()) };
    let window = app.get_window("main").context("main window not found")?;
    let scale = window.scale_factor()?;
    let size = window.inner_size()?;
    if size.width == 0 || size.height == 0 {
        return Ok(()); // minimised
    }
    let width = ((WIDTH * scale).round() as u32).min(size.width);
    let height = ((HEIGHT * scale).round() as u32).min(size.height);
    card.set_bounds(Rect {
        position: PhysicalPosition::new(((size.width - width) / 2) as i32, ((size.height - height) / 2) as i32).into(),
        size: PhysicalSize::new(width, height).into(),
    })?;
    Ok(())
}

/// Creating a web view must not happen on the main thread on Windows, which is why the caller is
/// an async command.
fn show(app: &AppHandle) -> Result<()> {
    let window = app.get_window("main").context("main window not found")?;
    let look = crate::appearance::current(app);
    let mut builder = WebviewBuilder::new(CARD, WebviewUrl::App(PAGE.into()))
        .initialization_script(crate::appearance::script(look))
        // The same as the other web views', which it has to be: they share a data folder.
        .additional_browser_args(crate::webview_args::BROWSER_ARGS)
        .proxy_url(crate::webview_args::dead_proxy())
        .on_navigation(|url| crate::onboarding::is_bundled_page(url, PAGE) || url.as_str() == "about:blank")
        .on_new_window(|_, _| NewWindowResponse::Deny);
    if let Some(bg) = look.background() {
        builder = builder.background_color(bg);
    }
    let card = window.add_child(builder, PhysicalPosition::new(0, 0), PhysicalSize::new(1, 1))?;
    layout(app)?;
    card.set_focus()?;
    Ok(())
}

/// Take the card away without opening anything.
pub fn dismiss(app: &AppHandle) {
    if let Some(pending) = app.try_state::<Pending>() {
        pending.0.lock().unwrap().take();
    }
    if let Some(card) = app.get_webview(CARD) {
        let _ = card.close();
        if let Some(page) = app.get_webview("main") {
            let _ = page.set_focus();
        }
    }
}

/// A page asks to open a web link. Nothing is opened here: this only puts the question up.
#[tauri::command]
pub async fn link_open(app: AppHandle, state: State<'_, std::sync::Arc<AppState>>, url: String) -> Result<(), String> {
    let url = checked(&url)?;
    ask(&app, &state, Ask::Link(url))
}

/// A page asks to open an attached file. As with a link, this only puts the question up.
#[tauri::command]
pub async fn attachment_open(app: AppHandle, state: State<'_, std::sync::Arc<AppState>>, id: String) -> Result<(), String> {
    let found = state.inner().blocking(move |s| Ok(s.db.attachment(&id)?)).await.map_err(|e| e.to_string())?;
    ask(&app, &state, Ask::File(found.ok_or("there is no such attachment")?))
}

fn ask(app: &AppHandle, state: &AppState, question: Ask) -> Result<(), String> {
    // One question at a time, and the one on screen is not swapped for another.
    if app.get_webview(CARD).is_some() || !state.throttle("link", Duration::from_millis(700)) {
        return Ok(());
    }
    let pending = app.state::<Pending>();
    *pending.0.lock().unwrap() = Some(question);
    show(app).map_err(|e| {
        pending.0.lock().unwrap().take();
        format!("{e:#}")
    })
}

/// Only the card itself may fetch the question and answer it. The capability file says so too, but
/// those are matched by window as well, and every web view here shares one window.
fn from_card(webview: &Webview) -> Result<(), String> {
    let bundled = webview.url().is_ok_and(|u| crate::onboarding::is_bundled_page(&u, PAGE));
    if webview.label() == CARD && bundled {
        Ok(())
    } else {
        Err("not available here".into())
    }
}

#[tauri::command]
pub async fn link_pending(webview: Webview, pending: State<'_, Pending>) -> Result<Option<Question>, String> {
    from_card(&webview)?;
    Ok(pending.0.lock().unwrap().as_ref().map(|asked| match asked {
        Ask::Link(url) => question(url),
        Ask::File(file) => file_question(file),
    }))
}

/// The user's answer: `open` is the address (or the file) the card showed, or nothing for "Cancel".
/// Sending back what was shown means that what was read is what opens.
#[tauri::command]
pub async fn link_answer(
    app: AppHandle,
    webview: Webview,
    state: State<'_, std::sync::Arc<AppState>>,
    open: Option<String>,
) -> Result<(), String> {
    from_card(&webview)?;
    let asked = app.state::<Pending>().0.lock().unwrap().clone();
    let result = match (open, asked) {
        (None, _) => Ok(()),
        (Some(id), Some(Ask::File(file))) if id == file.id => {
            crate::attachments::open_outside(&state.paths.home, &file).map_err(|e| format!("{e:#}"))
        }
        (Some(_), Some(Ask::File(_))) => Err("that is not what was asked about".to_string()),
        (Some(address), _) => checked(&address).map_err(String::from).and_then(|url| {
            launch(url.as_str()).map_err(|e| format!("the browser could not be started: {e}"))
        }),
    };
    if result.is_ok() {
        dismiss(&app); // on a failure the card stays, to say what went wrong
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_are_offered() {
        for ok in ["https://example.com", "http://localhost:3000/a?b=c#d", "https://en.wikipedia.org/wiki/A_(b)"] {
            assert!(checked(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn nothing_that_is_not_a_web_address_is_offered() {
        for bad in [
            "",
            "example.com",
            "/relative",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,x",
            "ms-settings:privacy",
            "mailto:a@example.com",
            "ui://localhost/index.html",
            "https://",
            "https://bank.example@evil.example/",
            "https://user:secret@example.com/",
        ] {
            assert!(checked(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_address_too_long_to_read_is_refused() {
        let long = format!("https://example.com/?d={}", "a".repeat(MAX_ADDRESS));
        assert!(checked(&long).is_err());
        // Short as typed, long once encoded.
        let grows = format!("https://example.com/{}", "é".repeat(600));
        assert!(grows.len() <= MAX_ADDRESS && checked(&grows).is_err());
    }

    #[test]
    fn the_card_shows_where_the_browser_will_really_go() {
        let q = question(&checked("https://аpple.com:8443/x y").unwrap()); // a Cyrillic first letter
        assert!(q.site.starts_with("xn--") && q.site.ends_with(":8443"), "{}", q.site);
        assert!(q.address.ends_with("/x%20y"), "{}", q.address);
    }
}
