//! Agent host behind the Ctrl+K command bar.
//!
//! Two kinds of AI can sit behind the bar (see `ai::AiSettings`):
//! * a **command-line agent** (Claude Code via its ACP adapter, Gemini CLI,
//!   Codex, …) that this module spawns and talks to over the Agent Client
//!   Protocol, handing it this app's MCP server;
//! * an **API provider** (Ollama, OpenAI, OpenRouter, …) that the built-in
//!   agent in `ai::chat` drives itself.
//!
//! Both stream their progress to the bar as the same `acp:*` events, so the
//! bar doesn't care which one it is talking to.

pub mod process;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, EnvVariable, Implementation, InitializeRequest, McpServer,
    McpServerStdio, NewSessionRequest, PermissionOptionKind, PromptRequest,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SelectedPermissionOutcome, SessionNotification, TextContent,
};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{Agent, ByteStreams};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use crate::ai::chat::{ChatSession, Event as ChatEvent};
use crate::ai::{cli_label, Active, ResolvedApi};
use crate::config::AgentPreset;
use crate::state::AppState;

/// Label of the AI panel's web view (the panel keeps its old "command bar" name internally).
pub const BAR: &str = "command-bar";
pub const MCP_SERVER_NAME: &str = "malleable-notes";

/// Shown when the AI panel is used before any AI is connected.
pub const NO_AI_MESSAGE: &str =
    "No AI is connected yet. Click “AI settings” in the AI panel (or use AI → Set Up AI…) to connect one.";

/// Sent with the first prompt of every command-line agent session.
const PREAMBLE: &str = "You are running inside the Malleable Notes desktop app, opened from its AI panel (Ctrl+K). \
The user is looking at the app while you work. Change the app's UI only through the `malleable-notes` MCP tools \
(ui_list_files, ui_read_file, ui_patch_file, ui_write_file, ui_revert, data_inspect_shape…) and follow that server's \
instructions (start by reading FEATURES.md); do not edit files with other tools. Keep every view inside the app \
window and never hide, cover or remove the status bar along the bottom (follow the layout rules). The app has three \
themes (light, dark and reading) that the user switches between, so every request to restyle it must change all \
three (follow the styling rules). After each write, \
fix any errors the tool result reports. Keep your replies short.";

/// Ends the preamble (after the app's name, if the user gave it one).
const PREAMBLE_END: &str = " The user's request follows.";

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// "unconfigured" | "idle" | "starting" | "ready" | "busy" | "error"
    pub state: &'static str,
    pub agent: String,
    pub message: Option<String>,
}

enum Cmd {
    Prompt(String),
    Cancel,
    Shutdown,
}

pub struct AgentHub {
    app: AppHandle,
    state: Arc<AppState>,
    live: Mutex<Option<mpsc::UnboundedSender<Cmd>>>,
    permissions: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    next_id: AtomicU64,
    status: Mutex<Status>,
}

impl AgentHub {
    pub fn new(app: AppHandle, state: Arc<AppState>) -> Arc<Self> {
        let status = Self::idle_status(&state);
        Arc::new(Self {
            app,
            state,
            live: Mutex::new(None),
            permissions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            status: Mutex::new(status),
        })
    }

    fn agent_label(state: &AppState) -> String {
        state.ai.active().map(|a| a.label()).unwrap_or_else(|| "No AI".into())
    }

    fn idle_status(state: &AppState) -> Status {
        Status {
            state: if state.ai.active().is_some() { "idle" } else { "unconfigured" },
            agent: Self::agent_label(state),
            message: None,
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    fn set_status(&self, state: &'static str, message: Option<String>) {
        let s = {
            let mut st = self.status.lock().unwrap();
            st.state = state;
            st.agent = Self::agent_label(&self.state);
            st.message = message;
            st.clone()
        };
        let _ = self.app.emit_to(BAR, "acp:status", s);
    }

    fn emit(&self, event: &str, payload: impl Serialize + Clone) {
        let _ = self.app.emit_to(BAR, event, payload);
    }

    /// Send a prompt, starting the agent first if needed.
    pub fn prompt(self: &Arc<Self>, text: String) -> anyhow::Result<()> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Ok(());
        }
        let mut live = self.live.lock().unwrap();
        let alive = live.as_ref().is_some_and(|tx| !tx.is_closed());
        if !alive {
            *live = Some(self.start()?);
        }
        live.as_ref()
            .unwrap()
            .send(Cmd::Prompt(text))
            .map_err(|_| anyhow::anyhow!("the agent connection closed"))
    }

    pub fn cancel(&self) {
        if let Some(tx) = self.live.lock().unwrap().as_ref() {
            let _ = tx.send(Cmd::Cancel);
        }
        self.resolve_all_permissions(None);
    }

    /// End the current session; the next prompt starts a fresh agent. Also the
    /// way to pick up a changed provider.
    pub fn new_session(&self) {
        if let Some(tx) = self.live.lock().unwrap().take() {
            let _ = tx.send(Cmd::Shutdown);
        }
        self.resolve_all_permissions(None);
        let idle = Self::idle_status(&self.state);
        self.set_status(idle.state, None);
    }

    pub fn respond_permission(&self, id: u64, option_id: Option<String>) {
        if let Some(tx) = self.permissions.lock().unwrap().remove(&id) {
            let _ = tx.send(option_id);
        }
    }

    fn resolve_all_permissions(&self, choice: Option<String>) {
        for (_, tx) in self.permissions.lock().unwrap().drain() {
            let _ = tx.send(choice.clone());
        }
    }

    fn start(self: &Arc<Self>) -> anyhow::Result<mpsc::UnboundedSender<Cmd>> {
        let active = self
            .state
            .ai
            .active()
            .ok_or_else(|| anyhow::anyhow!(NO_AI_MESSAGE))?;
        let name = active.label();
        let (tx, rx) = mpsc::unbounded_channel();
        let hub = self.clone();
        self.set_status("starting", Some(format!("Starting {name}…")));
        std::thread::Builder::new()
            .name("ai-agent".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("agent runtime");
                let result = rt.block_on(async {
                    match active {
                        Active::Cli { name, preset } => hub.clone().run_cli(name, preset, rx).await,
                        Active::Api(api) => hub.clone().run_api(api, rx).await,
                    }
                });
                match result {
                    Ok(()) => hub.set_status(Self::idle_status(&hub.state).state, None),
                    Err(e) => {
                        tracing::warn!("agent {name} stopped: {e:#}");
                        hub.set_status("error", Some(format!("{e:#}")));
                    }
                }
                hub.resolve_all_permissions(None);
            })?;
        Ok(tx)
    }

    /// One command-bar request becomes one undo step: fold the UI commits the
    /// agent made during the turn into a single commit titled with the request.
    async fn group_turn(&self, base: Option<git2::Oid>, title: &str) {
        let Some(base) = base else { return };
        // Let the watcher commit any direct file edits first.
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        match self.state.snapshots.squash_since(base, title) {
            Ok(Some(_)) => (self.state.on_ui_change)(),
            Ok(None) => {}
            Err(e) => tracing::warn!("could not group the turn's UI changes: {e:#}"),
        }
    }

    // ------------------------------------------------ built-in API agent

    fn chat_event(&self, ev: ChatEvent) {
        match ev {
            ChatEvent::Text(t) => self.emit(
                "acp:update",
                serde_json::json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } }),
            ),
            ChatEvent::Thought(t) => self.emit(
                "acp:update",
                serde_json::json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": t } }),
            ),
            ChatEvent::ToolStart { id, title } => self.emit(
                "acp:update",
                serde_json::json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "status": "in_progress" }),
            ),
            ChatEvent::ToolEnd { id, ok } => self.emit(
                "acp:update",
                serde_json::json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": if ok { "completed" } else { "failed" } }),
            ),
            ChatEvent::Notice(n) => self.emit("acp:notice", n),
        }
    }

    async fn run_api(
        self: Arc<Self>,
        api: ResolvedApi,
        mut rx: mpsc::UnboundedReceiver<Cmd>,
    ) -> anyhow::Result<()> {
        enum Outcome {
            Done(anyhow::Result<()>),
            Cancelled,
            Shutdown,
        }
        let mut session = ChatSession::start(self.state.clone(), api.clone()).await?;
        self.set_status("ready", Some(format!("Connected to {}", api.label)));

        while let Some(cmd) = rx.recv().await {
            let text = match cmd {
                Cmd::Prompt(t) => t,
                Cmd::Cancel => continue,
                Cmd::Shutdown => return Ok(()),
            };
            let base = self.state.snapshots.head_id();
            self.set_status("busy", None);
            let mark = session.mark();
            let outcome = {
                let hub = self.clone();
                let emit = move |ev: ChatEvent| hub.chat_event(ev);
                let turn = session.turn(&text, &emit);
                tokio::pin!(turn);
                loop {
                    tokio::select! {
                        res = &mut turn => break Outcome::Done(res),
                        cmd = rx.recv() => match cmd {
                            Some(Cmd::Cancel) => break Outcome::Cancelled,
                            Some(Cmd::Prompt(_)) => self.emit("acp:notice", "The AI is still working. Press Esc to stop it first."),
                            Some(Cmd::Shutdown) | None => break Outcome::Shutdown,
                        }
                    }
                }
            };
            match outcome {
                Outcome::Done(Ok(())) => self.emit("acp:done", serde_json::json!({ "stopReason": "end_turn" })),
                Outcome::Done(Err(e)) => self.emit("acp:done", serde_json::json!({ "error": format!("{e:#}") })),
                Outcome::Cancelled => {
                    session.rollback(mark, &text);
                    self.emit("acp:done", serde_json::json!({ "stopReason": "cancelled" }));
                }
                Outcome::Shutdown => return Ok(()),
            }
            self.group_turn(base, &text).await;
            self.set_status("ready", None);
        }
        Ok(())
    }

    // ------------------------------------------ command-line agent (ACP)

    async fn run_cli(
        self: Arc<Self>,
        name: String,
        preset: AgentPreset,
        mut rx: mpsc::UnboundedReceiver<Cmd>,
    ) -> anyhow::Result<()> {
        let ui_dir = self.state.paths.ui_dir.clone();
        let mut agent = process::spawn(&preset, &ui_dir)?;
        let stdin = agent.child.stdin.take().expect("piped stdin");
        let stdout = agent.child.stdout.take().expect("piped stdout");
        let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());

        let notify_hub = self.clone();
        let perm_hub = self.clone();
        let main_hub = self.clone();
        let auto_approve = self.state.ai.auto_approve_app_tools();
        let label = cli_label(&name);

        let result = agent_client_protocol::Client
            .v1()
            .name("malleable-notes")
            .on_receive_notification(
                async move |n: SessionNotification, _cx| {
                    match serde_json::to_value(&n.update) {
                        Ok(v) => notify_hub.emit("acp:update", v),
                        Err(e) => tracing::warn!("unserializable session update: {e}"),
                    }
                    Ok(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                async move |req: RequestPermissionRequest, responder, _cx| {
                    let hub = perm_hub.clone();
                    let request_json = serde_json::to_value(&req).unwrap_or(Value::Null);
                    if auto_approve && is_own_tool(&request_json) {
                        if let Some(id) = allow_option(&req) {
                            return responder.respond(RequestPermissionResponse::new(
                                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id)),
                            ));
                        }
                    }
                    // Ask the user in the command bar; answer asynchronously so
                    // the connection keeps processing other messages.
                    let id = hub.next_id.fetch_add(1, Ordering::Relaxed);
                    let (tx, rx) = oneshot::channel();
                    hub.permissions.lock().unwrap().insert(id, tx);
                    hub.emit(
                        "acp:permission",
                        serde_json::json!({ "id": id, "request": request_json }),
                    );
                    tokio::spawn(async move {
                        let choice = rx.await.ok().flatten();
                        let outcome = match choice {
                            Some(option) => RequestPermissionOutcome::Selected(
                                SelectedPermissionOutcome::new(option),
                            ),
                            None => RequestPermissionOutcome::Cancelled,
                        };
                        let _ = responder.respond(RequestPermissionResponse::new(outcome));
                    });
                    Ok(())
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
                main_hub.session_loop(cx, &label, &ui_dir, &mut rx).await
            })
            .await;

        let stderr_tail = agent.stderr_tail();
        let _ = agent.child.start_kill();
        match result {
            Ok(()) => Ok(()),
            Err(e) => {
                let mut msg = format!("{e}");
                if !stderr_tail.is_empty() {
                    msg.push_str("\n\nAgent output:\n");
                    msg.push_str(&stderr_tail);
                }
                Err(anyhow::anyhow!(msg))
            }
        }
    }

    async fn session_loop(
        &self,
        cx: ConnectionTo<Agent>,
        name: &str,
        ui_dir: &PathBuf,
        rx: &mut mpsc::UnboundedReceiver<Cmd>,
    ) -> Result<(), agent_client_protocol::Error> {
        let init = cx
            .send_request(
                InitializeRequest::new(ProtocolVersion::V1)
                    .client_info(Implementation::new("malleable-notes", env!("CARGO_PKG_VERSION"))),
            )
            .block_task()
            .await?;
        tracing::info!("agent initialized: {:?}", init.agent_info);

        let bridge = crate::bridge_exe_path();
        let server = McpServerStdio::new(MCP_SERVER_NAME, bridge).env(vec![EnvVariable::new(
            crate::paths::HOME_ENV,
            self.state.paths.home.to_string_lossy(),
        )]);
        let session = cx
            .send_request(
                NewSessionRequest::new(ui_dir.clone()).mcp_servers(vec![McpServer::Stdio(server)]),
            )
            .block_task()
            .await?;
        let sid = session.session_id;
        self.set_status("ready", Some(format!("Connected to {name}")));

        let mut first = true;
        while let Some(cmd) = rx.recv().await {
            let text = match cmd {
                Cmd::Prompt(t) => t,
                Cmd::Cancel => continue,
                Cmd::Shutdown => return Ok(()),
            };
            let base = self.state.snapshots.head_id();
            let title = text.clone();
            let text = if first {
                first = false;
                format!("{PREAMBLE}{}{PREAMBLE_END}\n\n{text}", self.state.ai.app_name_note())
            } else {
                text
            };
            self.set_status("busy", None);
            let request = PromptRequest::new(
                sid.clone(),
                vec![ContentBlock::Text(TextContent::new(text))],
            );
            let fut = cx.send_request(request).block_task();
            tokio::pin!(fut);
            loop {
                tokio::select! {
                    res = &mut fut => {
                        match res {
                            Ok(r) => self.emit("acp:done", serde_json::json!({ "stopReason": r.stop_reason })),
                            Err(e) => self.emit("acp:done", serde_json::json!({ "error": e.to_string() })),
                        }
                        break;
                    }
                    cmd = rx.recv() => match cmd {
                        Some(Cmd::Cancel) => {
                            let _ = cx.send_notification(CancelNotification::new(sid.clone()));
                            self.resolve_all_permissions(None);
                        }
                        Some(Cmd::Prompt(_)) => self.emit("acp:notice", "The agent is still working. Press Esc to stop it first."),
                        Some(Cmd::Shutdown) | None => {
                            let _ = cx.send_notification(CancelNotification::new(sid.clone()));
                            return Ok(());
                        }
                    }
                }
            }
            self.group_turn(base, &title).await;
            self.set_status("ready", None);
        }
        Ok(())
    }
}

/// True when a permission request is for one of this app's own MCP tools,
/// identified by the tool name the agent reports (never by free-form input).
fn is_own_tool(request: &Value) -> bool {
    let meta = &request["toolCall"]["_meta"];
    let prefix = format!("mcp__{MCP_SERVER_NAME}__");
    let by_name = meta["claudeCode"]["toolName"]
        .as_str()
        .is_some_and(|n| n.starts_with(&prefix));
    let by_server = meta["claudeCode"]["mcpServer"]["name"].as_str() == Some(MCP_SERVER_NAME);
    by_name || by_server
}

/// Prefer the narrowest "allow" option.
fn allow_option(req: &RequestPermissionRequest) -> Option<agent_client_protocol::v1::schema::PermissionOptionId> {
    [PermissionOptionKind::AllowOnce, PermissionOptionKind::AllowAlways]
        .iter()
        .find_map(|kind| {
            req.options
                .iter()
                .find(|o| o.kind == *kind)
                .map(|o| o.option_id.clone())
        })
}

#[cfg(test)]
mod tests {
    use super::is_own_tool;
    use serde_json::json;

    #[test]
    fn own_tool_detection_uses_tool_identity_only() {
        let own = json!({"toolCall": {"_meta": {"claudeCode": {"toolName": "mcp__malleable-notes__ui_write_file"}}}});
        assert!(is_own_tool(&own));
        let server = json!({"toolCall": {"_meta": {"claudeCode": {"toolName": "x", "mcpServer": {"name": "malleable-notes"}}}}});
        assert!(is_own_tool(&server));
        let bash = json!({"toolCall": {"title": "mcp__malleable-notes__ui_write_file", "rawInput": {"command": "mcp__malleable-notes__x"}, "_meta": {"claudeCode": {"toolName": "Bash"}}}});
        assert!(!is_own_tool(&bash));
        let other = json!({"toolCall": {"_meta": {"claudeCode": {"toolName": "mcp__malleable-notes-evil__x"}}}});
        assert!(!is_own_tool(&other));
        assert!(!is_own_tool(&json!({})));
    }
}
