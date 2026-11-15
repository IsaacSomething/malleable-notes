//! Streamable HTTP MCP transport on 127.0.0.1, protected by a bearer token
//! (rmcp additionally rejects non-loopback Host headers, which blocks DNS
//! rebinding).

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};

use super::NotesMcp;
use crate::state::AppState;

fn token_matches(given: &str, expected: &str) -> bool {
    // Constant-time comparison.
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

async fn require_token(State(token): State<Arc<String>>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| token_matches(t.trim(), &token));
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            "missing or invalid bearer token (see ~/.malleable-notes/mcp-token)",
        )
            .into_response();
    }
    next.run(req).await
}

pub fn router(state: Arc<AppState>, token: String) -> axum::Router {
    let service: StreamableHttpService<NotesMcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(NotesMcp::new(state.clone())),
        Default::default(),
        StreamableHttpServerConfig::default(),
    );
    axum::Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn_with_state(Arc::new(token), require_token))
}

pub async fn serve(state: Arc<AppState>, port: u16, token: String) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("binding 127.0.0.1:{port} for MCP over HTTP"))?;
    tracing::info!("MCP Streamable HTTP ready at http://127.0.0.1:{port}/mcp");
    axum::serve(listener, router(state, token)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::token_matches;

    #[test]
    fn token_compare() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abd", "abc"));
        assert!(!token_matches("ab", "abc"));
    }
}
