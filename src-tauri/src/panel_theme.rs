//! The app's own pages, the AI panel and the setup screens, take the interface's colours and
//! font, so a restyle reaches them too.
//!
//! The interface's CSS never reaches them. Instead the notes page reports a few values of its
//! theme (`bootstrap.js`), this keeps only those that leave a page readable, and they are set
//! on those pages as CSS variables. Nothing else crosses: no selectors, no layout, no words.
//! What asks the user to agree to something keeps the app's own look whatever the theme
//! (`.app-look` in `shell/appearance.css`). The interface is AI-written, so everything it
//! reports is checked here, not there.

use std::sync::Mutex;

use serde::Deserialize;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, Webview};

type Rgb = [u8; 3];

/// What body text needs against what is behind it, and what everything else needs
/// (secondary text, button labels, the colours of "done" and "failed"). The WCAG levels.
const TEXT_CONTRAST: f64 = 4.5;
const OTHER_CONTRAST: f64 = 3.0;

/// The app's own warning colour on a light and on a dark page (`shell/appearance.css`).
const WARN_ON_LIGHT: Rgb = [154, 103, 0];
const WARN_ON_DARK: Rgb = [224, 176, 79];

/// The font the default interface comes with. It is not a restyle, so a page keeps the font of
/// its base look (a serif, in Reading).
const STOCK_FONT: &str = r#"system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", sans-serif"#;

/// The variables a theme may set on a page. Every one is set or cleared each time.
const VARS: [&str; 15] = [
    "color-scheme",
    "--bg",
    "--raised",
    "--hover",
    "--line",
    "--line-strong",
    "--text",
    "--muted",
    "--accent",
    "--send",
    "--on-send",
    "--ok",
    "--warn",
    "--bad",
    "--font",
];

/// What the notes page says its theme is: the values of the tokens in `core/theme.css`.
/// A token the page doesn't have, or that is see-through, is left out.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PageTheme {
    bg: Option<Rgb>,
    surface: Option<Rgb>,
    hover: Option<Rgb>,
    border: Option<Rgb>,
    text: Option<Rgb>,
    muted: Option<Rgb>,
    accent: Option<Rgb>,
    on_accent: Option<Rgb>,
    ok: Option<Rgb>,
    danger: Option<Rgb>,
    font: Option<String>,
}

/// What the app's pages are to look like, when it is not the app's own look.
#[derive(Debug, Clone, PartialEq)]
struct PanelTheme {
    bg: Rgb,
    vars: Vec<(&'static str, String)>,
}

/// The theme in use (`None`: the app's own look).
#[derive(Default)]
pub struct Current(Mutex<Option<PanelTheme>>);

fn luminance(colour: Rgb) -> f64 {
    let [r, g, b] = colour.map(|v| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `share` of `ink` over `paper`.
fn mix(ink: Rgb, paper: Rgb, share: f64) -> Rgb {
    std::array::from_fn(|i| (f64::from(ink[i]) * share + f64::from(paper[i]) * (1.0 - share)).round() as u8)
}

fn css([r, g, b]: Rgb) -> String {
    format!("rgb({r} {g} {b})")
}

/// The font list, if it is a plain list of family names. Symbol and icon fonts are taken
/// out: they would turn the panel's words into pictures.
fn font_list(font: &str) -> Option<String> {
    let plain = |c: char| c.is_alphanumeric() || " ,'\"-_".contains(c);
    if font.len() > 300 || !font.chars().all(plain) {
        return None;
    }
    let names: Vec<&str> = font
        .split(',')
        .map(str::trim)
        .filter(|name| {
            let name = name.to_lowercase();
            !name.is_empty()
                && !["dings", "symbol", "marlett", "mdl2", "icon", "awesome", "emoji"].iter().any(|s| name.contains(s))
        })
        .collect();
    (!names.is_empty()).then(|| format!("{}, system-ui, sans-serif", names.join(", ")))
}

/// The theme for what a page reports, or `None` to keep the app's own look: the
/// page has no theme, or its text can't be read on its background. Any other colour that
/// would be hard to see is replaced by a plain one made from those two.
fn readable(page: &PageTheme) -> Option<PanelTheme> {
    let (bg, text) = (page.bg?, page.text?);
    if contrast(text, bg) < TEXT_CONTRAST {
        return None;
    }
    let behind_text = |c: Option<Rgb>, share| c.filter(|c| contrast(text, *c) >= TEXT_CONTRAST).unwrap_or_else(|| mix(text, bg, share));
    let on_bg = |c: Option<Rgb>| c.filter(|c| contrast(*c, bg) >= OTHER_CONTRAST).unwrap_or(text);
    let (send, on_send) = match (page.accent, page.on_accent) {
        (Some(accent), Some(label)) if contrast(label, accent) >= OTHER_CONTRAST => (accent, label),
        _ => (text, bg),
    };
    let scheme = if luminance(bg) < luminance(text) { "dark" } else { "light" };

    let mut vars = vec![("color-scheme", scheme.to_string())];
    vars.extend(
        [
            ("--bg", bg),
            ("--raised", behind_text(page.surface, 0.06)),
            ("--hover", behind_text(page.hover, 0.08)),
            ("--line", page.border.unwrap_or_else(|| mix(text, bg, 0.12))),
            ("--line-strong", mix(text, bg, 0.24)),
            ("--text", text),
            ("--muted", on_bg(page.muted)),
            ("--accent", on_bg(page.accent)),
            ("--send", send),
            ("--on-send", on_send),
            ("--ok", on_bg(page.ok)),
            ("--warn", on_bg(Some(if scheme == "dark" { WARN_ON_DARK } else { WARN_ON_LIGHT }))),
            ("--bad", on_bg(page.danger)),
        ]
        .map(|(name, colour)| (name, css(colour))),
    );
    if let Some(font) = page.font.as_deref().filter(|font| *font != STOCK_FONT).and_then(font_list) {
        vars.push(("--font", font));
    }
    Some(PanelTheme { bg, vars })
}

/// Every variable with its value in `theme`, empty for those to be cleared.
fn all_vars(theme: Option<&PanelTheme>) -> Vec<(&'static str, String)> {
    VARS.iter()
        .map(|name| {
            let value = theme.and_then(|t| t.vars.iter().find(|(n, _)| n == name));
            (*name, value.map_or_else(String::new, |(_, v)| v.clone()))
        })
        .collect()
}

/// JavaScript that gives the panel's page `theme` (or the app's own look again). It also
/// works before the page's `<html>` element exists, as an initialization script.
fn script_for(theme: Option<&PanelTheme>) -> String {
    let all = serde_json::to_string(&all_vars(theme)).unwrap_or_else(|_| "[]".into());
    format!(
        "(()=>{{const f=()=>{{const s=document.documentElement.style;\
         for(const [k,v] of {all})v?s.setProperty(k,v):s.removeProperty(k);}};\
         if(document.documentElement)f();else document.addEventListener('DOMContentLoaded',f,{{once:true}});}})();"
    )
}

fn current(app: &AppHandle) -> Option<PanelTheme> {
    app.try_state::<Current>().and_then(|c| c.0.lock().unwrap().clone())
}

/// The theme in use, for a setup screen that has just loaded (`shell/onboarding.js`).
pub fn vars(app: &AppHandle) -> Vec<(&'static str, String)> {
    all_vars(current(app).as_ref())
}

/// The script a new panel starts with, and the colour to paint before it has drawn.
pub fn for_new_panel(app: &AppHandle) -> (String, Option<Color>) {
    let theme = current(app);
    let bg = theme.as_ref().map(|t| Color(t.bg[0], t.bg[1], t.bg[2], 0xff));
    (script_for(theme.as_ref()), bg)
}

/// Give the panel, if there is one, the theme in use.
pub fn apply(app: &AppHandle) {
    if let Some(panel) = app.get_webview(crate::acp::BAR) {
        let _ = panel.eval(script_for(current(app).as_ref()));
    }
}

fn set(app: &AppHandle, theme: Option<PanelTheme>) {
    let Some(state) = app.try_state::<Current>() else { return };
    {
        let mut now = state.0.lock().unwrap();
        if *now == theme {
            return;
        }
        *now = theme;
    }
    apply(app);
    // A setup screen that is showing listens for this. The notes page has no use for it.
    let _ = app.emit_to("main", "setup:theme", vars(app));
}

fn showing_notes(webview: &Webview) -> bool {
    webview.url().is_ok_and(|url| crate::is_ui_url(&url))
}

/// The user picked another base look. The notes page reports its new colours by itself;
/// one of the app's own screens has none to give, so the app's pages go back to the base look.
pub fn base_look_changed(app: &AppHandle) {
    if !app.get_webview("main").is_some_and(|page| showing_notes(&page)) {
        set(app, None);
    }
}

/// The notes page's theme. Only that page is listened to: the app's own screens share its
/// web view and have no theme of their own, and the panel has no business setting its own.
#[tauri::command]
pub async fn panel_theme(app: AppHandle, webview: Webview, theme: PageTheme) -> Result<(), String> {
    if webview.label() == "main" && showing_notes(&webview) {
        set(&app, readable(&theme));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAVY: Rgb = [10, 17, 40];
    const SNOW: Rgb = [241, 244, 252];
    const RED: Rgb = [227, 11, 67];
    const WHITE: Rgb = [255, 255, 255];

    fn navy() -> PageTheme {
        PageTheme { bg: Some(NAVY), text: Some(SNOW), accent: Some(RED), on_accent: Some(WHITE), ..Default::default() }
    }

    fn var<'a>(theme: &'a PanelTheme, name: &str) -> &'a str {
        theme.vars.iter().find(|(n, _)| *n == name).map_or("", |(_, v)| v.as_str())
    }

    #[test]
    fn a_readable_theme_reaches_the_panel() {
        let theme = readable(&navy()).unwrap();
        assert_eq!(var(&theme, "color-scheme"), "dark");
        assert_eq!(var(&theme, "--bg"), "rgb(10 17 40)");
        assert_eq!(var(&theme, "--text"), "rgb(241 244 252)");
        assert_eq!(var(&theme, "--send"), "rgb(227 11 67)");
        assert_eq!(var(&theme, "--on-send"), "rgb(255 255 255)");
    }

    #[test]
    fn text_that_could_not_be_read_keeps_the_apps_own_look() {
        assert_eq!(readable(&PageTheme { text: Some(NAVY), ..navy() }), None);
        assert_eq!(readable(&PageTheme { text: Some([40, 50, 80]), ..navy() }), None);
        // Nothing to go on: no theme tokens, or only one of the two.
        assert_eq!(readable(&PageTheme::default()), None);
        assert_eq!(readable(&PageTheme { bg: None, ..navy() }), None);
    }

    #[test]
    fn a_colour_that_would_be_hard_to_see_is_replaced() {
        let theme = readable(&PageTheme {
            surface: Some(SNOW),
            muted: Some(NAVY),
            danger: Some(NAVY),
            accent: Some(NAVY),
            on_accent: Some(NAVY),
            ..navy()
        })
        .unwrap();
        assert_ne!(var(&theme, "--raised"), var(&theme, "--text"));
        for name in ["--muted", "--bad", "--accent", "--send"] {
            assert_eq!(var(&theme, name), var(&theme, "--text"), "{name}");
        }
        assert_eq!(var(&theme, "--on-send"), var(&theme, "--bg"));
    }

    #[test]
    fn the_warning_colour_suits_the_page() {
        assert_eq!(var(&readable(&navy()).unwrap(), "--warn"), css(WARN_ON_DARK));
        let paper = PageTheme { bg: Some(WHITE), text: Some(NAVY), ..Default::default() };
        assert_eq!(var(&readable(&paper).unwrap(), "--warn"), css(WARN_ON_LIGHT));
        // A mid-tone page the amber would vanish on.
        let amber = PageTheme { bg: Some(WARN_ON_DARK), text: Some(NAVY), ..Default::default() };
        assert_eq!(var(&readable(&amber).unwrap(), "--warn"), css(NAVY));
    }

    #[test]
    fn the_default_interfaces_own_font_is_left_to_the_base_look() {
        let with = |font: &str| readable(&PageTheme { font: Some(font.into()), ..navy() }).unwrap();
        assert_eq!(var(&with(STOCK_FONT), "--font"), "");
        assert_eq!(var(&with("Georgia"), "--font"), "Georgia, system-ui, sans-serif");
        // The two have to stay the same, or every default interface counts as restyled.
        let css = include_str!("../../default-ui/core/theme.css");
        assert!(css.contains(&format!("--font-sans: {STOCK_FONT};")));
    }

    #[test]
    fn only_a_plain_list_of_ordinary_fonts_is_taken() {
        assert_eq!(font_list("\"Bahnschrift\", \"Segoe UI\"").unwrap(), "\"Bahnschrift\", \"Segoe UI\", system-ui, sans-serif");
        assert_eq!(font_list("Wingdings, Georgia, \"Segoe UI Emoji\"").unwrap(), "Georgia, system-ui, sans-serif");
        for bad in ["Webdings", "Marlett, Symbol", "url(x)", "a; color: red", "Georgia }", ""] {
            assert_eq!(font_list(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_script_sets_what_a_theme_has_and_clears_the_rest() {
        let themed = script_for(readable(&navy()).as_ref());
        assert!(themed.contains("[\"--bg\",\"rgb(10 17 40)\"]"), "{themed}");
        assert!(themed.contains("[\"--font\",\"\"]"), "{themed}");
        let base = script_for(None);
        assert!(VARS.iter().all(|name| base.contains(&format!("[\"{name}\",\"\"]"))), "{base}");
    }
}
