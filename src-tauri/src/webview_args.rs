//! The web views get no route to the network.
//!
//! The page's own rules (the CSP, the navigation guard) are not enough: on WebView2 a download link,
//! a redirect that the guard then cancels, and a "speculation rules" prefetch each still sent a
//! request, and a preconnect hint opened a connection. So the browser itself is told that all
//! traffic goes through a proxy that does not exist (`.invalid` is a name reserved never to
//! resolve), and WebRTC, which does not use a proxy, is taken out of the page.
//!
//! Nothing a web view shows comes from the network: the app's own addresses are answered inside
//! the web view, and only the Rust core talks to an AI or to the package registry.
//!
//! Windows (WebView2) is told with `BROWSER_ARGS`, and ignores `dead_proxy` because of it. macOS
//! and Linux (WebKit) are told with `dead_proxy`. macOS can only be told from version 14, hence the
//! `macos-proxy` feature in Cargo.toml and the minimum version in tauri.conf.json.

/// WebView2's command line. Setting it replaces wry's defaults, so the first two are those.
/// Every web view sharing one data folder has to be given the very same string.
pub const BROWSER_ARGS: &str = concat!(
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection ",
    "--autoplay-policy=no-user-gesture-required ",
    "--proxy-server=http://offline.invalid:9 ",
    // Without this, addresses on this computer would skip the proxy.
    "--proxy-bypass-list=<-loopback> ",
    "--host-resolver-rules=\"MAP * ~NOTFOUND\" ",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
);

/// The proxy that does not exist, for macOS and Linux. Give it to every web view.
pub fn dead_proxy() -> tauri::Url {
    "http://offline.invalid:9".parse().expect("a valid address")
}

/// Takes WebRTC out of a frame. It has to run in every frame, not only the top one: WebView2 adds
/// each script to all frames anyway, WebKit only when asked to.
pub const NO_WEBRTC: &str = r#"
for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel']) {
  try {
    Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false });
  } catch (_) {}
}
"#;
