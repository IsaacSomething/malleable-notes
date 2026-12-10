//! AI provider settings: which AI the Ctrl+K bar talks to and how to reach it.
//!
//! Two kinds of provider exist:
//! * **CLI agents** (`config.agent.presets`): a coding agent run as a
//!   subprocess over the Agent Client Protocol (Claude Code, Gemini CLI, …).
//! * **API providers** (`config.agent.apis`): any service that speaks the
//!   OpenAI `chat/completions` API: Ollama, LM Studio, OpenAI, OpenRouter, …
//!   The app drives those itself (see [`chat`]).
//!
//! Settings can change at runtime (the setup window edits them), so this is a
//! small store with interior mutability that writes `config.toml` and
//! `secrets.toml` back. API keys only ever live in `secrets.toml` (or an
//! environment variable) and are never sent to any window.

pub mod chat;
pub mod probe;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{
    clean_app_name, read_toml, valid_provider_name, AgentConfig, AgentPreset, Appearance, ApiProvider,
    Config, NotesAccess, Protocol, SpeechConfig, VoiceConfig, BUILTIN_PRESETS, DEFAULT_APP_NAME, DEFAULT_OLLAMA_CONTEXT,
};
use crate::paths::Paths;

/// A ready-to-use API provider, with its key resolved.
#[derive(Debug, Clone)]
pub struct ResolvedApi {
    pub name: String,
    pub label: String,
    pub base_url: String,
    pub model: String,
    pub protocol: Protocol,
    /// Context window to request (Ollama only); never 0.
    pub context_length: u32,
    pub api_key: Option<String>,
}

/// The provider the command bar is currently set to use.
#[derive(Debug, Clone)]
pub enum Active {
    Cli { name: String, preset: AgentPreset },
    Api(ResolvedApi),
}

impl Active {
    /// What the status line shows, for example "Claude Code" or "Ollama · qwen3".
    pub fn label(&self) -> String {
        match self {
            Active::Cli { name, .. } => cli_label(name),
            Active::Api(a) => {
                if a.model.is_empty() {
                    a.label.clone()
                } else {
                    format!("{} · {}", a.label, a.model)
                }
            }
        }
    }
}

pub fn cli_label(name: &str) -> String {
    match name {
        "claude" => "Claude Code".into(),
        "gemini" => "Gemini CLI".into(),
        "codex" => "Codex CLI".into(),
        other => other.into(),
    }
}

/// A one-click starting point shown in the setup window.
#[derive(Debug, Serialize)]
pub struct Template {
    pub id: &'static str,
    pub label: &'static str,
    pub blurb: &'static str,
    pub base_url: &'static str,
    /// "openai" or "ollama" (see [`Protocol`]).
    pub protocol: &'static str,
    /// Runs on this computer; nothing leaves it.
    pub local: bool,
    pub needs_key: bool,
    /// Environment variable people commonly keep this key in.
    pub key_env: &'static str,
    /// Where to create a key (opened in the system browser).
    pub key_url: &'static str,
    pub model_hint: &'static str,
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "ollama",
        label: "Ollama",
        blurb: "Models running on this computer. Free and private.",
        base_url: "http://localhost:11434",
        protocol: "ollama",
        local: true,
        needs_key: false,
        key_env: "",
        key_url: "",
        model_hint: "",
    },
    Template {
        id: "lmstudio",
        label: "LM Studio",
        blurb: "Local models served by LM Studio. Free and private.",
        base_url: "http://localhost:1234/v1",
        protocol: "openai",
        local: true,
        needs_key: false,
        key_env: "",
        key_url: "",
        model_hint: "",
    },
    Template {
        id: "openai",
        label: "OpenAI",
        blurb: "GPT models with your OpenAI API key.",
        base_url: "https://api.openai.com/v1",
        protocol: "openai",
        local: false,
        needs_key: true,
        key_env: "OPENAI_API_KEY",
        key_url: "https://platform.openai.com/api-keys",
        model_hint: "",
    },
    Template {
        id: "anthropic",
        label: "Anthropic",
        blurb: "Claude models with your Anthropic API key.",
        base_url: "https://api.anthropic.com/v1",
        protocol: "openai",
        local: false,
        needs_key: true,
        key_env: "ANTHROPIC_API_KEY",
        key_url: "https://console.anthropic.com/settings/keys",
        model_hint: "claude-sonnet-5-5",
    },
    Template {
        id: "gemini",
        label: "Google Gemini",
        blurb: "Gemini models with a Google AI Studio key.",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        protocol: "openai",
        local: false,
        needs_key: true,
        key_env: "GEMINI_API_KEY",
        key_url: "https://aistudio.google.com/apikey",
        model_hint: "",
    },
    Template {
        id: "openrouter",
        label: "OpenRouter",
        blurb: "One key for hundreds of models from many labs.",
        base_url: "https://openrouter.ai/api/v1",
        protocol: "openai",
        local: false,
        needs_key: true,
        key_env: "OPENROUTER_API_KEY",
        key_url: "https://openrouter.ai/keys",
        model_hint: "",
    },
    Template {
        id: "groq",
        label: "Groq",
        blurb: "Very fast hosted open models.",
        base_url: "https://api.groq.com/openai/v1",
        protocol: "openai",
        local: false,
        needs_key: true,
        key_env: "GROQ_API_KEY",
        key_url: "https://console.groq.com/keys",
        model_hint: "",
    },
];

/// Pages (besides each provider's "get a key" page) the setup window may open.
const EXTRA_EXTERNAL_URLS: &[&str] = &[
    "https://ollama.com/download",
    // "See all models that can use tools" on the Local Models screen.
    "https://ollama.com/search?c=tools",
    "https://lmstudio.ai",
];

/// URLs the setup window may ask the app to open in the browser. Only these
/// exact addresses: the page can't make the app open anything else.
pub fn is_allowed_external_url(url: &str) -> bool {
    EXTRA_EXTERNAL_URLS.contains(&url)
        || TEMPLATES.iter().any(|t| !t.key_url.is_empty() && t.key_url == url)
}

#[derive(Debug, Serialize)]
pub struct ProviderView {
    pub name: String,
    /// "api" or "cli".
    pub kind: &'static str,
    pub label: String,
    /// One line for humans: the URL and model, or the command.
    pub detail: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub protocol: Option<Protocol>,
    pub context_length: Option<u32>,
    pub has_key: bool,
    pub active: bool,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub welcome_done: bool,
    /// Whether an AI may read the user's notes: "ask", "allow" or "deny" (see [`NotesAccess`]).
    pub notes_access: NotesAccess,
    pub active: Option<String>,
    pub providers: Vec<ProviderView>,
    pub templates: &'static [Template],
}

/// What the setup window sends to add or change a provider.
#[derive(Debug, Deserialize)]
pub struct SaveInput {
    pub name: String,
    /// "api" or "cli".
    pub kind: String,
    pub label: Option<String>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// "openai" (default) or "ollama".
    pub protocol: Option<String>,
    /// Ollama context window in tokens; 0 or missing means the default.
    pub context_length: Option<u32>,
    /// Empty or missing keeps the stored key.
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub activate: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretsFile {
    #[serde(default)]
    keys: BTreeMap<String, String>,
}

/// What a change to the settings does to the saved API keys.
#[derive(Clone, Copy)]
enum KeyChange<'a> {
    Keep,
    Set(&'a str, &'a str),
    Forget(&'a str),
    ForgetAll,
}

#[derive(Clone)]
struct Inner {
    welcome_done: bool,
    appearance: Appearance,
    /// The user's name for the app; empty means [`DEFAULT_APP_NAME`].
    app_name: String,
    notes_access: NotesAccess,
    agent: AgentConfig,
    /// The speech-to-text model, if one is set up (`voice.rs`).
    voice: VoiceConfig,
    /// The text-to-speech model, if one is set up (`speech.rs`).
    speech: SpeechConfig,
    keys: BTreeMap<String, String>,
}

pub struct AiSettings {
    config_path: PathBuf,
    secrets_path: PathBuf,
    inner: RwLock<Inner>,
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    // The API keys are written owner-only from the moment the file exists.
    if path.file_name().is_some_and(|n| n == "secrets.toml") {
        return crate::config::write_private(path, text);
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// Why the saved API keys could not be read, if they couldn't. The app then starts without them,
/// and leaves the file as it is.
pub fn secrets_problem(path: &Path) -> Option<String> {
    read_toml::<SecretsFile>(path).err().map(|e| {
        format!(
            "{e}, so your saved API keys were not loaded. The file has not been changed: fix it (File, Open Data \
             Folder) and restart the app, or delete it and enter your keys again."
        )
    })
}

/// Trim and drop a trailing slash so `base_url + "/chat/completions"` is right.
pub fn normalize_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// Like [`normalize_base_url`], and for Ollama's native protocol also drop a
/// pasted `/v1` suffix (its native API lives at the server root).
pub fn normalize_for(protocol: Protocol, url: &str) -> String {
    let url = normalize_base_url(url);
    match protocol {
        Protocol::Ollama => url.strip_suffix("/v1").map(str::to_string).unwrap_or(url),
        Protocol::Openai => url,
    }
}

/// Parse the protocol name sent by the setup window.
pub fn parse_protocol(name: Option<&str>) -> Result<Protocol> {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        None | Some("openai") => Ok(Protocol::Openai),
        Some("ollama") => Ok(Protocol::Ollama),
        Some(other) => bail!("unknown protocol {other:?}"),
    }
}

impl AiSettings {
    pub fn new(config: &Config, paths: &Paths) -> Self {
        let keys = std::fs::read_to_string(&paths.secrets_path)
            .ok()
            .and_then(|t| toml::from_str::<SecretsFile>(&t).ok())
            .map(|s| s.keys)
            .unwrap_or_default();
        Self {
            config_path: paths.config_path.clone(),
            secrets_path: paths.secrets_path.clone(),
            inner: RwLock::new(Inner {
                welcome_done: config.welcome_done,
                appearance: config.appearance,
                // A hand-edited file may hold anything: keep only a name we would have accepted.
                app_name: clean_app_name(&config.app_name).unwrap_or_default(),
                notes_access: config.notes_access,
                agent: config.agent.clone(),
                // A hand-edited file may hold anything: keep it only if it is one we would have saved.
                voice: crate::voice::clean(config.voice.clone()).unwrap_or_default(),
                speech: crate::speech::clean(config.speech.clone()).unwrap_or_default(),
                keys,
            }),
        }
    }

    pub fn welcome_done(&self) -> bool {
        self.inner.read().unwrap().welcome_done
    }

    /// The base look. It lives here, not in `AppState::config`, because this
    /// store is the one writer of `config.toml` while the app runs.
    pub fn appearance(&self) -> Appearance {
        self.inner.read().unwrap().appearance
    }

    pub fn set_appearance(&self, appearance: Appearance) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if inner.appearance == appearance {
            return Ok(());
        }
        let before = inner.clone();
        inner.appearance = appearance;
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// Whether an AI may read the text of the user's notes. Like the look, it lives here and not in
    /// `AppState::config`, because this store is the one writer of `config.toml` while the app runs.
    pub fn notes_access(&self) -> NotesAccess {
        self.inner.read().unwrap().notes_access
    }

    pub fn set_notes_access(&self, access: NotesAccess) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if inner.notes_access == access {
            return Ok(());
        }
        let before = inner.clone();
        inner.notes_access = access;
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// The speech-to-text model the user set up (AI, Local Models); `is_unset()` while there is none.
    /// Like the look, it lives here and not in `AppState::config`: this store writes `config.toml`.
    pub fn voice(&self) -> VoiceConfig {
        self.inner.read().unwrap().voice.clone()
    }

    /// Save the speech-to-text model, checked first (`voice::clean`). Returns what was saved.
    pub fn set_voice(&self, voice: VoiceConfig) -> Result<VoiceConfig> {
        let voice = crate::voice::clean(voice)?;
        let mut inner = self.inner.write().unwrap();
        if inner.voice != voice {
            let before = inner.clone();
            inner.voice = voice;
            self.commit(&mut inner, before, KeyChange::Keep)?;
        }
        Ok(inner.voice.clone())
    }

    /// Stop using a speech-to-text model. The model itself, and anything downloaded for it, stay
    /// where they are.
    pub fn remove_voice(&self) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if inner.voice.is_unset() {
            return Ok(());
        }
        let before = inner.clone();
        inner.voice = VoiceConfig::default();
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// The text-to-speech model the user set up (AI, Local Models); `is_unset()` while there is none.
    pub fn speech(&self) -> SpeechConfig {
        self.inner.read().unwrap().speech.clone()
    }

    /// Save the text-to-speech model, checked first (`speech::clean`). Returns what was saved.
    pub fn set_speech(&self, speech: SpeechConfig) -> Result<SpeechConfig> {
        let speech = crate::speech::clean(speech)?;
        let mut inner = self.inner.write().unwrap();
        if inner.speech != speech {
            let before = inner.clone();
            inner.speech = speech;
            self.commit(&mut inner, before, KeyChange::Keep)?;
        }
        Ok(inner.speech.clone())
    }

    /// Stop using a text-to-speech model. The model itself, and anything downloaded for it, stay where
    /// they are.
    pub fn remove_speech(&self) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if inner.speech.is_unset() {
            return Ok(());
        }
        let before = inner.clone();
        inner.speech = SpeechConfig::default();
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// The name to show for the app: the user's own, or the default.
    pub fn app_name(&self) -> String {
        Self::display_name(&self.inner.read().unwrap())
    }

    /// The name the user chose, or `""` while the app still has its default name.
    pub fn custom_app_name(&self) -> String {
        self.inner.read().unwrap().app_name.clone()
    }

    fn display_name(inner: &Inner) -> String {
        if inner.app_name.is_empty() { DEFAULT_APP_NAME.to_string() } else { inner.app_name.clone() }
    }

    /// Save the user's name for the app (empty goes back to the default). Returns the name
    /// that is now showing.
    pub fn set_app_name(&self, raw: &str) -> Result<String> {
        let name = clean_app_name(raw)?;
        let mut inner = self.inner.write().unwrap();
        if inner.app_name != name {
            let before = inner.clone();
            inner.app_name = name;
            self.commit(&mut inner, before, KeyChange::Keep)?;
        }
        Ok(Self::display_name(&inner))
    }

    /// A sentence for the AI's instructions when the user has named the app, with a leading
    /// space so it can follow a sentence; empty while the app has its default name.
    pub fn app_name_note(&self) -> String {
        let inner = self.inner.read().unwrap();
        if inner.app_name.is_empty() {
            return String::new();
        }
        format!(
            " The user has named their app “{}”: use that name when you talk about the app. An interface can show it with `appStatus.get()` (the `app_name` field).",
            inner.app_name
        )
    }

    /// Back to a first launch: the welcome flow shows again, the look
    /// follows the system and the app has its default name again. With `forget_ai`,
    /// saved AI connections, custom agents and API keys go too (the approval
    /// setting is kept).
    pub fn start_over(&self, forget_ai: bool) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        let before = inner.clone();
        inner.welcome_done = false;
        inner.appearance = Appearance::System;
        inner.app_name.clear();
        // A first launch asks again, whatever was allowed before.
        inner.notes_access = NotesAccess::default();
        if forget_ai {
            let keep = inner.agent.auto_approve_app_tools;
            inner.agent = AgentConfig::default();
            inner.agent.auto_approve_app_tools = keep;
            // The speech models are connections like the AIs are.
            inner.voice = VoiceConfig::default();
            inner.speech = SpeechConfig::default();
        }
        let keys = if forget_ai { KeyChange::ForgetAll } else { KeyChange::Keep };
        self.commit(&mut inner, before, keys)
    }

    pub fn auto_approve_app_tools(&self) -> bool {
        self.inner.read().unwrap().agent.auto_approve_app_tools
    }

    /// What the user last picked in the AI panel for provider `name` (option id to value).
    pub fn choices(&self, name: &str) -> BTreeMap<String, String> {
        self.inner.read().unwrap().agent.choices.get(name).cloned().unwrap_or_default()
    }

    /// Use another model for API provider `name` (picked in the AI panel).
    pub fn set_api_model(&self, name: &str, model: &str) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            bail!("choose a model first");
        }
        let mut inner = self.inner.write().unwrap();
        let before = inner.clone();
        let Some(api) = inner.agent.apis.get_mut(name) else {
            bail!("there is no API provider called {name:?}");
        };
        if api.model == model {
            return Ok(());
        }
        api.model = model.to_string();
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// Remember a pick from the AI panel so the next session starts with it.
    pub fn set_choice(&self, name: &str, id: &str, value: &str) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        let before = inner.clone();
        let slot = inner.agent.choices.entry(name.to_string()).or_default();
        if slot.get(id).is_some_and(|v| v == value) {
            return Ok(());
        }
        slot.insert(id.to_string(), value.to_string());
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    pub fn set_welcome_done(&self, done: bool) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if inner.welcome_done == done {
            return Ok(());
        }
        let before = inner.clone();
        inner.welcome_done = done;
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// Resolve the stored key for provider `name`, falling back to the
    /// environment variable it names.
    fn key_for(inner: &Inner, name: &str, provider: &ApiProvider) -> Option<String> {
        if let Some(k) = inner.keys.get(name).filter(|k| !k.trim().is_empty()) {
            return Some(k.trim().to_string());
        }
        provider
            .api_key_env
            .as_deref()
            .and_then(|var| std::env::var(var).ok())
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }

    /// The key to use for a connection test: the one typed in, else the
    /// stored one for `name`, else the named environment variable.
    pub fn key_for_test(
        &self,
        name: Option<&str>,
        typed: Option<&str>,
        env: Option<&str>,
    ) -> Option<String> {
        if let Some(k) = typed.map(str::trim).filter(|k| !k.is_empty()) {
            return Some(k.to_string());
        }
        let inner = self.inner.read().unwrap();
        if let Some(k) = name
            .and_then(|n| inner.keys.get(n))
            .filter(|k| !k.trim().is_empty())
        {
            return Some(k.trim().to_string());
        }
        env.and_then(|var| std::env::var(var).ok())
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }

    pub fn active(&self) -> Option<Active> {
        let inner = self.inner.read().unwrap();
        let name = inner.agent.preset.as_str();
        if let Some(api) = inner.agent.apis.get(name) {
            return Some(Active::Api(ResolvedApi {
                name: name.to_string(),
                label: if api.label.is_empty() { name.to_string() } else { api.label.clone() },
                base_url: api.base_url.clone(),
                model: api.model.clone(),
                protocol: api.protocol,
                context_length: if api.context_length == 0 {
                    DEFAULT_OLLAMA_CONTEXT
                } else {
                    api.context_length
                },
                api_key: Self::key_for(&inner, name, api),
            }));
        }
        inner.agent.presets.get(name).map(|p| Active::Cli {
            name: name.to_string(),
            preset: p.clone(),
        })
    }

    pub fn overview(&self) -> Overview {
        let inner = self.inner.read().unwrap();
        let active = inner.agent.preset.clone();
        let mut providers = Vec::new();
        for (name, api) in &inner.agent.apis {
            providers.push(ProviderView {
                name: name.clone(),
                kind: "api",
                label: if api.label.is_empty() { name.clone() } else { api.label.clone() },
                detail: format!("{} · {}", api.base_url, if api.model.is_empty() { "no model chosen" } else { &api.model }),
                model: Some(api.model.clone()),
                base_url: Some(api.base_url.clone()),
                protocol: Some(api.protocol),
                context_length: Some(api.context_length),
                has_key: Self::key_for(&inner, name, api).is_some(),
                active: *name == active,
            });
        }
        // The three built-in command-line agents are offered by detection;
        // list one here only once it is in use, plus any custom agents.
        for (name, preset) in &inner.agent.presets {
            let builtin = BUILTIN_PRESETS.contains(&name.as_str());
            if builtin && *name != active {
                continue;
            }
            providers.push(ProviderView {
                name: name.clone(),
                kind: "cli",
                label: cli_label(name),
                detail: format!("{} {}", preset.command, preset.args.join(" ")).trim().to_string(),
                model: None,
                base_url: None,
                protocol: None,
                context_length: None,
                has_key: false,
                active: *name == active,
            });
        }
        Overview {
            welcome_done: inner.welcome_done,
            notes_access: inner.notes_access,
            active: (!active.is_empty()).then_some(active),
            providers,
            templates: TEMPLATES,
        }
    }

    pub fn save(&self, input: SaveInput) -> Result<()> {
        let name = input.name.trim().to_string();
        if !valid_provider_name(&name) {
            bail!("the name {name:?} is not allowed (use lowercase letters, digits, - and _)");
        }
        let mut inner = self.inner.write().unwrap();
        let before = inner.clone();
        let mut typed_key = None;
        match input.kind.as_str() {
            "api" => {
                if inner.agent.presets.contains_key(&name) {
                    bail!("{name:?} is already the name of a command-line agent; pick another name");
                }
                let protocol = parse_protocol(input.protocol.as_deref())?;
                let base_url = normalize_for(protocol, input.base_url.as_deref().unwrap_or(""));
                if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
                    bail!("the address must start with http:// or https://");
                }
                let model = input.model.as_deref().unwrap_or("").trim().to_string();
                if model.is_empty() {
                    bail!("choose a model first");
                }
                let existing = inner.agent.apis.get(&name).cloned().unwrap_or_default();
                let label = input
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| if existing.label.is_empty() { name.clone() } else { existing.label });
                let env = input
                    .api_key_env
                    .as_deref()
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .map(str::to_string);
                let context_length = match input.context_length {
                    Some(n) if n != 0 && !(2048..=1_048_576).contains(&n) => {
                        bail!("the context window must be between 2048 and 1048576 tokens")
                    }
                    Some(n) => n,
                    None => 0,
                };
                inner.agent.apis.insert(
                    name.clone(),
                    ApiProvider { label, base_url, model, protocol, context_length, api_key_env: env },
                );
                typed_key = input.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string);
            }
            "cli" => {
                if inner.agent.apis.contains_key(&name) {
                    bail!("{name:?} is already the name of an API provider; pick another name");
                }
                if let Some(command) = input.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                    inner.agent.presets.insert(
                        name.clone(),
                        AgentPreset {
                            command: command.to_string(),
                            args: input.args.unwrap_or_default(),
                            env: BTreeMap::new(),
                        },
                    );
                } else if !inner.agent.presets.contains_key(&name) {
                    bail!("enter the command that starts the agent");
                }
            }
            other => bail!("unknown provider kind {other:?}"),
        }
        if input.activate {
            inner.agent.preset = name.clone();
        }
        let keys = match &typed_key {
            Some(key) => KeyChange::Set(&name, key),
            None => KeyChange::Keep,
        };
        self.commit(&mut inner, before, keys)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        let before = inner.clone();
        let had_api = inner.agent.apis.remove(name).is_some();
        inner.agent.choices.remove(name);
        // Built-in agents can't be removed (they are re-added from defaults);
        // custom ones can.
        let had_cli = !BUILTIN_PRESETS.contains(&name) && inner.agent.presets.remove(name).is_some();
        if !had_api && !had_cli && !BUILTIN_PRESETS.contains(&name) {
            bail!("there is no provider called {name:?}");
        }
        if inner.agent.preset == name {
            inner.agent.preset.clear();
        }
        self.commit(&mut inner, before, KeyChange::Forget(name))
    }

    pub fn set_active(&self, name: &str) -> Result<()> {
        let mut inner = self.inner.write().unwrap();
        if !inner.agent.apis.contains_key(name) && !inner.agent.presets.contains_key(name) {
            bail!("there is no provider called {name:?}");
        }
        let before = inner.clone();
        inner.agent.preset = name.to_string();
        self.commit(&mut inner, before, KeyChange::Keep)
    }

    /// Save a change to the settings. If it can't be saved it is taken back, so the app never goes
    /// on doing something it has just said it could not do (reading notes, say).
    fn commit(&self, inner: &mut Inner, before: Inner, keys: KeyChange) -> Result<()> {
        self.persist(inner, keys).inspect_err(|_| *inner = before)
    }

    /// Write `config.toml` (re-reading it first so edits made by hand to other
    /// sections survive) and `secrets.toml`. A file that can't be read is never written
    /// over: whatever is in it, hotkeys or API keys, would be lost.
    ///
    /// The keys written are those in the file together with those in use, then `change`. The file
    /// may hold some that were never loaded: it could not be read at startup and has been mended
    /// since.
    fn persist(&self, inner: &mut Inner, change: KeyChange) -> Result<()> {
        let unsaved = |e: anyhow::Error| anyhow!("{e}, so nothing was saved. Fix the file (File, Open Data Folder) and try again.");
        let mut cfg: Config = read_toml(&self.config_path).map_err(unsaved)?.unwrap_or_default();
        let in_file = read_toml::<SecretsFile>(&self.secrets_path).map_err(unsaved)?.unwrap_or_default();
        let mut keys = inner.keys.clone();
        keys.extend(in_file.keys);
        match change {
            KeyChange::Keep => {}
            KeyChange::Set(name, key) => {
                keys.insert(name.to_string(), key.to_string());
            }
            KeyChange::Forget(name) => {
                keys.remove(name);
            }
            KeyChange::ForgetAll => keys.clear(),
        }
        cfg.welcome_done = inner.welcome_done;
        cfg.appearance = inner.appearance;
        cfg.app_name = inner.app_name.clone();
        cfg.notes_access = inner.notes_access;
        cfg.agent = inner.agent.clone();
        cfg.voice = inner.voice.clone();
        cfg.speech = inner.speech.clone();
        write_atomic(&self.config_path, &cfg.to_toml()?)?;
        let secrets = SecretsFile { keys };
        let body = toml::to_string_pretty(&secrets)?;
        write_atomic(
            &self.secrets_path,
            &format!("# API keys for Malleable Notes AI providers. Keep this file private.\n\n{body}"),
        )?;
        inner.keys = secrets.keys;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> (AiSettings, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::default();
        (AiSettings::new(&cfg, &paths), dir)
    }

    fn api(name: &str, key: Option<&str>, activate: bool) -> SaveInput {
        SaveInput {
            name: name.into(),
            kind: "api".into(),
            label: Some("Ollama".into()),
            base_url: Some("http://localhost:11434/v1/".into()),
            model: Some("qwen3".into()),
            protocol: None,
            context_length: None,
            api_key: key.map(str::to_string),
            api_key_env: None,
            command: None,
            args: None,
            activate,
        }
    }

    #[test]
    fn fresh_install_has_no_active_provider() {
        let (ai, _d) = settings();
        assert!(ai.active().is_none());
        assert!(!ai.welcome_done());
        let o = ai.overview();
        assert!(o.active.is_none());
        assert!(o.providers.is_empty(), "built-in CLIs are offered by detection, not listed");
    }

    #[test]
    fn appearance_is_saved_and_survives_other_settings_writes() {
        let (ai, dir) = settings();
        assert_eq!(ai.appearance(), Appearance::System);
        ai.set_appearance(Appearance::Dark).unwrap();
        // Saving a provider rewrites config.toml; the look must not be lost.
        ai.save(api("ollama", None, true)).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert_eq!(cfg.appearance, Appearance::Dark);
        assert_eq!(AiSettings::new(&cfg, &paths).appearance(), Appearance::Dark);
    }

    fn whisper(model: &str) -> VoiceConfig {
        VoiceConfig { kind: "faster-whisper".into(), model: model.into(), ..VoiceConfig::default() }
    }

    #[test]
    fn the_voice_model_is_checked_saved_and_survives_other_settings_writes() {
        let (ai, dir) = settings();
        assert!(ai.voice().is_unset());
        // What can't be used is refused, and nothing is saved.
        assert!(ai.set_voice(VoiceConfig { kind: "server".into(), model: "small".into(), base_url: "https://api.openai.com".into(), ..VoiceConfig::default() }).is_err());
        assert!(ai.voice().is_unset());

        let saved = ai.set_voice(whisper(" small ")).unwrap();
        assert_eq!((saved.model.as_str(), saved.command.as_str(), saved.label.as_str()), ("small", "python", "faster-whisper"));
        // Saving a provider rewrites config.toml; the voice model must not be lost.
        ai.save(api("ollama", None, true)).unwrap();
        ai.set_appearance(Appearance::Dark).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert_eq!(cfg.voice, saved);
        assert_eq!(AiSettings::new(&cfg, &paths).voice(), saved, "and it is there after a restart");

        ai.remove_voice().unwrap();
        assert!(ai.voice().is_unset());
        assert!(Config::load_or_create(&paths.config_path).unwrap().voice.is_unset());
    }

    #[test]
    fn start_over_forgets_the_voice_model_only_with_the_saved_connections() {
        let (ai, _d) = settings();
        ai.set_voice(whisper("small")).unwrap();
        ai.start_over(false).unwrap();
        assert!(!ai.voice().is_unset(), "kept when the connections are");
        ai.start_over(true).unwrap();
        assert!(ai.voice().is_unset(), "a connection like the AIs");
    }

    fn reader(voice: &str) -> SpeechConfig {
        SpeechConfig { kind: "kokoro".into(), model: "kokoro-v1.0".into(), voice: voice.into(), ..SpeechConfig::default() }
    }

    #[test]
    fn the_read_aloud_model_is_checked_saved_and_survives_other_settings_writes() {
        let (ai, dir) = settings();
        assert!(ai.speech().is_unset());
        // What can't be used is refused, and nothing is saved.
        assert!(ai.set_speech(SpeechConfig { kind: "server".into(), model: "kokoro".into(), voice: "af_heart".into(), base_url: "https://api.openai.com".into(), ..SpeechConfig::default() }).is_err());
        assert!(ai.speech().is_unset());

        let saved = ai.set_speech(reader(" af_heart ")).unwrap();
        assert_eq!((saved.voice.as_str(), saved.command.as_str(), saved.label.as_str()), ("af_heart", "python", "Kokoro"));
        // Saving a provider, or the voice to dictate with, rewrites config.toml: the speech model must not be lost.
        ai.save(api("ollama", None, true)).unwrap();
        ai.set_voice(whisper("small")).unwrap();
        ai.set_appearance(Appearance::Dark).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert_eq!(cfg.speech, saved);
        assert_eq!(AiSettings::new(&cfg, &paths).speech(), saved, "and it is there after a restart");
        // And the other way round.
        ai.remove_voice().unwrap();
        assert_eq!(ai.speech(), saved);

        ai.remove_speech().unwrap();
        assert!(ai.speech().is_unset());
        assert!(Config::load_or_create(&paths.config_path).unwrap().speech.is_unset());
    }

    #[test]
    fn start_over_forgets_the_read_aloud_model_only_with_the_saved_connections() {
        let (ai, _d) = settings();
        ai.set_speech(reader("af_heart")).unwrap();
        ai.start_over(false).unwrap();
        assert!(!ai.speech().is_unset(), "kept when the connections are");
        ai.start_over(true).unwrap();
        assert!(ai.speech().is_unset(), "a connection like the AIs");
    }

    #[test]
    fn a_hand_edited_read_aloud_model_that_would_not_have_been_accepted_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut cfg = Config::default();
        cfg.speech = SpeechConfig { kind: "server".into(), model: "kokoro".into(), voice: "af_heart".into(), base_url: "https://api.openai.com".into(), ..SpeechConfig::default() };
        assert!(AiSettings::new(&cfg, &paths).speech().is_unset(), "a server off this computer is never used");
    }

    #[test]
    fn a_hand_edited_voice_model_that_would_not_have_been_accepted_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut cfg = Config::default();
        cfg.voice = VoiceConfig { kind: "server".into(), model: "small".into(), base_url: "https://api.openai.com".into(), ..VoiceConfig::default() };
        assert!(AiSettings::new(&cfg, &paths).voice().is_unset(), "a server off this computer is never used");
    }

    #[test]
    fn the_app_name_is_the_default_until_the_user_gives_one_and_is_saved() {
        let (ai, dir) = settings();
        assert_eq!(ai.app_name(), DEFAULT_APP_NAME);
        assert_eq!(ai.custom_app_name(), "");
        assert_eq!(ai.app_name_note(), "", "nothing to tell the AI about the default name");

        assert_eq!(ai.set_app_name("  My   Notes ").unwrap(), "My Notes");
        assert_eq!(ai.app_name(), "My Notes");
        assert_eq!(ai.custom_app_name(), "My Notes");
        assert!(ai.app_name_note().contains("“My Notes”"));

        // Another settings write must not lose it, and a new process reads it back.
        ai.save(api("ollama", None, true)).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert_eq!(cfg.app_name, "My Notes");
        assert_eq!(AiSettings::new(&cfg, &paths).app_name(), "My Notes");

        // A refused name changes nothing; an empty one goes back to the default.
        assert!(ai.set_app_name(&"x".repeat(500)).is_err());
        assert_eq!(ai.app_name(), "My Notes");
        assert_eq!(ai.set_app_name("   ").unwrap(), DEFAULT_APP_NAME);
        assert_eq!(ai.custom_app_name(), "");
    }

    #[test]
    fn reading_notes_is_asked_about_until_the_user_decides_and_the_choice_is_saved() {
        let (ai, dir) = settings();
        assert_eq!(ai.notes_access(), NotesAccess::Ask, "nothing is allowed until the user says so");
        assert_eq!(ai.overview().notes_access, NotesAccess::Ask);

        ai.set_notes_access(NotesAccess::Allow).unwrap();
        assert_eq!(ai.notes_access(), NotesAccess::Allow);
        assert_eq!(ai.overview().notes_access, NotesAccess::Allow);

        // Another settings write must not lose it, and a new process reads it back.
        ai.save(api("ollama", None, true)).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert_eq!(cfg.notes_access, NotesAccess::Allow);
        assert_eq!(AiSettings::new(&cfg, &paths).notes_access(), NotesAccess::Allow);
        assert!(std::fs::read_to_string(&paths.config_path).unwrap().contains("notes_access = \"allow\""));

        ai.set_notes_access(NotesAccess::Deny).unwrap();
        assert_eq!(Config::load_or_create(&paths.config_path).unwrap().notes_access, NotesAccess::Deny);

        // A first launch asks again, with or without forgetting the AI.
        ai.start_over(false).unwrap();
        assert_eq!(ai.notes_access(), NotesAccess::Ask);
        assert_eq!(Config::load_or_create(&paths.config_path).unwrap().notes_access, NotesAccess::Ask);
    }

    #[test]
    fn only_the_three_known_names_set_the_notes_choice_and_anything_else_means_ask() {
        for (name, want) in [("ask", NotesAccess::Ask), ("allow", NotesAccess::Allow), ("deny", NotesAccess::Deny)] {
            assert_eq!(NotesAccess::parse(name), Some(want));
        }
        for bad in ["", "Allow", "yes", "true", "always", "allow "] {
            assert_eq!(NotesAccess::parse(bad), None, "{bad:?}");
        }
        // In a hand-edited file an unknown word is no permission: it means "ask".
        let hand_edited = |value: &str| toml::from_str::<Config>(&format!("notes_access = \"{value}\"")).unwrap().notes_access;
        assert_eq!(hand_edited("allow"), NotesAccess::Allow);
        assert_eq!(hand_edited(" DENY "), NotesAccess::Deny);
        assert_eq!(hand_edited("whatever"), NotesAccess::Ask);
        assert_eq!(toml::from_str::<Config>("").unwrap().notes_access, NotesAccess::Ask);
    }

    #[test]
    fn a_bad_name_in_a_hand_edited_config_falls_back_to_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut cfg = Config::default();
        cfg.app_name = "x".repeat(500);
        assert_eq!(AiSettings::new(&cfg, &paths).app_name(), DEFAULT_APP_NAME);
    }

    #[test]
    fn start_over_returns_to_a_first_launch_and_forgets_the_ai_only_when_asked() {
        let (ai, dir) = settings();
        ai.set_welcome_done(true).unwrap();
        ai.set_appearance(Appearance::Reading).unwrap();
        ai.set_app_name("My Notes").unwrap();
        ai.save(api("ollama", Some("sk-secret-123"), true)).unwrap();

        // Keep the AI: only the first-run state, the look and the name are reset.
        ai.start_over(false).unwrap();
        assert!(!ai.welcome_done());
        assert_eq!(ai.appearance(), Appearance::System);
        assert_eq!(ai.app_name(), DEFAULT_APP_NAME);
        assert!(ai.active().is_some(), "the AI connection stays");

        // Forget the AI too: connection and key are gone, from disk as well.
        ai.start_over(true).unwrap();
        assert!(ai.active().is_none());
        assert!(ai.overview().providers.is_empty());
        let secrets = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
        assert!(!secrets.contains("sk-secret-123"));
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        assert!(!cfg.welcome_done);
        assert_eq!(cfg.app_name, "");
        assert_eq!(cfg.agent.preset, "");
        assert!(cfg.agent.apis.is_empty());
    }

    #[test]
    fn save_activate_and_reload_from_disk() {
        let (ai, dir) = settings();
        ai.save(api("ollama", None, true)).unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!("expected an API provider") };
        assert_eq!(a.base_url, "http://localhost:11434/v1", "trailing slash trimmed");
        assert_eq!(a.model, "qwen3");
        assert_eq!(a.api_key, None);

        // A new process reads the same settings back.
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        let again = AiSettings::new(&cfg, &paths);
        assert_eq!(again.overview().active.as_deref(), Some("ollama"));
    }

    #[test]
    fn panel_choices_are_remembered_per_provider_and_forgotten_with_it() {
        let (ai, dir) = settings();
        assert!(ai.choices("claude").is_empty());
        ai.set_choice("claude", "model", "opus").unwrap();
        ai.set_choice("claude", "effort", "high").unwrap();
        ai.set_choice("claude", "model", "haiku").unwrap(); // a later pick replaces the earlier one
        ai.set_choice("gemini", "model", "pro").unwrap();
        assert_eq!(ai.choices("claude")["model"], "haiku");
        assert_eq!(ai.choices("claude")["effort"], "high");
        assert_eq!(ai.choices("gemini")["model"], "pro", "another AI keeps its own picks");

        // They survive a restart, in config.toml where they can be read.
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        let again = AiSettings::new(&cfg, &paths);
        assert_eq!(again.choices("claude")["model"], "haiku");
        let text = std::fs::read_to_string(&paths.config_path).unwrap();
        assert!(text.contains("[agent.choices.claude]"), "{text}");

        // Removing an AI takes its picks along; starting over with "forget the AI" clears the rest.
        ai.save(api("ollama", None, true)).unwrap();
        ai.set_choice("ollama", "model", "x").unwrap();
        ai.remove("ollama").unwrap();
        assert!(ai.choices("ollama").is_empty());
        ai.start_over(false).unwrap();
        assert_eq!(ai.choices("claude")["model"], "haiku", "keeping the AI keeps what was picked");
        ai.start_over(true).unwrap();
        assert!(ai.choices("claude").is_empty());
        assert!(ai.choices("gemini").is_empty());
    }

    #[test]
    fn an_api_providers_model_can_be_changed_and_is_saved() {
        let (ai, dir) = settings();
        ai.save(api("ollama", None, true)).unwrap();
        ai.set_api_model("ollama", "  llama3  ").unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!("expected an API provider") };
        assert_eq!(a.model, "llama3");
        assert_eq!(a.label, "Ollama", "nothing else about it changes");
        let paths = Paths::at(dir.path());
        let again = AiSettings::new(&Config::load_or_create(&paths.config_path).unwrap(), &paths);
        assert_eq!(again.overview().providers[0].model.as_deref(), Some("llama3"));
        assert!(ai.set_api_model("ollama", "   ").is_err());
        assert!(ai.set_api_model("nope", "x").is_err());
        assert!(ai.set_api_model("claude", "x").is_err(), "a command-line agent has no model setting");
    }

    #[test]
    fn keys_are_stored_apart_from_config_and_never_listed() {
        let (ai, dir) = settings();
        ai.save(api("ollama", Some("sk-secret-123"), true)).unwrap();
        let config = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(!config.contains("sk-secret-123"));
        let secrets = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
        assert!(secrets.contains("sk-secret-123"));
        let overview = serde_json::to_string(&ai.overview()).unwrap();
        assert!(!overview.contains("sk-secret-123"));
        assert!(ai.overview().providers[0].has_key);

        // Saving again without a key keeps the stored one.
        ai.save(api("ollama", None, false)).unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!() };
        assert_eq!(a.api_key.as_deref(), Some("sk-secret-123"));

        // Removing the provider removes its key and deselects it.
        ai.remove("ollama").unwrap();
        assert!(ai.active().is_none());
        let secrets = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
        assert!(!secrets.contains("sk-secret-123"));
    }

    #[test]
    fn env_var_keys_are_resolved_lazily() {
        let (ai, _d) = settings();
        std::env::set_var("MN_TEST_KEY_VAR", " from-env ");
        let mut input = api("openai", None, true);
        input.api_key_env = Some("MN_TEST_KEY_VAR".into());
        ai.save(input).unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!() };
        assert_eq!(a.api_key.as_deref(), Some("from-env"));
        assert_eq!(
            ai.key_for_test(Some("openai"), None, Some("MN_TEST_KEY_VAR")).as_deref(),
            Some("from-env")
        );
        assert_eq!(ai.key_for_test(None, Some(" typed "), None).as_deref(), Some("typed"));
    }

    #[test]
    fn validation_and_cli_agents() {
        let (ai, _d) = settings();
        assert!(ai.save(api("Bad Name", None, false)).is_err());
        let mut no_model = api("x", None, false);
        no_model.model = Some("  ".into());
        assert!(ai.save(no_model).is_err());
        let mut bad_url = api("x", None, false);
        bad_url.base_url = Some("localhost:11434".into());
        assert!(ai.save(bad_url).is_err());
        // An API provider can't shadow a command-line preset.
        assert!(ai.save(api("claude", None, false)).is_err());

        // Picking a built-in CLI agent needs no command.
        ai.save(SaveInput {
            name: "claude".into(),
            kind: "cli".into(),
            label: None,
            base_url: None,
            model: None,
            protocol: None,
            context_length: None,
            api_key: None,
            api_key_env: None,
            command: None,
            args: None,
            activate: true,
        })
        .unwrap();
        assert!(matches!(ai.active(), Some(Active::Cli { .. })));
        assert_eq!(ai.active().unwrap().label(), "Claude Code");
        assert_eq!(ai.overview().providers.len(), 1, "the active built-in agent is listed");
        // Built-ins survive removal (they just become unselected).
        ai.remove("claude").unwrap();
        assert!(ai.active().is_none());
        assert!(ai.set_active("claude").is_ok());
        assert!(ai.set_active("nope").is_err());
    }

    #[test]
    fn ollama_uses_its_native_root_and_a_sane_context_window() {
        let (ai, _d) = settings();
        let mut input = api("ollama", None, true);
        input.protocol = Some("ollama".into());
        input.base_url = Some("http://localhost:11434/v1/".into()); // pasted OpenAI-style URL
        ai.save(input).unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!() };
        assert_eq!(a.protocol, Protocol::Ollama);
        assert_eq!(a.base_url, "http://localhost:11434");
        assert_eq!(a.context_length, DEFAULT_OLLAMA_CONTEXT, "0 in the file means the default");

        let mut custom = api("ollama", None, true);
        custom.protocol = Some("ollama".into());
        custom.context_length = Some(32768);
        ai.save(custom).unwrap();
        let Some(Active::Api(a)) = ai.active() else { panic!() };
        assert_eq!(a.context_length, 32768);

        let mut tiny = api("ollama", None, true);
        tiny.context_length = Some(10);
        assert!(ai.save(tiny).is_err());
        let mut bad = api("x", None, true);
        bad.protocol = Some("soap".into());
        assert!(ai.save(bad).is_err());
    }

    #[test]
    fn a_file_with_a_mistake_in_it_is_never_written_over() {
        for (file, broken) in [
            ("config.toml", "welcome_done = true\n[hotkeys]\nreload = \"F6\n"),
            ("secrets.toml", "[keys]\nollama = \"sk-secret-123\n"),
        ] {
            let (ai, dir) = settings();
            ai.save(api("ollama", Some("sk-secret-123"), true)).unwrap();
            std::fs::write(dir.path().join(file), broken).unwrap();

            let said = format!("{:#}", ai.set_notes_access(NotesAccess::Allow).unwrap_err());
            assert!(said.contains(file) && said.contains("nothing was saved"), "{said}");
            assert!(!said.contains("sk-secret"), "{said}");
            assert_eq!(std::fs::read_to_string(dir.path().join(file)).unwrap(), broken);
            // What could not be saved does not happen either.
            assert_eq!(ai.notes_access(), NotesAccess::Ask, "{file}");
            assert!(ai.start_over(true).is_err());
            assert!(ai.active().is_some(), "{file}: nothing was forgotten");

            // Once the file is gone (or fixed), the same change goes through.
            std::fs::remove_file(dir.path().join(file)).unwrap();
            ai.set_notes_access(NotesAccess::Allow).unwrap();
            assert_eq!(ai.notes_access(), NotesAccess::Allow);
        }
    }

    /// Settings as the app has them when it started on a keys file with a typo, since mended.
    fn started_on_a_typo_and_mended() -> (AiSettings, tempfile::TempDir) {
        let (ai, dir) = settings();
        ai.save(api("ollama", Some("sk-secret-123"), true)).unwrap();
        let paths = Paths::at(dir.path());
        let cfg = Config::load_or_create(&paths.config_path).unwrap();
        let good = std::fs::read_to_string(&paths.secrets_path).unwrap();
        std::fs::write(&paths.secrets_path, good.replace("sk-secret-123\"", "sk-secret-123")).unwrap();
        assert!(secrets_problem(&paths.secrets_path).is_some());
        let ai = AiSettings::new(&cfg, &paths);
        std::fs::write(&paths.secrets_path, good).unwrap();
        (ai, dir)
    }

    #[test]
    fn keys_that_were_never_loaded_are_not_written_over_once_the_file_is_mended() {
        let (ai, dir) = started_on_a_typo_and_mended();
        let secrets = || std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
        ai.set_appearance(Appearance::Dark).unwrap();
        assert!(secrets().contains("sk-secret-123"), "{}", secrets());
        assert!(ai.overview().providers[0].has_key, "and the app uses it from then on");

        // Another AI's key joins it, and a new key for the same AI replaces the old one.
        ai.save(api("other", Some("sk-two"), false)).unwrap();
        ai.save(api("ollama", Some("sk-new"), true)).unwrap();
        assert!(secrets().contains("sk-two") && secrets().contains("sk-new"), "{}", secrets());
        assert!(!secrets().contains("sk-secret-123"));
    }

    #[test]
    fn forgetting_a_key_works_even_if_it_was_never_loaded() {
        for forget in [|ai: &AiSettings| ai.remove("ollama"), |ai: &AiSettings| ai.start_over(true)] {
            let (ai, dir) = started_on_a_typo_and_mended();
            forget(&ai).unwrap();
            let secrets = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
            assert!(!secrets.contains("sk-secret-123"), "{secrets}");
        }
    }

    #[test]
    fn unreadable_keys_are_reported_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        assert_eq!(secrets_problem(&path), None, "no file is fine");
        std::fs::write(&path, "[keys]\nopenai = \"sk-secret-123\n").unwrap();
        let said = secrets_problem(&path).unwrap();
        assert!(said.contains("line 2") && !said.contains("sk-secret"), "{said}");
    }

    #[test]
    fn only_template_key_pages_may_be_opened() {
        assert!(is_allowed_external_url("https://platform.openai.com/api-keys"));
        assert!(!is_allowed_external_url("https://evil.example/"));
        assert!(!is_allowed_external_url(""));
    }
}
