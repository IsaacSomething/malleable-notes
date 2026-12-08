//! The app's base look (light, dark or reading) and how it reaches the screen.
//!
//! The choice is stored by [`crate::ai::AiSettings`] and mirrored here in a
//! [`Shared`] cell so the `ui://` handler, which runs on other threads, can read
//! it. It takes effect in three places:
//!
//! * the **window frame**: forcing the window theme darkens the title bar (and,
//!   where the OS allows it, the native menu bar) and flips the page's
//!   `prefers-color-scheme`;
//! * **pages the AI writes**: `ui://` HTML gets `data-appearance="…"` on `<html>`
//!   before the browser parses it, so there is no flash. A restyled interface is
//!   free to ignore it;
//! * the **bundled pages** (setup, command bar), which use `shell/appearance.css`.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use tauri::window::Color;
use tauri::{AppHandle, Manager, Theme};

pub use crate::config::Appearance;

/// The page colour of the dark base. It is the grey the native menu bar paints
/// itself in dark mode (muda's `0x2b2b2b`), so the bar and the page read as one
/// surface. Keep in step with `--bg` in `shell/appearance.css` and
/// `--bg-primary` in `default-ui/core/theme.css`.
const DARK_BG: Color = Color(0x2b, 0x2b, 0x2b, 0xff);
const LIGHT_BG: Color = Color(0xff, 0xff, 0xff, 0xff);
const READING_BG: Color = Color(0xf5, 0xf0, 0xe6, 0xff);

impl Appearance {
    /// Every choice, in the order the UI menu's Theme item lists them. (`titlebar.js` has the
    /// same list for the Windows title bar.)
    pub const ALL: [Appearance; 4] = [Appearance::Light, Appearance::Dark, Appearance::Reading, Appearance::System];

    /// How the Theme menu names it.
    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "Follow System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
            Appearance::Reading => "Reading",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
            Appearance::Reading => "reading",
        }
    }

    /// The theme to force on the window, or `None` to follow the system.
    /// Reading is a light base, so it forces light.
    pub fn window_theme(self) -> Option<Theme> {
        match self {
            Appearance::System => None,
            Appearance::Dark => Some(Theme::Dark),
            Appearance::Light | Appearance::Reading => Some(Theme::Light),
        }
    }

    /// What to paint before a page has: avoids a white flash in dark. `None`
    /// leaves the platform default (when following the system).
    pub fn background(self) -> Option<Color> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(LIGHT_BG),
            Appearance::Dark => Some(DARK_BG),
            Appearance::Reading => Some(READING_BG),
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Appearance::System => 0,
            Appearance::Light => 1,
            Appearance::Dark => 2,
            Appearance::Reading => 3,
        }
    }

    fn from_u8(n: u8) -> Self {
        match n {
            1 => Appearance::Light,
            2 => Appearance::Dark,
            3 => Appearance::Reading,
            _ => Appearance::System,
        }
    }
}

/// The current choice, readable from any thread.
#[derive(Clone)]
pub struct Shared(Arc<AtomicU8>);

impl Shared {
    pub fn new(a: Appearance) -> Self {
        Shared(Arc::new(AtomicU8::new(a.to_u8())))
    }
    pub fn get(&self) -> Appearance {
        Appearance::from_u8(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, a: Appearance) {
        self.0.store(a.to_u8(), Ordering::Relaxed);
    }
}

/// The current look, for code that has only an [`AppHandle`].
pub fn current(app: &AppHandle) -> Appearance {
    app.try_state::<Shared>().map(|s| s.get()).unwrap_or_default()
}

/// JavaScript that makes a page match `a`. It is built only from the four fixed
/// names, so it is safe to run in any window. It also works before the page's
/// `<html>` element exists (as an initialization script).
pub fn script(a: Appearance) -> String {
    let set = match a {
        Appearance::System => "delete d.dataset.appearance".to_string(),
        other => format!("d.dataset.appearance='{}'", other.name()),
    };
    format!(
        "(()=>{{const f=()=>{{const d=document.documentElement;{set};}};\
         if(document.documentElement)f();else document.addEventListener('DOMContentLoaded',f,{{once:true}});}})();"
    )
}

/// Make `a` the look of everything that is already open, and remember it.
/// Pages opened later pick it up on their own (`ui://` HTML, or the page's
/// first call into the core).
pub fn apply(app: &AppHandle, a: Appearance) {
    if let Some(shared) = app.try_state::<Shared>() {
        shared.set(a);
    }
    if let Some(window) = app.get_window("main") {
        if let Err(e) = window.set_theme(a.window_theme()) {
            tracing::warn!("setting the window theme failed: {e}");
        }
        let _ = window.set_background_color(a.background());
    }
    // The main window holds two web views: the page, and the AI panel docked beside it.
    for label in ["main", crate::acp::BAR] {
        if let Some(view) = app.get_webview(label) {
            let _ = view.eval(script(a));
        }
    }
    crate::panel_theme::base_look_changed(app);
    // The native menu's Theme item shows which one is in use.
    crate::menu::refresh_theme(app);
}

/// Add `data-appearance` to the document's `<html>` tag. Anything that is not
/// a normal document, or already sets the attribute itself, is left alone.
pub fn inject_html(body: Vec<u8>, a: Appearance) -> Vec<u8> {
    if a == Appearance::System {
        return body;
    }
    let head = &body[..body.len().min(8192)];
    let mut from = 0;
    while let Some(i) = head[from..].windows(5).position(|w| w.eq_ignore_ascii_case(b"<html")) {
        let at = from + i;
        let next = head.get(at + 5).copied();
        if matches!(next, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>')) {
            let tag_end = head[at..].iter().position(|b| *b == b'>').map_or(head.len(), |n| at + n);
            let tag = &head[at..tag_end];
            if tag.windows(15).any(|w| w.eq_ignore_ascii_case(b"data-appearance")) {
                return body;
            }
            let attr = format!(" data-appearance=\"{}\"", a.name());
            let mut out = Vec::with_capacity(body.len() + attr.len());
            out.extend_from_slice(&body[..at + 5]);
            out.extend_from_slice(attr.as_bytes());
            out.extend_from_slice(&body[at + 5..]);
            return out;
        }
        from = at + 5;
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inject(html: &str, a: Appearance) -> String {
        String::from_utf8(inject_html(html.as_bytes().to_vec(), a)).unwrap()
    }

    #[test]
    fn html_tag_gets_the_attribute() {
        assert_eq!(
            inject("<!doctype html>\n<html lang=\"en\">\n<head></head>", Appearance::Dark),
            "<!doctype html>\n<html data-appearance=\"dark\" lang=\"en\">\n<head></head>"
        );
        assert_eq!(inject("<HTML>", Appearance::Reading), "<HTML data-appearance=\"reading\">");
        assert_eq!(inject("<html>", Appearance::Light), "<html data-appearance=\"light\">");
    }

    #[test]
    fn leaves_other_documents_alone() {
        // Following the system adds nothing: the CSS handles it.
        assert_eq!(inject("<html>", Appearance::System), "<html>");
        // Not a document, or no html tag.
        assert_eq!(inject("<p>fragment</p>", Appearance::Dark), "<p>fragment</p>");
        // Not the html element.
        assert_eq!(inject("<htmlish><html>", Appearance::Dark), "<htmlish><html data-appearance=\"dark\">");
        // The page set its own: respect it.
        let own = "<html data-appearance=\"light\">";
        assert_eq!(inject(own, Appearance::Dark), own);
        // Empty and tiny bodies don't panic.
        assert_eq!(inject("", Appearance::Dark), "");
        assert_eq!(inject("<htm", Appearance::Dark), "<htm");
    }

    #[test]
    fn scripts_only_contain_fixed_words() {
        for a in [Appearance::System, Appearance::Light, Appearance::Dark, Appearance::Reading] {
            let s = script(a);
            assert!(s.contains("documentElement"));
            assert_eq!(s.contains("delete d.dataset.appearance"), a == Appearance::System);
            if a != Appearance::System {
                assert!(s.contains(&format!("'{}'", a.name())), "{s}");
            }
        }
    }

    #[test]
    fn the_shared_cell_round_trips_every_value() {
        let cell = Shared::new(Appearance::System);
        for a in [Appearance::Dark, Appearance::Reading, Appearance::Light, Appearance::System] {
            cell.set(a);
            assert_eq!(cell.get(), a);
            assert_eq!(Appearance::parse(a.name()), Some(a));
        }
        assert_eq!(Appearance::parse("Dark"), None, "the setup page must send exact names");
    }

    #[test]
    fn the_theme_menu_lists_every_choice_once_with_a_distinct_label() {
        let mut names: Vec<&str> = Appearance::ALL.iter().map(|a| a.name()).collect();
        let mut labels: Vec<&str> = Appearance::ALL.iter().map(|a| a.label()).collect();
        names.sort();
        labels.sort();
        names.dedup();
        labels.dedup();
        assert_eq!(names.len(), 4);
        assert_eq!(labels.len(), 4);
        // The menu item ids carry the name, which `Appearance::parse` accepts back.
        for a in Appearance::ALL {
            assert_eq!(Appearance::parse(a.name()), Some(a));
        }
    }

    #[test]
    fn reading_is_a_light_window() {
        assert_eq!(Appearance::Reading.window_theme(), Some(Theme::Light));
        assert_eq!(Appearance::Dark.window_theme(), Some(Theme::Dark));
        assert_eq!(Appearance::System.window_theme(), None);
    }
}
