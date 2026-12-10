//! `config.toml`: hotkeys, MCP transport settings and the AI providers.
//!
//! API keys are deliberately not in this file; see `ai::AiSettings`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The app's base look. This is not a theme: the AI restyles the interface on
/// top of it, and a restyled interface may ignore it. It does decide the
/// colours of the bundled pages (setup, command bar), the window frame, and the
/// `data-appearance` attribute the app puts on every page of the UI.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    Light,
    /// A soft grey that continues from the (dark) native menu bar.
    Dark,
    /// Warm paper and a serif face, for long reading.
    Reading,
}

impl Appearance {
    /// Strict: only the four known names.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "reading" => Some(Self::Reading),
            _ => None,
        }
    }
}

/// Lenient: an unknown value in a hand-edited `config.toml` means "system"
/// rather than a start-up failure.
impl<'de> Deserialize<'de> for Appearance {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(Self::parse(name.trim().to_ascii_lowercase().as_str()).unwrap_or_default())
    }
}

/// Whether an AI may read what the user's notes say (the `data_search_notes`, `data_list_notes`
/// and `data_read_note` tools). The text of the notes it looks at goes to that AI, so for an AI
/// that is not on this computer the user is asked first.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NotesAccess {
    /// An AI running on this computer (an Ollama model, say) may; any other AI (a cloud service,
    /// a command-line agent, an external tool) has to be allowed by the user first.
    #[default]
    Ask,
    /// Any AI the user has connected.
    Allow,
    /// No AI.
    Deny,
}

impl NotesAccess {
    /// Strict: only the three known names.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "ask" => Some(Self::Ask),
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// Lenient, and safe: an unknown value in a hand-edited `config.toml` means "ask".
impl<'de> Deserialize<'de> for NotesAccess {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(Self::parse(name.trim().to_ascii_lowercase().as_str()).unwrap_or_default())
    }
}

/// What the app is called until its owner gives it a name of their own.
pub const DEFAULT_APP_NAME: &str = "Malleable Notes";

/// Longest name the user may give the app, in characters.
pub const MAX_APP_NAME_CHARS: usize = 40;

/// Check a name typed by the user: surrounding space is dropped and runs of white space
/// become one space. Returns `""` for "no name of my own" (nothing typed, or the default
/// name itself), and the default is used then. The name ends up in the window title, in
/// menus and in the AI's instructions, so control characters are refused rather than
/// passed on.
pub fn clean_app_name(raw: &str) -> Result<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().any(char::is_control) {
        anyhow::bail!("the name can't contain control characters");
    }
    if name.chars().count() > MAX_APP_NAME_CHARS {
        anyhow::bail!("the name can be at most {MAX_APP_NAME_CHARS} characters long");
    }
    Ok(if name == DEFAULT_APP_NAME { String::new() } else { name })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// True once the welcome / AI setup window was finished or skipped.
    /// (Plain values come first: TOML wants them before tables.)
    pub welcome_done: bool,
    /// The base look, chosen on the third setup step.
    pub appearance: Appearance,
    /// The name the user gave the app on the second setup step. Empty means the
    /// default, [`DEFAULT_APP_NAME`].
    pub app_name: String,
    /// Whether an AI may read the text of the user's notes (`ask`, `allow` or `deny`).
    pub notes_access: NotesAccess,
    /// Show desktop notifications for reminders (see `reminders.rs`). Restart after editing.
    pub notifications: bool,
    pub hotkeys: Hotkeys,
    pub mcp: McpConfig,
    pub agent: AgentConfig,
    /// The speech-to-text model on this computer, if the user has set one up (AI, Local Models).
    /// Nothing is written to the file until they do.
    #[serde(skip_serializing_if = "VoiceConfig::is_unset")]
    pub voice: VoiceConfig,
    /// The text-to-speech model on this computer (read aloud), if the user has set one up (AI, Local
    /// Models). Nothing is written to the file until they do.
    #[serde(skip_serializing_if = "SpeechConfig::is_unset")]
    pub speech: SpeechConfig,
}

/// A speech-to-text model that runs on this computer (Whisper), which the notes interface reaches
/// through `notesApi.transcribe`. Nothing here is secret: it is an address on this computer, or a
/// program and its arguments. Checked and cleaned by `voice::clean` before it is saved.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct VoiceConfig {
    /// How Whisper is reached: `faster-whisper` (the Python package, run by a helper the app
    /// keeps), `server` (an OpenAI-compatible transcription server on this computer) or `command`
    /// (any program that prints the text). Empty while none is set up.
    pub kind: String,
    /// What to call it, for example "faster-whisper".
    pub label: String,
    /// `faster-whisper` and `server`: the model, such as `small`, or a folder holding one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// A language code such as `en`. Empty lets Whisper work the language out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// `faster-whisper`: the Python program that has the package. `command`: the program.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// `command`: its arguments. `{file}` stands for the recording; without it the path is added last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// `server`: its address on this computer, for example `http://127.0.0.1:8000`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
}

impl VoiceConfig {
    /// No speech-to-text model has been set up.
    pub fn is_unset(&self) -> bool {
        self.kind.is_empty()
    }
}

/// A text-to-speech model that runs on this computer, which the notes interface reaches through
/// `notesApi.speak`. Nothing here is secret: a voice's name, an address on this computer, or a program
/// and its arguments. Checked and cleaned by `speech::clean` before it is saved.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct SpeechConfig {
    /// How the voice is reached: `kokoro` (the kokoro-onnx package, run by a helper the app keeps),
    /// `server` (an OpenAI-compatible speech server on this computer) or `command` (any program that
    /// makes a WAV file). Empty while none is set up.
    pub kind: String,
    /// What to call it, for example "Kokoro".
    pub label: String,
    /// `kokoro`: the model file, such as `kokoro-v1.0`. `server`: the model name the server knows.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// The voice the user chose, such as `af_heart`. A `command` has none: the program says it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub voice: String,
    /// `kokoro`: the Python program that has the package. `command`: the program.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// `command`: its arguments. `{file}` is the text as a file, `{output}` where the WAV file goes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// `server`: its address on this computer, for example `http://127.0.0.1:8880`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
}

impl SpeechConfig {
    /// No text-to-speech model has been set up.
    pub fn is_unset(&self) -> bool {
        self.kind.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    /// Revert the last UI change (app-scoped, not OS-global).
    pub revert: String,
    /// Toggle the AI command bar.
    pub command_bar: String,
    /// Reload the UI.
    pub reload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Serve MCP over Streamable HTTP on 127.0.0.1 (bearer-token protected).
    pub http_enabled: bool,
    pub http_port: u16,
    /// Let `data_inspect_shape` list short, low-cardinality meta string values
    /// (such as Kanban statuses). Set to false to only report types.
    pub share_enum_values: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    /// The provider the Ctrl+K command bar uses: a key of `presets` (a
    /// command-line agent) or of `apis` (an HTTP chat API). Empty until the
    /// user has picked one in the setup window.
    pub preset: String,
    /// Approve calls to this app's own MCP tools without asking: the tools that change the
    /// interface (sandboxed and snapshotted, so every change can be undone) and the ones that
    /// read notes (which `notes_access` decides, not this). Other tool calls always ask.
    pub auto_approve_app_tools: bool,
    /// Command-line agents that speak the Agent Client Protocol.
    pub presets: BTreeMap<String, AgentPreset>,
    /// OpenAI-compatible chat APIs: Ollama, LM Studio, OpenAI, OpenRouter, …
    pub apis: BTreeMap<String, ApiProvider>,
    /// What the user picked in the AI panel for each provider (a key of `presets`
    /// or `apis`): option id, such as `model` or `effort`, to the chosen value.
    /// Applied again each time that AI starts. Written by the app, not by hand.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub choices: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentPreset {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Which wire format an API provider speaks.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// OpenAI `chat/completions` with tool calling (almost every service).
    #[default]
    Openai,
    /// Ollama's native `/api/chat`. Unlike its OpenAI-compatible endpoint it
    /// lets us set the context window, which defaults to a very small value.
    Ollama,
}

impl Protocol {
    pub fn is_default(&self) -> bool {
        *self == Protocol::Openai
    }
}

/// Context window requested from Ollama when none is configured. The app's
/// tool definitions plus a file read don't fit in Ollama's usual 4k default.
pub const DEFAULT_OLLAMA_CONTEXT: u32 = 16384;

/// An HTTP chat service. The key itself lives in `secrets.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ApiProvider {
    /// Display name, for example "Ollama".
    pub label: String,
    /// For example `https://api.openai.com/v1`, or `http://localhost:11434`
    /// for Ollama's native protocol.
    pub base_url: String,
    pub model: String,
    #[serde(skip_serializing_if = "Protocol::is_default")]
    pub protocol: Protocol,
    /// Context window in tokens to ask Ollama for; 0 means the default.
    #[serde(skip_serializing_if = "is_zero")]
    pub context_length: u32,
    /// Read the key from this environment variable instead of `secrets.toml`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Names of the built-in command-line agent presets.
pub const BUILTIN_PRESETS: &[&str] = &["claude", "gemini", "codex"];

/// Provider names become TOML keys and secret keys: keep them boring.
pub fn valid_provider_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Default for Config {
    fn default() -> Self {
        Self {
            welcome_done: false,
            appearance: Appearance::default(),
            app_name: String::new(),
            notes_access: NotesAccess::default(),
            notifications: true,
            hotkeys: Hotkeys::default(),
            mcp: McpConfig::default(),
            agent: AgentConfig::default(),
            voice: VoiceConfig::default(),
            speech: SpeechConfig::default(),
        }
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            revert: "CmdOrCtrl+Shift+Z".into(),
            command_bar: "CmdOrCtrl+K".into(),
            reload: "F5".into(),
        }
    }
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            http_enabled: true,
            http_port: 39217,
            share_enum_values: true,
        }
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        let preset = |command: &str, args: &[&str]| AgentPreset {
            command: command.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            env: BTreeMap::new(),
        };
        let mut presets = BTreeMap::new();
        presets.insert(
            "claude".into(),
            preset("npx", &["-y", "@agentclientprotocol/claude-agent-acp"]),
        );
        presets.insert("gemini".into(), preset("gemini", &["--experimental-acp"]));
        presets.insert(
            "codex".into(),
            preset("npx", &["-y", "@agentclientprotocol/codex-acp"]),
        );
        Self {
            // Nothing is connected until the user chooses (onboarding).
            preset: String::new(),
            auto_approve_app_tools: true,
            presets,
            apis: BTreeMap::new(),
            choices: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Load `config.toml`, writing the defaults first if it doesn't exist.
    /// Presets missing from the file are filled in from the defaults.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if !path.exists() {
            let cfg = Config::default();
            std::fs::write(path, cfg.to_toml()?)
                .with_context(|| format!("writing {}", path.display()))?;
            return Ok(cfg);
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        for (name, preset) in AgentConfig::default().presets {
            cfg.agent.presets.entry(name).or_insert(preset);
        }
        Ok(cfg)
    }

    /// Load the settings at startup. A mistake in the file must not keep the app from opening
    /// (someone who started it from an icon would see nothing at all), so the file is set aside
    /// under another name, the app starts with default settings, and the sentence returned says so.
    pub fn load_or_recover(path: &Path) -> Result<(Self, Option<String>)> {
        let failed = match Self::load_or_create(path) {
            Ok(cfg) => return Ok((cfg, None)),
            Err(e) => e,
        };
        // Only a file that is there and can't be understood is set aside. Anything else (no
        // permission to read it, say) is still an error: there is nothing to start over from.
        let Ok(bytes) = std::fs::read(path) else { return Err(failed) };
        let wrong = match std::str::from_utf8(&bytes) {
            Ok(text) => match toml::from_str::<Config>(text) {
                Ok(_) => return Err(failed),
                Err(e) => format!("has a mistake in it{}", at_line(text, &e)),
            },
            Err(_) => "is not saved as UTF-8 text".to_string(),
        };
        let kept = format!("config-broken-{}.toml", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        std::fs::copy(path, path.with_file_name(&kept)).with_context(|| format!("keeping a copy of {}", path.display()))?;
        // Not a first launch: the welcome flow would only be in the way.
        let mut cfg = Config { welcome_done: true, ..Config::default() };
        keep_restrictions(&mut cfg, &String::from_utf8_lossy(&bytes));
        std::fs::write(path, cfg.to_toml()?).with_context(|| format!("writing {}", path.display()))?;
        let told = format!(
            "config.toml {wrong}, so the app started with its default settings. Your file was kept as {kept} in the \
             data folder. To get your settings back, quit the app, fix the mistake in that copy and rename it to \
             config.toml. Your notes are not affected."
        );
        Ok((cfg, Some(told)))
    }

    pub fn to_toml(&self) -> Result<String> {
        let body = toml::to_string_pretty(self)?;
        Ok(format!(
            "# Malleable Notes configuration. Restart the app after editing hotkeys or [mcp].\n\
             # The AI settings ([agent]) are managed from the AI → Set Up AI menu; API keys live in secrets.toml.\n\n{body}"
        ))
    }

    pub fn active_preset(&self) -> Option<(&str, &AgentPreset)> {
        self.agent
            .presets
            .get_key_value(self.agent.preset.as_str())
            .map(|(k, v)| (k.as_str(), v))
    }
}

/// Where a file stops making sense, as " (line 12)". Nothing from the file is quoted: one of the
/// files read this way holds API keys.
fn at_line(text: &str, error: &toml::de::Error) -> String {
    error.span().map_or_else(String::new, |span| {
        let before = &text.as_bytes()[..span.start.min(text.len())];
        format!(" (line {})", before.iter().filter(|b| **b == b'\n').count() + 1)
    })
}

/// Read a file the user may have edited by hand. `None` if there is no such file; an error names
/// the file and, for a mistake in it, the line.
pub fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => anyhow::bail!("{name} could not be read: {e}"),
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| anyhow::anyhow!("{name} has a mistake in it{}", at_line(&text, &e)))
}

/// Carry over, from a file that can't be read as a whole, the choices that allow less than the
/// defaults do, so that a typo elsewhere in the file never lets more happen than before.
fn keep_restrictions(cfg: &mut Config, text: &str) {
    for line in text.lines() {
        let Some((key, value)) = line.split('#').next().unwrap_or_default().split_once('=') else { continue };
        let value = value.trim().trim_matches(['"', '\'']).trim().to_ascii_lowercase();
        match (key.trim(), value.as_str()) {
            ("notes_access", "deny") => cfg.notes_access = NotesAccess::Deny,
            ("auto_approve_app_tools", "false") => cfg.agent.auto_approve_app_tools = false,
            ("http_enabled", "false") => cfg.mcp.http_enabled = false,
            ("notifications", "false") => cfg.notifications = false,
            _ => {}
        }
    }
}

/// Read the MCP token (both transports ask for it), creating a random one on first use.
/// It is written so that only the user can read it, and a file from an older version that
/// others could read is tightened when it is read.
pub fn load_or_create_token(path: &Path) -> Result<String> {
    if let Ok(t) = std::fs::read_to_string(path) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            make_private(path);
            return Ok(t);
        }
    }
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    write_private(path, &token)?;
    Ok(token)
}

/// Write a file that only its owner may read: the MCP token, the API keys. On Unix it is
/// mode 0600 from the moment it exists (written to a temporary file made with that mode,
/// then moved into place, so there is never a moment when others could read it, and a
/// crash never leaves half a file). On Windows a file takes its folder's permissions; the
/// app's home is in the user's profile by default, which other users can't open.
pub fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    // A leftover from a crash may have been made with other permissions.
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .with_context(|| format!("writing {}", tmp.display()))?;
    drop(file);
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// Take away everyone else's access to an existing file (Unix; see [`write_private`] for Windows).
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.permissions().mode() & 0o077 != 0 {
                if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
                    tracing::warn!("could not make {} private: {e}", path.display());
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_made_once_and_kept_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-token");
        let first = load_or_create_token(&path).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(load_or_create_token(&path).unwrap(), first, "the same token on every start");
        assert!(!dir.path().join("mcp-token.tmp").exists(), "no temporary file left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            // A token file from an older version, readable by others, is tightened.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(load_or_create_token(&path).unwrap(), first);
            assert_eq!(mode(&path), 0o600);
        }
    }

    #[test]
    fn a_private_write_replaces_the_file_and_survives_a_leftover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        std::fs::write(dir.path().join("secrets.tmp"), "half a file from a crash").unwrap();
        write_private(&path, "a = 1").unwrap();
        write_private(&path, "a = 2").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 2");
        assert!(!dir.path().join("secrets.tmp").exists());
    }

    #[test]
    fn round_trips_and_fills_presets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg = Config::load_or_create(&path).unwrap();
        // A fresh install has no AI selected and has not seen the welcome flow.
        assert_eq!(cfg.agent.preset, "");
        assert!(!cfg.welcome_done);
        // Remove a preset from the file; loading restores it.
        let text = std::fs::read_to_string(&path).unwrap();
        let mut parsed: Config = toml::from_str(&text).unwrap();
        parsed.agent.presets.remove("codex");
        parsed.mcp.http_port = 4000;
        std::fs::write(&path, parsed.to_toml().unwrap()).unwrap();
        let again = Config::load_or_create(&path).unwrap();
        assert!(again.agent.presets.contains_key("codex"));
        assert_eq!(again.mcp.http_port, 4000);
    }

    #[test]
    fn api_providers_round_trip_and_old_files_still_load() {
        let mut cfg = Config::default();
        cfg.welcome_done = true;
        cfg.agent.preset = "ollama".into();
        cfg.agent.apis.insert(
            "ollama".into(),
            ApiProvider {
                label: "Ollama".into(),
                base_url: "http://localhost:11434".into(),
                model: "qwen3".into(),
                protocol: Protocol::Ollama,
                context_length: 0,
                api_key_env: None,
            },
        );
        let text = cfg.to_toml().unwrap();
        assert!(!text.contains("api_key"), "no key material in config.toml:\n{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert!(back.welcome_done);
        assert_eq!(back.agent.apis["ollama"], cfg.agent.apis["ollama"]);

        // A config.toml written before providers existed has no `apis` table.
        let old = "[agent]\npreset = \"claude\"\n";
        let parsed: Config = toml::from_str(old).unwrap();
        assert_eq!(parsed.agent.preset, "claude");
        assert!(parsed.agent.apis.is_empty());
        assert!(parsed.agent.choices.is_empty(), "files written before the panel's pickers still load");
        assert!(!parsed.welcome_done);
    }

    #[test]
    fn the_voice_model_stays_out_of_the_file_until_there_is_one_and_round_trips() {
        let none = Config::default().to_toml().unwrap();
        assert!(!none.contains("voice"), "nothing about voice until one is set up:\n{none}");
        // An older file has no [voice] at all.
        assert!(toml::from_str::<Config>("[agent]\npreset = \"claude\"\n").unwrap().voice.is_unset());

        let mut cfg = Config::default();
        cfg.voice = VoiceConfig { kind: "command".into(), label: "whisper-cli".into(), command: "whisper-cli".into(), args: vec!["-f".into(), "{file}".into()], ..VoiceConfig::default() };
        let text = cfg.to_toml().unwrap();
        assert!(text.contains("[voice]") && !text.contains("base_url") && !text.contains("language"), "only what is set is written:\n{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.voice, cfg.voice);
    }

    #[test]
    fn the_read_aloud_model_stays_out_of_the_file_until_there_is_one_and_round_trips() {
        let none = Config::default().to_toml().unwrap();
        assert!(!none.contains("speech"), "nothing about speech until one is set up:\n{none}");
        // An older file has no [speech] at all.
        assert!(toml::from_str::<Config>("[agent]\npreset = \"claude\"\n").unwrap().speech.is_unset());

        let mut cfg = Config::default();
        cfg.speech = SpeechConfig { kind: "kokoro".into(), label: "Kokoro".into(), model: "kokoro-v1.0".into(), voice: "af_heart".into(), command: "python".into(), ..SpeechConfig::default() };
        let text = cfg.to_toml().unwrap();
        let written = text.split("[speech]").nth(1).unwrap_or_default();
        assert!(written.contains("voice = \"af_heart\"") && !written.contains("base_url") && !written.contains("args"), "only what is set is written:\n{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.speech, cfg.speech);
    }

    #[test]
    fn panel_choices_round_trip_and_stay_out_of_the_file_when_empty() {
        let mut cfg = Config::default();
        assert!(!cfg.to_toml().unwrap().contains("choices"));
        cfg.agent
            .choices
            .entry("claude".into())
            .or_default()
            .extend([("model".to_string(), "opus".to_string()), ("effort".to_string(), "high".to_string())]);
        let text = cfg.to_toml().unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.agent.choices["claude"]["model"], "opus");
        assert_eq!(back.agent.choices["claude"]["effort"], "high");
    }

    #[test]
    fn appearance_defaults_to_system_and_tolerates_typos() {
        assert_eq!(Config::default().appearance, Appearance::System);
        for (text, want) in [
            ("appearance = \"dark\"", Appearance::Dark),
            ("appearance = \"reading\"", Appearance::Reading),
            ("appearance = \"light\"", Appearance::Light),
            // A hand-edited typo must not stop the app from starting.
            ("appearance = \"drak\"", Appearance::System),
            ("", Appearance::System),
        ] {
            let cfg: Config = toml::from_str(text).unwrap();
            assert_eq!(cfg.appearance, want, "{text}");
        }
        let mut cfg = Config::default();
        cfg.appearance = Appearance::Reading;
        let back: Config = toml::from_str(&cfg.to_toml().unwrap()).unwrap();
        assert_eq!(back.appearance, Appearance::Reading);
    }

    #[test]
    fn app_names_are_tidied_and_checked() {
        assert_eq!(clean_app_name("  My   Notes \n").unwrap(), "My Notes");
        assert_eq!(clean_app_name("").unwrap(), "", "empty means the default");
        assert_eq!(clean_app_name("   ").unwrap(), "");
        assert_eq!(clean_app_name(" Malleable  Notes ").unwrap(), "", "typing the default name is not a custom name");
        assert_eq!(clean_app_name("Notizen für Zoë").unwrap(), "Notizen für Zoë");
        assert!(clean_app_name("a\u{7}b").is_err(), "control characters are refused");
        assert!(clean_app_name(&"x".repeat(MAX_APP_NAME_CHARS)).is_ok());
        assert!(clean_app_name(&"x".repeat(MAX_APP_NAME_CHARS + 1)).is_err());
        // The limit counts characters, not bytes.
        assert!(clean_app_name(&"é".repeat(MAX_APP_NAME_CHARS)).is_ok());
    }

    #[test]
    fn the_app_name_defaults_to_empty_and_old_files_still_load() {
        assert_eq!(Config::default().app_name, "");
        let old: Config = toml::from_str("welcome_done = true\n").unwrap();
        assert_eq!(old.app_name, "");
        let mut cfg = Config::default();
        cfg.app_name = "My Notes".into();
        let back: Config = toml::from_str(&cfg.to_toml().unwrap()).unwrap();
        assert_eq!(back.app_name, "My Notes");
    }

    #[test]
    fn provider_names_are_restricted() {
        for ok in ["ollama", "openai-2", "my_server", "0x"] {
            assert!(valid_provider_name(ok), "{ok}");
        }
        for bad in ["", "Ollama", "-x", "a b", "a.b", "../x", &"a".repeat(33)] {
            assert!(!valid_provider_name(bad), "{bad}");
        }
    }

    /// The names of the copies set aside in `dir`.
    fn set_aside(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("config-broken-"))
            .collect()
    }

    #[test]
    fn a_mistake_in_the_file_does_not_stop_the_app() {
        for (broken, line) in [
            ("welcome_done = true\napp_name = \"unclosed\n", " (line 2)"),
            ("[mcp]\nhttp_port = \"many\"\n", " (line 2)"),
            ("[hotkeys\n", " (line 1)"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            std::fs::write(&path, broken).unwrap();
            let (cfg, told) = Config::load_or_recover(&path).unwrap();
            let told = told.expect("the user is told");
            assert!(told.contains(line), "{told}");
            assert!(cfg.welcome_done, "not a first launch");
            assert_eq!(cfg.mcp.http_port, Config::default().mcp.http_port);
            // Their file is kept as it was, and named in the message.
            let kept = set_aside(dir.path());
            assert_eq!(kept.len(), 1);
            assert!(told.contains(&kept[0]), "{told}");
            assert_eq!(std::fs::read_to_string(dir.path().join(&kept[0])).unwrap(), broken);
            // The next start is an ordinary one.
            assert!(Config::load_or_recover(&path).unwrap().1.is_none());
        }
    }

    #[test]
    fn a_mistake_in_the_file_never_allows_more_than_before() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let broken = "notes_access = deny # forgot the quotes\nnotifications = false\n\
                      [mcp]\nhttp_enabled = false\n[agent]\nauto_approve_app_tools = false\n";
        std::fs::write(&path, broken).unwrap();
        let (cfg, told) = Config::load_or_recover(&path).unwrap();
        assert!(told.is_some());
        assert_eq!(cfg.notes_access, NotesAccess::Deny);
        assert!(!cfg.notifications && !cfg.mcp.http_enabled && !cfg.agent.auto_approve_app_tools);
        // And it is what was written, not only what is in memory.
        let again = Config::load_or_create(&path).unwrap();
        assert_eq!(again.notes_access, NotesAccess::Deny);
        assert!(!again.mcp.http_enabled);
    }

    #[test]
    fn a_file_that_is_not_utf8_is_set_aside_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, [0xff, 0xfe, b'a', 0]).unwrap();
        let told = Config::load_or_recover(&path).unwrap().1.unwrap();
        assert!(told.contains("UTF-8"), "{told}");
        assert_eq!(set_aside(dir.path()).len(), 1);
    }

    #[test]
    fn a_good_or_missing_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (cfg, told) = Config::load_or_recover(&path).unwrap();
        assert!(told.is_none() && !cfg.welcome_done, "a first launch");
        // As Notepad may save it, with a byte order mark.
        std::fs::write(&path, "\u{feff}welcome_done = true\napp_name = \"Mine\"\n").unwrap();
        let (cfg, told) = Config::load_or_recover(&path).unwrap();
        assert!(told.is_none(), "{told:?}");
        assert_eq!(cfg.app_name, "Mine");
        assert!(set_aside(dir.path()).is_empty());
    }

    #[test]
    fn a_mistake_is_pointed_at_without_quoting_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        assert!(read_toml::<Config>(&path).unwrap().is_none());
        std::fs::write(&path, "[keys]\nopenai = \"sk-secret-123\n").unwrap();
        let said = format!("{:#}", read_toml::<Config>(&path).unwrap_err());
        assert!(said.contains("secrets.toml") && said.contains("line 2"), "{said}");
        assert!(!said.contains("sk-secret"), "{said}");
    }

    #[test]
    fn token_is_stable() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tok");
        let a = load_or_create_token(&p).unwrap();
        let b = load_or_create_token(&p).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
    }
}
