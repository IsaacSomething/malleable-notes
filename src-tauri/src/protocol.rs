//! `ui://` protocol: serves the mutable UI folder through the path jail, with
//! caching disabled and a strict, non-removable Content-Security-Policy.

use std::path::Path;

use tauri::http::{header, Method, Request, Response, StatusCode};

use crate::appearance::{self, Appearance};
use crate::jail::{self, JailError};

/// The CSP is sent as a header so AI-written HTML cannot weaken it. Scripts
/// may use inline code and `eval` (Alpine needs `new Function`), but every
/// network-capable directive is limited to the app itself and Tauri IPC.
pub const CSP: &str = concat!(
    "default-src 'self' ui: http://ui.localhost; ",
    "script-src 'self' ui: http://ui.localhost 'unsafe-inline' 'unsafe-eval'; ",
    "style-src 'self' ui: http://ui.localhost 'unsafe-inline'; ",
    "img-src 'self' ui: http://ui.localhost data: blob:; ",
    "font-src 'self' ui: http://ui.localhost data:; ",
    "media-src 'self' ui: http://ui.localhost data: blob:; ",
    "connect-src 'self' ipc: http://ipc.localhost; ",
    "worker-src 'self' blob:; ",
    "frame-src 'none'; object-src 'none'; form-action 'none'; base-uri 'self'"
);

/// Shown instead of a missing or blank `index.html`.
const RECOVERY_HTML: &str = include_str!("recovery.html");

fn response(status: StatusCode, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store, no-cache, must-revalidate")
        .header(header::PRAGMA, "no-cache")
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        // A name looked up ahead of time would carry data out; the page cannot turn this back on.
        .header("X-DNS-Prefetch-Control", "off")
        .body(body)
        .unwrap()
}

fn text(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    response(status, "text/plain; charset=utf-8", msg.as_bytes().to_vec())
}

fn mime_for(path: &str) -> String {
    let guess = mime_guess::from_path(path).first_or_octet_stream();
    let essence = guess.essence_str();
    match essence {
        "text/html" | "text/css" | "text/plain" | "text/markdown" | "application/json"
        | "image/svg+xml" => format!("{essence}; charset=utf-8"),
        // mime_guess maps .js/.mjs to application/javascript or text/javascript.
        "application/javascript" | "text/javascript" => "text/javascript; charset=utf-8".into(),
        other => other.to_string(),
    }
}

/// An HTML page, tagged with the user's base look (see [`appearance`]).
fn html(body: Vec<u8>, look: Appearance) -> Response<Vec<u8>> {
    response(StatusCode::OK, "text/html; charset=utf-8", appearance::inject_html(body, look))
}

/// Handle one request against `ui_root`. `look` is the user's base appearance,
/// added to every HTML page as `data-appearance` on `<html>`.
pub fn handle(ui_root: &Path, request: &Request<Vec<u8>>, look: Appearance) -> Response<Vec<u8>> {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return text(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let raw = request.uri().path();
    let decoded = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
    let mut rel = decoded.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str("index.html");
    }
    let path = match jail::resolve(ui_root, &rel) {
        Ok(p) => p,
        Err(JailError::Forbidden(..)) | Err(JailError::Empty) => {
            return text(StatusCode::FORBIDDEN, "forbidden")
        }
        Err(JailError::Io(_)) => return text(StatusCode::INTERNAL_SERVER_ERROR, "io error"),
    };
    let is_index = rel.eq_ignore_ascii_case("index.html");
    match std::fs::read(&path) {
        Ok(bytes) => {
            if is_index && bytes.iter().all(|b| b.is_ascii_whitespace()) {
                return html(RECOVERY_HTML.replace("{{REASON}}", "index.html is empty").into_bytes(), look);
            }
            let mime = mime_for(&rel);
            let body = if request.method() == Method::HEAD { Vec::new() } else { bytes };
            if mime.starts_with("text/html") {
                return html(body, look);
            }
            response(StatusCode::OK, &mime, body)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if is_index {
                html(RECOVERY_HTML.replace("{{REASON}}", "index.html is missing").into_bytes(), look)
            } else {
                text(StatusCode::NOT_FOUND, "not found")
            }
        }
        Err(_) => text(StatusCode::INTERNAL_SERVER_ERROR, "could not read file"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(root: &Path, uri: &str) -> Response<Vec<u8>> {
        get_as(root, uri, Appearance::System)
    }

    fn get_as(root: &Path, uri: &str, look: Appearance) -> Response<Vec<u8>> {
        let req = Request::builder().uri(uri).body(Vec::new()).unwrap();
        handle(root, &req, look)
    }

    #[test]
    fn serves_files_with_headers() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.html"), "<p>hi</p>").unwrap();
        std::fs::write(d.path().join("app.js"), "1").unwrap();
        let r = get(d.path(), "http://ui.localhost/");
        assert_eq!(r.status(), 200);
        assert_eq!(r.body(), b"<p>hi</p>");
        assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("connect-src 'self' ipc:"));
        assert_eq!(r.headers()["cache-control"], "no-store, no-cache, must-revalidate");
        let js = get(d.path(), "http://ui.localhost/app.js");
        assert_eq!(js.headers()["content-type"], "text/javascript; charset=utf-8");
    }

    #[test]
    fn html_pages_carry_the_base_look_and_other_files_do_not() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.html"), "<!doctype html><html lang=\"en\"><body>x</body></html>").unwrap();
        std::fs::write(d.path().join("app.js"), "var html = '<html>';").unwrap();
        let page = get_as(d.path(), "http://ui.localhost/", Appearance::Dark);
        let page = String::from_utf8_lossy(page.body()).into_owned();
        assert!(page.contains("<html data-appearance=\"dark\" lang=\"en\">"), "{page}");
        let js = get_as(d.path(), "http://ui.localhost/app.js", Appearance::Dark);
        assert_eq!(js.body(), b"var html = '<html>';");
        // The recovery page is a document too.
        let empty = tempfile::tempdir().unwrap();
        let rec = get_as(empty.path(), "http://ui.localhost/index.html", Appearance::Reading);
        assert!(String::from_utf8_lossy(rec.body()).contains("data-appearance=\"reading\""));
    }

    #[test]
    fn blocks_traversal_and_internals() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/config"), "x").unwrap();
        for uri in [
            "http://ui.localhost/..%2f..%2fsecret",
            "http://ui.localhost/.git/config",
            "http://ui.localhost/runtime_errors.log",
            "http://ui.localhost/C:%5CWindows%5Cwin.ini",
        ] {
            assert_eq!(get(d.path(), uri).status(), 403, "{uri}");
        }
        assert_eq!(get(d.path(), "http://ui.localhost/missing.css").status(), 404);
    }

    #[test]
    fn recovery_page_for_blank_index() {
        let d = tempfile::tempdir().unwrap();
        let r = get(d.path(), "http://ui.localhost/index.html");
        assert_eq!(r.status(), 200);
        assert!(String::from_utf8_lossy(r.body()).contains("index.html is missing"));
        std::fs::write(d.path().join("index.html"), "  \n").unwrap();
        let r = get(d.path(), "http://ui.localhost/index.html");
        assert!(String::from_utf8_lossy(r.body()).contains("index.html is empty"));
    }
}
