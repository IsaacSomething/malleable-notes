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

pub mod api_options;
pub mod options;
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
    SelectedPermissionOutcome, SessionConfigId, SessionId, SessionNotification,
    SetSessionConfigOptionRequest, TextContent,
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
    /// Change the model or thinking level (an option id and one of its values).
    SetOption { id: String, value: String },
    Shutdown,
}

pub struct AgentHub {
    app: AppHandle,
    state: Arc<AppState>,
    live: Mutex<Option<mpsc::UnboundedSender<Cmd>>>,
    permissions: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    next_id: AtomicU64,
    status: Mutex<Status>,
    /// The model and thinking-level pickers of the running session (empty until
    /// the agent has reported them).
    options: Mutex<Vec<options::OptionView>>,
    /// Counts sessions. A session that has been replaced must not touch the
    /// status or pickers of the new one when it winds down.
    epoch: AtomicU64,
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
            options: Mutex::new(Vec::new()),
            epoch: AtomicU64::new(0),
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
        self.epoch.fetch_add(1, Ordering::SeqCst); // the old session is now a stale one
        self.resolve_all_permissions(None);
        self.clear_options();
        let idle = Self::idle_status(&self.state);
        self.set_status(idle.state, None);
    }

    /// Start the AI without sending it anything, so its model and thinking-level
    /// pickers can be filled before the first message. For a command-line agent that
    /// costs a process, for an API provider a request for its model list; neither
    /// uses tokens. Does nothing when no AI is connected or a session is already running.
    pub fn warm_start(self: &Arc<Self>) {
        if self.state.ai.active().is_none() {
            return;
        }
        let mut live = self.live.lock().unwrap();
        if live.as_ref().is_some_and(|tx| !tx.is_closed()) {
            return;
        }
        match self.start() {
            Ok(tx) => *live = Some(tx),
            Err(e) => tracing::warn!("could not start the agent ahead of time: {e:#}"),
        }
    }

    // ---------------------------------------- model and thinking level

    /// The pickers the running session reports (empty when none).
    pub fn options(&self) -> Vec<options::OptionView> {
        self.options.lock().unwrap().clone()
    }

    fn is_current(&self, epoch: u64) -> bool {
        self.epoch.load(Ordering::SeqCst) == epoch
    }

    /// Show these pickers in the panel, unless the session they came from has been replaced.
    fn publish_options(&self, epoch: u64, views: Vec<options::OptionView>) {
        if !self.is_current(epoch) {
            return;
        }
        *self.options.lock().unwrap() = views.clone();
        self.emit("acp:options", views);
    }

    fn clear_options(&self) {
        let had = !std::mem::take(&mut *self.options.lock().unwrap()).is_empty();
        if had {
            self.emit("acp:options", Vec::<options::OptionView>::new());
        }
    }

    /// Change the model or thinking level of the running session. Only a choice the
    /// agent itself offered is accepted; the change happens between requests.
    pub fn set_option(&self, id: String, value: String) -> anyhow::Result<()> {
        if !options::accepts(&self.options(), &id, &value) {
            anyhow::bail!("the AI doesn't offer that choice");
        }
        if self.status().state == "busy" {
            anyhow::bail!("Wait for the AI to finish its current request first.");
        }
        let live = self.live.lock().unwrap();
        let tx = live
            .as_ref()
            .filter(|tx| !tx.is_closed())
            .ok_or_else(|| anyhow::anyhow!("the AI isn't running"))?;
        tx.send(Cmd::SetOption { id, value })
            .map_err(|_| anyhow::anyhow!("the agent connection closed"))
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
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.clear_options();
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
                        Active::Cli { name, preset } => hub.clone().run_cli(name, preset, epoch, rx).await,
                        Active::Api(api) => hub.clone().run_api(api, epoch, rx).await,
                    }
                });
                // A session that was replaced while it wound down leaves the new one's
                // status, pickers and permission prompts alone.
                let current = hub.is_current(epoch);
                match result {
                    Ok(()) if current => hub.set_status(Self::idle_status(&hub.state).state, None),
                    Ok(()) => {}
                    Err(e) => {
                        tracing::warn!("agent {name} stopped: {e:#}");
                        if current {
                            hub.set_status("error", Some(format!("{e:#}")));
                        }
                    }
                }
                if current {
                    hub.resolve_all_permissions(None);
                    hub.clear_options();
                }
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

    /// Work out the model and thinking pickers for an API provider's current model, give the thinking
    /// choice to the session (it goes out with every request) and show the pickers in the panel.
    fn show_api_options(
        &self,
        epoch: u64,
        session: &mut ChatSession,
        api: &ResolvedApi,
        facts: &api_options::Facts,
    ) {
        let saved = self.state.ai.choices(&api.name);
        let saved = saved.get(api_options::THINKING_ID).map(String::as_str);
        let (views, send) = api_options::build(api.protocol, &api.model, facts, saved);
        session.set_reasoning(send);
        self.publish_options(epoch, views);
    }

    async fn run_api(
        self: Arc<Self>,
        mut api: ResolvedApi,
        epoch: u64,
        mut rx: mpsc::UnboundedReceiver<Cmd>,
    ) -> anyhow::Result<()> {
        enum Outcome {
            Done(anyhow::Result<()>),
            Cancelled,
            Shutdown,
        }
        let mut session = ChatSession::start(self.state.clone(), api.clone()).await?;
        // The service's models, and which can think, for the panel's pickers. A service that
        // does not answer just leaves them out; it never keeps the AI from starting.
        let facts = api_options::fetch(&api).await;
        self.show_api_options(epoch, &mut session, &api, &facts);
        self.set_status("ready", Some(format!("Connected to {}", api.label)));

        while let Some(cmd) = rx.recv().await {
            let text = match cmd {
                Cmd::Prompt(t) => t,
                Cmd::Cancel => continue,
                Cmd::SetOption { id, value } => {
                    let saved = match id.as_str() {
                        api_options::MODEL_ID => self.state.ai.set_api_model(&api.name, &value).map(|()| {
                            api.model = value.clone();
                            session.set_model(&value);
                        }),
                        api_options::THINKING_ID => self.state.ai.set_choice(&api.name, &id, &value),
                        _ => Ok(()),
                    };
                    if let Err(e) = saved {
                        self.emit("acp:notice", format!("Couldn't change that setting: {e:#}"));
                    }
                    // A new model can change what thinking offers; this also puts the pickers
                    // back to what is really in force after a failure.
                    self.show_api_options(epoch, &mut session, &api, &facts);
                    self.set_status("ready", None); // the status line names the model
                    continue;
                }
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
                            Some(Cmd::SetOption { .. }) => self.emit("acp:notice", "Wait for the AI to finish before changing that setting."),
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
        epoch: u64,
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
                main_hub.session_loop(cx, &label, &name, epoch, &ui_dir, &mut rx).await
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

    /// Ask the agent to change one of its session options. It answers with the full,
    /// refreshed list (a new model can change the thinking levels on offer).
    async fn set_config_option(
        &self,
        cx: &ConnectionTo<Agent>,
        sid: &SessionId,
        id: &str,
        value: &str,
    ) -> Result<Vec<options::OptionView>, agent_client_protocol::Error> {
        let reply = cx
            .send_request(SetSessionConfigOptionRequest::new(sid.clone(), SessionConfigId::new(id), value))
            .block_task()
            .await?;
        Ok(options::views(&reply.config_options))
    }

    async fn session_loop(
        &self,
        cx: ConnectionTo<Agent>,
        name: &str,
        provider: &str,
        epoch: u64,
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

        // The model and thinking level the agent offers. Bring it to what the user picked
        // last time first (model before thinking level: the levels depend on the model),
        // so a message sent right away already runs with it.
        let mut opts = options::views(session.config_options.as_deref().unwrap_or_default());
        let saved = self.state.ai.choices(provider);
        for category in [options::MODEL, options::THOUGHT_LEVEL] {
            let Some((id, value)) = options::restore_step(&opts, &saved, category) else { continue };
            match self.set_config_option(&cx, &sid, &id, &value).await {
                Ok(fresh) => opts = fresh,
                // Not fatal: the agent keeps its own setting.
                Err(e) => tracing::warn!("could not restore {id}={value} on {name}: {e}"),
            }
        }
        self.publish_options(epoch, opts.clone());
        self.set_status("ready", Some(format!("Connected to {name}")));

        let mut first = true;
        while let Some(cmd) = rx.recv().await {
            let text = match cmd {
                Cmd::Prompt(t) => t,
                Cmd::Cancel => continue,
                Cmd::SetOption { id, value } => {
                    match self.set_config_option(&cx, &sid, &id, &value).await {
                        Ok(fresh) => {
                            opts = fresh;
                            if let Err(e) = self.state.ai.set_choice(provider, &id, &value) {
                                tracing::warn!("could not remember the choice: {e:#}");
                            }
                        }
                        Err(e) => self.emit("acp:notice", format!("Couldn't change that setting: {e}")),
                    }
                    // Also after a failure, so the picker snaps back to what is really in force.
                    self.publish_options(epoch, opts.clone());
                    continue;
                }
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
                        Some(Cmd::SetOption { .. }) => self.emit("acp:notice", "Wait for the agent to finish before changing that setting."),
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
