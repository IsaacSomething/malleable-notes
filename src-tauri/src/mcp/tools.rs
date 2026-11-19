//! The MCP tool registry. Every file tool goes through the path jail and every
//! mutation is snapshotted in git, so agents can't escape the UI folder or
//! lose the user's work.

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    Implementation, ListResourcesResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
    ServerConfig,
};
use rmcp::schemars::{self, JsonSchema};
use rmcp::service::RequestContext;
use rmcp::{tool, tool_handler, tool_router, ErrorData as McpError, RoleServer, ServerHandler};
use serde::Deserialize;

use super::{GUIDELINES, GUIDELINES_URI};
use crate::jail;
use crate::state::AppState;

#[derive(Clone)]
pub struct NotesMcp {
    state: Arc<AppState>,
    /// Groups this connection's writes into undoable bursts.
    session: String,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PathArgs {
    /// Path relative to the UI folder, for example "styles.css" or "views/board.js".
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteArgs {
    /// Path relative to the UI folder. Missing folders are created.
    pub path: String,
    /// The complete new file content (UTF-8 text).
    pub content: String,
    /// Short, user-facing description of the change; becomes the commit message.
    pub summary: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatchArgs {
    /// Path relative to the UI folder.
    pub path: String,
    /// Exact text to find. Must occur exactly once in the file.
    pub search: String,
    /// Replacement text.
    pub replace: String,
    /// Short, user-facing description of the change; becomes the commit message.
    pub summary: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HistoryArgs {
    /// How many recent versions to list (default 20).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevertArgs {
    /// How many changes to undo (default 1).
    #[serde(default)]
    pub steps: Option<u32>,
}

fn e(err: impl std::fmt::Display) -> String {
    format!("Error: {err}")
}

fn alt(err: anyhow::Error) -> String {
    format!("Error: {err:#}")
}

#[tool_router]
impl NotesMcp {
    pub fn new(state: Arc<AppState>) -> Self {
        Self {
            state,
            session: uuid::Uuid::new_v4().to_string(),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = "List the files of the app's UI (paths relative to the UI folder, sizes and modification times).")]
    async fn ui_list_files(&self) -> Result<String, String> {
        let files = self.state.blocking(|s| Ok(jail::list_files(s.ui_dir())?)).await.map_err(alt)?;
        serde_json::to_string_pretty(&files).map_err(e)
    }

    #[tool(description = "Read a UTF-8 text file from the UI folder.")]
    async fn ui_read_file(&self, Parameters(args): Parameters<PathArgs>) -> Result<String, String> {
        self.state.blocking(move |s| s.read_file(&args.path)).await.map_err(alt)
    }

    #[tool(description = "Create or overwrite a UI file with the given content. The change is committed to git with `summary`, the app hot-reloads, and the result reports any runtime errors from the reloaded page, which you must fix.")]
    async fn ui_write_file(&self, Parameters(args): Parameters<WriteArgs>) -> Result<String, String> {
        self.state
            .write_file(&args.path, &args.content, &args.summary, &self.session)
            .await
            .map_err(alt)
    }

    #[tool(description = "Replace one exact, unique occurrence of `search` with `replace` in a UI file. Cheaper than rewriting large files. Commits, hot-reloads and reports runtime errors like ui_write_file.")]
    async fn ui_patch_file(&self, Parameters(args): Parameters<PatchArgs>) -> Result<String, String> {
        self.state
            .patch_file(&args.path, &args.search, &args.replace, &args.summary, &self.session)
            .await
            .map_err(alt)
    }

    #[tool(description = "Delete a file from the UI folder (index.html and vendor/alpine.min.js are protected). Commits and hot-reloads.")]
    async fn ui_delete_file(&self, Parameters(args): Parameters<PathArgs>) -> Result<String, String> {
        self.state.delete_file(&args.path, &self.session).await.map_err(alt)
    }

    #[tool(description = "List recent versions of the UI (newest first) with their commit ids and summaries.")]
    async fn ui_history(&self, Parameters(args): Parameters<HistoryArgs>) -> Result<String, String> {
        let limit = args.limit.unwrap_or(20).clamp(1, 200) as usize;
        let history = self.state.blocking(move |s| s.snapshots.history(limit)).await.map_err(alt)?;
        serde_json::to_string_pretty(&history).map_err(e)
    }

    #[tool(description = "Undo the last `steps` UI changes (default 1) and reload the app. Reports runtime errors of the restored version.")]
    async fn ui_revert(&self, Parameters(args): Parameters<RevertArgs>) -> Result<String, String> {
        let steps = args.steps.unwrap_or(1).clamp(1, 100) as usize;
        self.state.revert_and_settle(steps).await.map_err(alt)
    }

    #[tool(description = "Return the runtime errors the current UI page has reported since it last loaded (window errors, unhandled rejections, console errors/warnings, CSP violations).")]
    async fn ui_get_errors(&self) -> Result<String, String> {
        let errors = self.state.reload.errors();
        if errors.is_empty() {
            Ok("No runtime errors.".into())
        } else {
            Ok(errors.join("\n"))
        }
    }

    #[tool(description = "Describe the shape of the user's data without revealing note text: item counts per kind, the keys used in item.meta with their JSON types (and short enum-like values), and 3 redacted samples. Call this before building views on existing data.")]
    async fn data_inspect_shape(&self) -> Result<String, String> {
        let shape = self
            .state
            .blocking(|s| Ok(s.db.inspect_shape(s.config.mcp.share_enum_values)?))
            .await
            .map_err(alt)?;
        serde_json::to_string_pretty(&shape).map_err(e)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for NotesMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_resources()
                .enable_tools()
                .build(),
        )
        .with_server_info(
            Implementation::new("malleable-notes", env!("CARGO_PKG_VERSION"))
                .with_title("Malleable Notes"),
        )
        .with_instructions(GUIDELINES)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(vec![Resource::new(
            GUIDELINES_URI,
            "guidelines",
        )
        .with_title("UI contract for AI agents")
        .with_description("How to edit this app's UI: files, data API, styling tokens, sandbox rules.")
        .with_mime_type("text/markdown")]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        if request.uri == GUIDELINES_URI {
            Ok(ReadResourceResult::new(vec![ResourceContents::text(GUIDELINES, request.uri)]).into())
        } else {
            Err(McpError::resource_not_found(
                format!("unknown resource {}", request.uri),
                None,
            ))
        }
    }
}
