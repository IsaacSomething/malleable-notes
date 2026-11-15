//! Local-socket MCP transport (named pipe on Windows, Unix socket elsewhere).
//! The `malleable-notes-mcp` stdio bridge pipes MCP clients into this.

use std::sync::Arc;

use anyhow::{Context, Result};
use interprocess::local_socket::tokio::prelude::*;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, ToFsName, ToNsName,
};
use rmcp::ServiceExt;

use super::NotesMcp;
use crate::paths::{socket_name, Paths};
use crate::state::AppState;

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

/// Accept connections forever, serving one MCP session per connection.
pub async fn serve(state: Arc<AppState>) -> Result<()> {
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
        tokio::spawn(async move {
            let (read, write) = tokio::io::split(conn);
            match NotesMcp::new(state).serve((read, write)).await {
                Ok(running) => {
                    let _ = running.waiting().await;
                }
                Err(e) => tracing::warn!("MCP session failed to start: {e}"),
            }
        });
    }
}
