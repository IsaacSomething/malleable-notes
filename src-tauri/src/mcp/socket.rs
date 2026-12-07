//! Local-socket MCP transport (named pipe on Windows, Unix socket elsewhere).
//! The `malleable-notes-mcp` stdio bridge pipes MCP clients into this.
//!
//! A connection must first prove it may use the app: its first line is
//! [`AUTH_PREFIX`] followed by the token from `mcp-token` (the same token the HTTP
//! transport wants). The app answers `ok` or `denied` on a line of its own, and only
//! after `ok` does MCP start. A bridge from before the token sends an MCP request
//! instead; it gets an MCP error saying it is older than the app, which its client shows. Without this, anything that can reach the socket could
//! rewrite the UI, and so run code inside the app. On Linux the socket is in the
//! abstract namespace, which has no file permissions: every user on the machine, and
//! sandboxed apps sharing the network namespace, can connect to it.
//!
//! What this does not stop: a program running as the user can read the token file,
//! and can write the UI folder directly anyway. The token keeps out everyone else.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use interprocess::local_socket::tokio::prelude::*;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, ToFsName, ToNsName,
};
use rmcp::ServiceExt;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::tools::Caller;
use super::{token_matches, NotesMcp};
use crate::paths::{socket_name, Paths};
use crate::state::AppState;

/// Starts the first line a client sends, before any MCP message; the token follows it.
pub const AUTH_PREFIX: &str = "malleable-notes-auth ";
/// May follow the token, then the key the app gave the AI panel's agent for this run.
pub const AUTH_PANEL: &str = " panel ";
/// The app's answer to a good first line.
pub const AUTH_OK: &str = "ok";
/// The app's answer to a missing or wrong token. The connection is closed after it.
pub const AUTH_DENIED: &str = "denied";
/// Longest first line read. A token line is under 100 bytes; this is room for an older
/// bridge's first MCP request (`initialize`), so it can be told why it is refused.
const MAX_AUTH_LINE: u64 = 16 * 1024;
/// How long a new connection has to send its first line.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

/// The socket name shared by the app and the bridge.
pub fn name(paths: &Paths) -> std::io::Result<Name<'static>> {
    if GenericNamespaced::is_supported() {
        Ok(socket_name().to_ns_name::<GenericNamespaced>()?.into_owned())
    } else {
        Ok(paths
            .home
            .join("mcp.sock")
            .to_fs_name::<GenericFilePath>()?
            .into_owned())
    }
}

/// What a new connection's first line was.
#[derive(Debug, PartialEq)]
enum Greeting {
    /// The right token: MCP may start. `panel`: it is the AI panel's own agent.
    Token { panel: bool },
    /// No token, a wrong one, or nothing in time.
    Refused,
    /// An MCP request straight away: a `malleable-notes-mcp` from before the token, still
    /// configured in some MCP client. It is told so in an MCP error it can show (its id).
    OlderBridge(serde_json::Value),
}

/// Shown by the MCP client of a bridge that is older than the app.
const OLDER_BRIDGE: &str = "This malleable-notes-mcp is older than the Malleable Notes app it connects to. \
Point your MCP client at the malleable-notes-mcp next to the app you run (or build both again).";

/// Read the client's first line and check its token. Reads nothing past that line, so
/// whatever the client sent after it is still there for MCP. The line is at most
/// [`MAX_AUTH_LINE`] bytes: an older bridge's first MCP request may be longer, and is then
/// just refused.
async fn greet<R: AsyncBufRead + Unpin>(reader: &mut R, token: &str, panel_key: &str) -> Greeting {
    let mut line = Vec::new();
    let mut limited = (&mut *reader).take(MAX_AUTH_LINE);
    let read = tokio::time::timeout(AUTH_TIMEOUT, limited.read_until(b'\n', &mut line)).await;
    if !matches!(read, Ok(Ok(_))) || !line.ends_with(b"\n") {
        return Greeting::Refused; // timed out, failed, closed early, or too long
    }
    let Ok(line) = std::str::from_utf8(&line) else { return Greeting::Refused };
    let line = line.trim_end_matches(['\n', '\r']);
    if let Some(given) = line.strip_prefix(AUTH_PREFIX) {
        let (given, key) = match given.split_once(AUTH_PANEL) {
            Some((given, key)) => (given, Some(key)),
            None => (given, None),
        };
        if token_matches(given, token) {
            // A wrong key is not refused, only not believed: the stricter rules apply.
            return Greeting::Token { panel: key.is_some_and(|k| token_matches(k, panel_key)) };
        }
    }
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(msg) if msg["jsonrpc"] == "2.0" && !msg["id"].is_null() => Greeting::OlderBridge(msg["id"].clone()),
        _ => Greeting::Refused,
    }
}

/// The one line sent back before the connection is closed (or MCP starts).
fn answer(greeting: &Greeting) -> String {
    match greeting {
        Greeting::Token { .. } => format!("{AUTH_OK}\n"),
        Greeting::Refused => format!("{AUTH_DENIED}\n"),
        Greeting::OlderBridge(id) => {
            let error = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32001, "message": OLDER_BRIDGE },
            });
            format!("{error}\n")
        }
    }
}

/// Accept connections forever, serving one MCP session per connection that sends the token.
pub async fn serve(state: Arc<AppState>, token: String) -> Result<()> {
    let token = Arc::new(token);
    let listener = ListenerOptions::new()
        .name(name(&state.paths)?)
        .try_overwrite(true)
        .create_tokio()
        .context("creating the MCP local socket")?;
    tracing::info!("MCP local socket ready");
    loop {
        let conn = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("MCP socket accept failed: {e}");
                continue;
            }
        };
        let state = state.clone();
        let token = token.clone();
        tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(conn);
            let mut read = BufReader::new(read);
            let greeting = greet(&mut read, &token, &state.panel_key).await;
            let sent = write.write_all(answer(&greeting).as_bytes()).await;
            let caller = match greeting {
                Greeting::Token { panel: true } if sent.is_ok() => Caller::PanelAgent,
                Greeting::Token { panel: false } if sent.is_ok() => Caller::External,
                Greeting::Token { .. } => return,
                Greeting::Refused => {
                    tracing::warn!("MCP socket: refused a connection that did not send the token");
                    return;
                }
                Greeting::OlderBridge(_) => {
                    tracing::warn!("MCP socket: refused an older malleable-notes-mcp (it sends no token)");
                    return;
                }
            };
            // Both are asked about the notes: only the app's own agent knows where its model runs.
            tracing::debug!("MCP socket: connected as {caller:?}");
            match NotesMcp::new(state, caller).serve((read, write)).await {
                Ok(running) => {
                    let _ = running.waiting().await;
                }
                Err(e) => tracing::warn!("MCP session failed to start: {e}"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Send `sent` and close; what the app made of the first line, and what was left after it.
    async fn check(sent: &[u8]) -> (Greeting, Vec<u8>) {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        client.write_all(sent).await.unwrap();
        drop(client); // the rest of the stream ends here
        let mut reader = BufReader::new(server);
        let greeting = greet(&mut reader, "secret-token", "panel-key").await;
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.unwrap();
        (greeting, rest)
    }

    #[tokio::test]
    async fn the_right_token_lets_mcp_through_untouched() {
        let msg = br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let mut sent = format!("{AUTH_PREFIX}secret-token\n").into_bytes();
        sent.extend_from_slice(msg);
        let (greeting, rest) = check(&sent).await;
        assert_eq!(greeting, Greeting::Token { panel: false });
        assert_eq!(answer(&greeting), "ok\n");
        assert_eq!(rest, msg, "nothing after the first line may be eaten");
        // A Windows line ending is fine too.
        assert_eq!(check(format!("{AUTH_PREFIX}secret-token\r\n").as_bytes()).await.0, Greeting::Token { panel: false });
        // The AI panel's agent adds this run's key. A wrong one is not believed, and the token still counts.
        for (key, panel) in [("panel-key", true), ("an-old-key", false), ("", false)] {
            let line = format!("{AUTH_PREFIX}secret-token{AUTH_PANEL}{key}\n");
            assert_eq!(check(line.as_bytes()).await.0, Greeting::Token { panel }, "{key:?}");
        }
        let line = format!("{AUTH_PREFIX}wrong{AUTH_PANEL}panel-key\n");
        assert_eq!(check(line.as_bytes()).await.0, Greeting::Refused, "the key is not a way in");
    }

    #[tokio::test]
    async fn anything_else_is_refused() {
        for sent in [
            format!("{AUTH_PREFIX}wrong-token!\n"),
            format!("{AUTH_PREFIX}secret-token-and-more\n"),
            format!("{AUTH_PREFIX}\n"),
            "secret-token\n".to_string(),
            // JSON that isn't an MCP request, and a notification (no id to answer).
            "{\"hello\":1}\n".to_string(),
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n".to_string(),
            // The right token, but the line never ends.
            format!("{AUTH_PREFIX}secret-token"),
            // A line longer than any first line may be.
            format!("{AUTH_PREFIX}{}\n", "x".repeat(20_000)),
            String::new(),
        ] {
            let (greeting, _) = check(sent.as_bytes()).await;
            assert_eq!(greeting, Greeting::Refused, "{sent:?}");
            assert_eq!(answer(&greeting), "denied\n");
        }
    }

    #[tokio::test]
    async fn an_older_bridge_gets_an_error_its_client_can_show() {
        // What an MCP client sends first, passed on by a bridge from before the token.
        let init = "{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\
                    \"capabilities\":{\"roots\":{}},\"clientInfo\":{\"name\":\"claude-code\",\"version\":\"2.0.0\"}}}\n";
        let (greeting, _) = check(init.as_bytes()).await;
        assert_eq!(greeting, Greeting::OlderBridge(serde_json::json!(0)));
        let reply: serde_json::Value = serde_json::from_str(answer(&greeting).trim_end()).unwrap();
        assert_eq!(reply["id"], 0);
        assert_eq!(reply["jsonrpc"], "2.0");
        assert!(reply["error"]["message"].as_str().unwrap().contains("older than the Malleable Notes app"));
    }
}
