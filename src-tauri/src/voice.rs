//! A speech-to-text model on this computer (Whisper), for the notes interface to use.
//!
//! The user sets one up under AI, Local Models. The interface then reaches it through
//! `notesApi.transcribe(wav)`, which hands a recording to the core and gets the text back (see
//! `commands::voice_transcribe`). Only the setup page can say *which* model: the interface never
//! names a program or an address, so it cannot make the app run something or contact a server.
//!
//! Three ways to reach Whisper, because people run it three ways:
//!  * `faster-whisper`: the Python package. A small helper the app keeps in `<home>/voice/` loads
//!    the model and prints the text. Nothing is downloaded from there: a model is fetched once, by
//!    hand, as the screen says.
//!  * `server`: an OpenAI-compatible transcription server on this computer
//!    (`POST /v1/audio/transcriptions`), such as speaches, faster-whisper-server or LocalAI.
//!  * `command`: any program that takes the recording's path and prints the text, whisper.cpp's
//!    `whisper-cli` for one.
//!
//! The recording is the user's voice, so nothing here leaves the computer: a server has to be on a
//! loopback address, and a program runs with the same permissions as the app.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::acp::process::resolve_command;
use crate::ai::probe::{describe_send_error, http_client, is_local};
use crate::config::VoiceConfig;

/// The ways to reach Whisper.
pub const KINDS: &[&str] = &["faster-whisper", "server", "command"];

/// What `notesApi.transcribe` says while nothing is set up, for the AI-written page to pass on.
pub const NOT_SET_UP: &str = "No speech-to-text model is set up. The user can add one under AI, Local Models.";

/// The most one recording may hold: about 13 minutes of 16 kHz, 16-bit, mono sound.
pub const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;

/// How long a model may take. A long recording on a processor with no graphics card is slow.
const TIME_LIMIT: Duration = Duration::from_secs(300);
/// More than this is not a transcript, so a program that prints it is cut short.
const MAX_TEXT_CHARS: usize = 200_000;

const HELPER: &str = include_str!("faster_whisper_helper.py");
const HELPER_NAME: &str = "faster_whisper_helper.py";
/// The helper's exit status for a model that is not on this computer.
const EXIT_NO_MODEL: i32 = 2;

// ---------------------------------------------------------------- settings

/// Check what the setup page sent and tidy it: what can't be used is refused, what is spare is
/// dropped. An empty kind is "none" (the way to turn it off in a hand-edited `config.toml`).
pub fn clean(raw: VoiceConfig) -> Result<VoiceConfig> {
    let kind = raw.kind.trim().to_string();
    if kind.is_empty() {
        return Ok(VoiceConfig::default());
    }
    if !KINDS.contains(&kind.as_str()) {
        bail!("{kind:?} is not a kind of voice model the app knows");
    }
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = |what: &str, s: &str| -> Result<String> {
        let s = s.trim();
        if s.chars().any(char::is_control) {
            bail!("the {what} can't contain control characters");
        }
        Ok(s.to_string())
    };
    let language = raw.language.trim().to_ascii_lowercase();
    if !(language.is_empty() || (matches!(language.len(), 2 | 3) && language.chars().all(|c| c.is_ascii_lowercase()))) {
        bail!("a language is a short code such as en or af. Leave it empty to let Whisper work it out");
    }
    let mut out = VoiceConfig { kind: kind.clone(), language, ..VoiceConfig::default() };
    let default_label = match kind.as_str() {
        "faster-whisper" => {
            out.model = plain("model", &raw.model)?;
            if out.model.is_empty() {
                bail!("choose a model first");
            }
            out.command = plain("program", &raw.command)?;
            if out.command.is_empty() {
                out.command = "python".into();
            }
            "faster-whisper".to_string()
        }
        "server" => {
            out.model = plain("model", &raw.model)?;
            if out.model.is_empty() {
                bail!("enter the model name the server knows");
            }
            out.base_url = clean_server_address(&raw.base_url)?;
            "Whisper server".to_string()
        }
        _ => {
            out.command = plain("program", &raw.command)?;
            if out.command.is_empty() {
                bail!("enter the program that turns a recording into text");
            }
            out.args = raw.args.iter().map(|a| plain("arguments", a)).collect::<Result<_>>()?;
            Path::new(&out.command).file_stem().map_or_else(|| "Voice program".to_string(), |s| s.to_string_lossy().into_owned())
        }
    };
    let label = one_line(&plain("name", &raw.label)?);
    out.label = if label.is_empty() { default_label } else { label.chars().take(60).collect() };
    Ok(out)
}

/// The address of a server, down to its root: no path, no `/v1`, no trailing slash. It has to be on
/// this computer, because the recording is what the user said.
fn clean_server_address(raw: &str) -> Result<String> {
    server_root(raw, "what you say stays here")
}

/// The root of a speech server's address (also used by `speech.rs`). `why` finishes the sentence that
/// says why it has to be on this computer ("what you say stays here").
pub(crate) fn server_root(raw: &str, why: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let root = trimmed
        .strip_suffix("/v1/audio/transcriptions")
        .or_else(|| trimmed.strip_suffix("/v1/audio/speech"))
        .or_else(|| trimmed.strip_suffix("/v1"))
        .unwrap_or(trimmed);
    let url = reqwest::Url::parse(root).map_err(|_| anyhow!("enter the server's address, for example http://127.0.0.1:8000"))?;
    if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
        bail!("the server's address has to start with http:// or https://");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("leave the user name and password out of the address");
    }
    if !is_local(root) {
        bail!("a voice model has to be on this computer (an address like http://127.0.0.1:8000), so that {why}");
    }
    Ok(root.to_string())
}

/// What an interface may learn of the model: that there is one, and what to call it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct VoiceStatus {
    pub label: String,
}

pub fn status(cfg: &VoiceConfig) -> Option<VoiceStatus> {
    if cfg.is_unset() {
        return None;
    }
    let label = if cfg.model.is_empty() || cfg.kind == "command" { cfg.label.clone() } else { format!("{} · {}", cfg.label, cfg.model) };
    Some(VoiceStatus { label })
}

// ---------------------------------------------------------------- recordings

/// A recording has to be a WAV file: every Whisper reads one, and a page can make one (`notesApi`
/// is told how in the guidelines). The format inside it is the page's business; 16 kHz, mono,
/// 16-bit is what Whisper works in.
pub fn check_wav(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        bail!("there is no recording");
    }
    if bytes.len() > MAX_AUDIO_BYTES {
        bail!("the recording is over {} MB, about 13 minutes", MAX_AUDIO_BYTES / (1024 * 1024));
    }
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("the recording has to be a WAV file (16 kHz, mono, 16-bit samples)");
    }
    Ok(())
}

/// A WAV file of silence: 16 kHz, mono, 16-bit. What the test listens to.
pub fn silence_wav(seconds: u32) -> Vec<u8> {
    let rate = 16_000u32;
    let data = rate * seconds * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes()); // the size of the format part
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(1u16.to_le_bytes()); // mono
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes()); // bytes a second
    wav.extend(2u16.to_le_bytes()); // bytes a sample
    wav.extend(16u16.to_le_bytes()); // bits a sample
    wav.extend(b"data");
    wav.extend(data.to_le_bytes());
    wav.resize(44 + data as usize, 0);
    wav
}

/// One recording at a time: a model can take every processor core, and the page that asks is not
/// trusted to take turns.
fn one_at_a_time() -> Result<SemaphorePermit<'static>> {
    static TURN: OnceLock<Semaphore> = OnceLock::new();
    take_turn(TURN.get_or_init(|| Semaphore::new(1)))
}

fn take_turn(turn: &Semaphore) -> Result<SemaphorePermit<'_>> {
    turn.try_acquire().map_err(|_| anyhow!("another recording is still being turned into text. Wait for it to finish"))
}

// ---------------------------------------------------------------- doing it

/// Turn a recording into text with the model the user set up. An empty answer means it heard no
/// words.
pub async fn transcribe(cfg: &VoiceConfig, home: &Path, wav: &[u8]) -> Result<String> {
    if cfg.is_unset() {
        bail!(NOT_SET_UP);
    }
    check_wav(wav)?;
    let _turn = one_at_a_time()?;
    work(cfg, home, wav).await
}

/// The part of [`transcribe`] after it has its turn.
async fn work(cfg: &VoiceConfig, home: &Path, wav: &[u8]) -> Result<String> {
    if cfg.kind == "server" {
        return ask_server(cfg, wav).await;
    }
    let dir = work_dir(home)?;
    let recording = Scratch::write(&dir, "wav", wav)?;
    let (program, args) = command_line(cfg, &dir, &recording.path)?;
    run(cfg, &program, &args, &dir).await
}

/// The folder the helpers, recordings and speech go in: in the data folder, never in the interface's.
/// `speech.rs` uses it too.
pub(crate) fn voice_dir(home: &Path) -> Result<PathBuf> {
    let dir = home.join("voice");
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).with_context(|| format!("making {}", tmp.display()))?;
    // A recording is deleted when it has been read; this is for the one a crash left behind.
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for entry in entries.flatten() {
            let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600));
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(dir)
}

/// [`voice_dir`], with the Whisper helper in it.
fn work_dir(home: &Path) -> Result<PathBuf> {
    let dir = voice_dir(home)?;
    let helper = dir.join(HELPER_NAME);
    if std::fs::read_to_string(&helper).ok().as_deref() != Some(HELPER) {
        std::fs::write(&helper, HELPER).with_context(|| format!("writing {}", helper.display()))?;
    }
    Ok(dir)
}

/// A file in the scratch folder (a recording for a program to read, the speech it made), gone when
/// this is dropped.
pub(crate) struct Scratch {
    pub path: PathBuf,
}

impl Scratch {
    /// A name for a file the program is to make; nothing is written.
    pub(crate) fn named(dir: &Path, extension: &str) -> Self {
        Self { path: dir.join("tmp").join(format!("{}.{extension}", uuid::Uuid::new_v4().simple())) }
    }

    pub(crate) fn write(dir: &Path, extension: &str, bytes: &[u8]) -> Result<Self> {
        let me = Self::named(dir, extension);
        std::fs::write(&me.path, bytes).with_context(|| format!("writing {}", me.path.display()))?;
        Ok(me)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The program and its arguments for `cfg`, with `file` standing for the recording.
fn command_line(cfg: &VoiceConfig, dir: &Path, file: &Path) -> Result<(PathBuf, Vec<String>)> {
    let file = file.to_string_lossy().into_owned();
    if cfg.kind == "faster-whisper" {
        let mut args = vec![dir.join(HELPER_NAME).to_string_lossy().into_owned(), "transcribe".into(), "--model".into(), cfg.model.clone()];
        if !cfg.language.is_empty() {
            args.extend(["--language".into(), cfg.language.clone()]);
        }
        args.push(file);
        return Ok((resolve_command(&cfg.command), args));
    }
    let mut args: Vec<String> = cfg.args.iter().map(|a| a.replace("{file}", &file)).collect();
    if !cfg.args.iter().any(|a| a.contains("{file}")) {
        args.push(file);
    }
    Ok((resolve_command(&cfg.command), args))
}

/// A program to run for `speech.rs` or here, and what it is given.
pub(crate) struct Job<'a> {
    /// The program as the user wrote it, for the sentence that says it could not be started.
    pub shown: &'a str,
    /// What to call the model, for the sentence that says it took too long.
    pub label: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    pub dir: &'a Path,
    /// What the program reads from its standard input, if anything.
    pub input: Option<Vec<u8>>,
    /// Keep a Hugging Face package from fetching anything.
    pub offline: bool,
    pub limit: Duration,
}

/// Run the program without a console window, give it its input and collect what it says. A program
/// that takes longer than the limit is ended.
pub(crate) async fn capture(job: Job<'_>) -> Result<std::process::Output> {
    let mut cmd = Command::new(job.program);
    cmd.args(job.args)
        .current_dir(job.dir)
        .stdin(if job.input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        // Python's standard output is the system's code page unless told otherwise.
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1");
    if job.offline {
        // Whatever the package would like to fetch, it is not to do it behind the user's back.
        cmd.env("HF_HUB_OFFLINE", "1");
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        // Windows would look for a program in the folder it runs in before PATH.
        cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
    }
    let mut child = cmd.spawn().map_err(|e| anyhow!("couldn't start {}: {e}. Is it installed, and on the PATH?", job.shown))?;
    if let (Some(input), Some(mut stdin)) = (job.input, child.stdin.take()) {
        // On a task of its own, so a program that answers before it has read everything can't hold us up.
        // Dropping the pipe at the end tells it there is no more.
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&input).await;
        });
    }
    // Dropping the child (on the time limit) ends it: `kill_on_drop`.
    tokio::time::timeout(job.limit, child.wait_with_output())
        .await
        .map_err(|_| anyhow!("{} took more than {} minutes, so it was stopped", job.label, (job.limit.as_secs() / 60).max(1)))?
        .with_context(|| format!("waiting for {}", job.shown))
}

/// What a program that failed said, as a sentence: the last line of its error output is usually the
/// one that says why.
pub(crate) fn stopped(label: &str, done: &std::process::Output) -> anyhow::Error {
    let said = String::from_utf8_lossy(&done.stderr);
    let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it gave no reason");
    anyhow!("{} stopped with {}: {}", label, done.status.code().map_or_else(|| "an error".to_string(), |c| format!("code {c}")), why.chars().take(300).collect::<String>())
}

/// Run the program and take what it prints as the text.
async fn run(cfg: &VoiceConfig, program: &Path, args: &[String], dir: &Path) -> Result<String> {
    let job = Job { shown: &cfg.command, label: &cfg.label, program, args, dir, input: None, offline: cfg.kind == "faster-whisper", limit: TIME_LIMIT };
    let done = capture(job).await?;
    if done.status.success() {
        let text = String::from_utf8_lossy(&done.stdout);
        return Ok(text.trim().chars().take(MAX_TEXT_CHARS).collect());
    }
    if cfg.kind == "faster-whisper" && done.status.code() == Some(EXIT_NO_MODEL) {
        bail!("{}", missing_model(cfg));
    }
    Err(stopped(&cfg.label, &done))
}

/// A model name or repository id (`small`, `Systran/faster-whisper-small`), as against a folder.
fn is_model_name(model: &str) -> bool {
    !model.is_empty() && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
}

/// What to run, once, to fetch a model.
pub fn download_command(python: &str, model: &str) -> String {
    // `print` so that the end of a long download (about 9 minutes for `medium`, with nothing on screen) shows.
    format!("{python} -c \"from faster_whisper import download_model; print(download_model('{model}'))\"")
}

fn missing_model(cfg: &VoiceConfig) -> String {
    if is_model_name(&cfg.model) {
        format!(
            "The model “{}” is not on this computer yet. Download it once, in a terminal, then try again: {}",
            cfg.model,
            download_command(&cfg.command, &cfg.model)
        )
    } else {
        format!("“{}” is not a folder that holds a faster-whisper model.", cfg.model)
    }
}

/// Send the recording to a server and read the text from its answer.
async fn ask_server(cfg: &VoiceConfig, wav: &[u8]) -> Result<String> {
    let boundary = format!("mn{}", uuid::Uuid::new_v4().simple());
    let mut fields = vec![("model", cfg.model.as_str()), ("response_format", "json")];
    if !cfg.language.is_empty() {
        fields.push(("language", cfg.language.as_str()));
    }
    let body = multipart(&boundary, &fields, wav);
    let client = http_client(&cfg.base_url)?;
    let response = client
        .post(format!("{}/v1/audio/transcriptions", cfg.base_url))
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .timeout(TIME_LIMIT)
        .body(body)
        .send()
        .await
        .map_err(|e| anyhow!(describe_send_error(&e, &cfg.base_url)))?;
    let status = response.status();
    let said = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let why: String = said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        bail!("the server answered {status}{}", if why.is_empty() { String::new() } else { format!(": {why}") });
    }
    let answer: Value = serde_json::from_str(&said).map_err(|_| anyhow!("the server's answer was not what a Whisper server sends"))?;
    let text = answer["text"].as_str().ok_or_else(|| anyhow!("the server's answer had no text in it"))?;
    Ok(text.trim().chars().take(MAX_TEXT_CHARS).collect())
}

/// A `multipart/form-data` body: the plain fields, then the recording as `file`.
fn multipart(boundary: &str, fields: &[(&str, &str)], wav: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + 512);
    for (name, value) in fields {
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").bytes());
    }
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"recording.wav\"\r\nContent-Type: audio/wav\r\n\r\n").bytes());
    body.extend(wav);
    body.extend(format!("\r\n--{boundary}--\r\n").bytes());
    body
}

// ---------------------------------------------------------------- setup

/// The verdict on a model, in words the user can act on.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TestOutcome {
    pub ok: bool,
    pub message: String,
}

/// Try a model on a second of silence. Silence is right for a test that has no voice to play: an
/// empty answer means it ran, and an error says what is wrong. Like connecting an AI, it is done
/// before the model is saved.
pub async fn test(cfg: VoiceConfig, home: &Path) -> TestOutcome {
    let cfg = match clean(cfg) {
        Ok(cfg) if !cfg.is_unset() => cfg,
        Ok(_) => return TestOutcome { ok: false, message: "Choose a model first.".into() },
        Err(e) => return TestOutcome { ok: false, message: sentence(&e.to_string()) },
    };
    let started = Instant::now();
    match transcribe(&cfg, home, &silence_wav(1)).await {
        Ok(_) => TestOutcome {
            ok: true,
            message: format!("It works. It listened to a second of silence and answered in {:.1} seconds.", started.elapsed().as_secs_f32()),
        },
        Err(e) => TestOutcome { ok: false, message: sentence(&format!("{e:#}")) },
    }
}

/// An error as a sentence: a capital letter and a full stop.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let Some(first) = chars.next() else { return String::new() };
    let rest = chars.as_str();
    let s = format!("{}{rest}", first.to_uppercase());
    if s.ends_with(['.', '!', '?']) || s.ends_with(':') { s } else { format!("{s}.") }
}

/// What the Voice part of the Local Models screen shows about the faster-whisper package.
#[derive(Debug, Serialize, Default)]
pub struct Detection {
    /// A Python is on this computer at all.
    pub python_found: bool,
    /// The program that runs it, when it has faster-whisper (`python`, `py`).
    pub python: Option<String>,
    pub version: Option<String>,
    /// The models the screen offers that are already downloaded.
    pub cached: Vec<String>,
}

/// Look for a Python that has faster-whisper. Each candidate is run with arguments: the Microsoft
/// Store's stand-in for `python` only opens the Store when it is run with none.
pub async fn detect(home: &Path) -> Detection {
    let mut found = Detection::default();
    let Ok(dir) = work_dir(home) else { return found };
    for candidate in ["python", "py", "python3"] {
        let program = resolve_command(candidate);
        if !program.is_file() {
            continue;
        }
        found.python_found = true;
        let mut cmd = Command::new(&program);
        cmd.arg(dir.join(HELPER_NAME)).arg("check").current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1").env("HF_HUB_OFFLINE", "1");
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
            cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
        }
        let Ok(child) = cmd.spawn() else { continue };
        let Ok(Ok(done)) = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output()).await else { continue };
        if !done.status.success() {
            continue;
        }
        let Ok(info) = serde_json::from_slice::<Value>(&done.stdout) else { continue };
        found.python = Some(candidate.to_string());
        found.version = info["version"].as_str().map(str::to_string).filter(|v| !v.is_empty());
        found.cached = info["cached"].as_array().map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect()).unwrap_or_default();
        break;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn server(address: &str) -> VoiceConfig {
        VoiceConfig { kind: "server".into(), model: "small".into(), base_url: address.into(), ..VoiceConfig::default() }
    }

    #[test]
    fn an_empty_kind_means_none_and_an_unknown_one_is_refused() {
        assert!(clean(VoiceConfig::default()).unwrap().is_unset());
        let odd = VoiceConfig { kind: "cloud".into(), ..VoiceConfig::default() };
        assert!(clean(odd).is_err());
    }

    #[test]
    fn faster_whisper_needs_a_model_and_defaults_to_python() {
        let none = VoiceConfig { kind: "faster-whisper".into(), ..VoiceConfig::default() };
        assert!(clean(none).is_err());
        let ok = clean(VoiceConfig { kind: "faster-whisper".into(), model: " small ".into(), language: "EN".into(), ..VoiceConfig::default() }).unwrap();
        assert_eq!((ok.model.as_str(), ok.command.as_str(), ok.language.as_str(), ok.label.as_str()), ("small", "python", "en", "faster-whisper"));
        assert_eq!(status(&ok).unwrap().label, "faster-whisper · small");
    }

    #[test]
    fn a_language_is_a_short_code() {
        for bad in ["english", "e", "e1", "en-US"] {
            let c = VoiceConfig { kind: "faster-whisper".into(), model: "small".into(), language: bad.into(), ..VoiceConfig::default() };
            assert!(clean(c).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_server_has_to_be_on_this_computer_and_is_cut_to_its_root() {
        for ok in ["http://127.0.0.1:8000", "http://localhost:8000/", "http://127.0.0.1:8000/v1", "http://127.0.0.1:8000/v1/audio/transcriptions", "http://[::1]:9000"] {
            let c = clean(server(ok)).unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert!(!c.base_url.ends_with('/') && !c.base_url.ends_with("/v1"), "{}", c.base_url);
        }
        assert_eq!(clean(server("http://localhost:8000/v1/")).unwrap().base_url, "http://localhost:8000");
        for bad in ["https://api.openai.com/v1", "http://192.168.1.5:8000", "http://user:pw@127.0.0.1:8000", "ftp://127.0.0.1", "127.0.0.1:8000", ""] {
            assert!(clean(server(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_command_needs_a_program_and_keeps_its_arguments() {
        assert!(clean(VoiceConfig { kind: "command".into(), ..VoiceConfig::default() }).is_err());
        let c = clean(VoiceConfig {
            kind: "command".into(),
            command: "C:\\tools\\whisper-cli.exe".into(),
            args: vec!["-m".into(), "model.bin".into(), "-f".into(), "{file}".into()],
            ..VoiceConfig::default()
        })
        .unwrap();
        assert_eq!(c.args.len(), 4);
        assert_eq!(c.label, "whisper-cli");
        assert!(status(&c).unwrap().label == "whisper-cli");
    }

    #[test]
    fn control_characters_are_refused_everywhere() {
        let mut c = server("http://127.0.0.1:8000");
        c.model = "small\nmedium".into();
        assert!(clean(c).is_err());
        let mut c = VoiceConfig { kind: "command".into(), command: "x".into(), args: vec!["a\u{0}b".into()], ..VoiceConfig::default() };
        assert!(clean(c.clone()).is_err());
        c.args = vec![];
        c.label = "a\tb".into();
        assert!(clean(c).is_err());
    }

    #[test]
    fn what_is_not_set_up_has_no_status() {
        assert_eq!(status(&VoiceConfig::default()), None);
    }

    #[test]
    fn only_a_wav_file_of_a_sensible_size_is_taken() {
        assert!(check_wav(&silence_wav(1)).is_ok());
        assert!(check_wav(&[]).is_err());
        assert!(check_wav(b"ID3\x04 not a wav file at all, but long enough to have a header....").is_err());
        let mut huge = silence_wav(1);
        huge.resize(MAX_AUDIO_BYTES + 1, 0);
        assert!(check_wav(&huge).is_err());
    }

    #[test]
    fn the_silence_is_a_well_formed_wav() {
        let wav = silence_wav(2);
        assert_eq!(wav.len(), 44 + 2 * 16_000 * 2);
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize, wav.len() - 44);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
    }

    #[test]
    fn faster_whisper_is_run_through_the_helper_and_a_program_gets_the_file_where_asked() {
        let dir = Path::new("home/voice");
        let file = Path::new("home/voice/tmp/a.wav");
        let fw = VoiceConfig { kind: "faster-whisper".into(), command: "python".into(), model: "small".into(), language: "af".into(), ..VoiceConfig::default() };
        let (_, args) = command_line(&fw, dir, file).unwrap();
        assert!(args[0].ends_with(HELPER_NAME));
        assert_eq!(&args[1..], ["transcribe", "--model", "small", "--language", "af", &file.to_string_lossy()]);

        let placed = VoiceConfig { kind: "command".into(), command: "w".into(), args: vec!["-f".into(), "{file}".into(), "-nt".into()], ..VoiceConfig::default() };
        assert_eq!(command_line(&placed, dir, file).unwrap().1, ["-f", &file.to_string_lossy(), "-nt"]);
        let bare = VoiceConfig { kind: "command".into(), command: "w".into(), args: vec!["--fast".into()], ..VoiceConfig::default() };
        assert_eq!(command_line(&bare, dir, file).unwrap().1, ["--fast", &file.to_string_lossy()], "the path goes last when no argument says where");
    }

    #[test]
    fn a_model_that_is_not_downloaded_comes_with_the_command_to_get_it() {
        let c = VoiceConfig { kind: "faster-whisper".into(), command: "python".into(), model: "small".into(), ..VoiceConfig::default() };
        let said = missing_model(&c);
        assert!(said.contains("download_model('small')") && said.contains("python -c"), "{said}");
        let folder = VoiceConfig { model: "C:\\models\\my whisper".into(), ..c };
        assert!(missing_model(&folder).contains("not a folder"));
    }

    #[test]
    fn the_helper_the_app_writes_is_its_own_copy() {
        let dir = tempfile::tempdir().unwrap();
        let work = work_dir(dir.path()).unwrap();
        let helper = work.join(HELPER_NAME);
        assert_eq!(std::fs::read_to_string(&helper).unwrap(), HELPER);
        std::fs::write(&helper, "changed").unwrap();
        work_dir(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&helper).unwrap(), HELPER, "a changed copy is written over");
    }

    #[tokio::test]
    async fn nothing_set_up_is_said_plainly() {
        let dir = tempfile::tempdir().unwrap();
        let said = transcribe(&VoiceConfig::default(), dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert_eq!(said, NOT_SET_UP);
    }

    /// A small script that stands in for a Whisper program: it prints `out` and says `err` on its error
    /// output, then ends with `code`. A script file runs the same way on every system the tests run on.
    fn program(dir: &Path, out: &str, err: &str, code: i32) -> VoiceConfig {
        let (name, body) = if cfg!(windows) {
            ("fake.cmd", format!("@echo off\r\n{}{}exit /b {code}\r\n", if out.is_empty() { String::new() } else { format!("echo {out}\r\n") }, if err.is_empty() { String::new() } else { format!("echo {err} 1>&2\r\n") }))
        } else {
            ("fake.sh", format!("#!/bin/sh\n{}{}exit {code}\n", if out.is_empty() { String::new() } else { format!("echo '{out}'\n") }, if err.is_empty() { String::new() } else { format!("echo '{err}' >&2\n") }))
        };
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        VoiceConfig { kind: "command".into(), label: "Fake".into(), command: path.to_string_lossy().into_owned(), ..VoiceConfig::default() }
    }

    #[tokio::test]
    async fn a_program_that_prints_the_text_is_a_voice_model_and_the_recording_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let said = work(&program(dir.path(), "hello there", "", 0), dir.path(), &silence_wav(1)).await.unwrap();
        assert_eq!(said, "hello there");
        let left = std::fs::read_dir(dir.path().join("voice").join("tmp")).unwrap().count();
        assert_eq!(left, 0, "the recording is deleted once it has been read");
    }

    #[tokio::test]
    async fn a_program_that_fails_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let failing = program(dir.path(), "", "it could not read the file", 3);
        let said = work(&failing, dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert!(said.contains("Fake") && said.contains("code 3") && said.contains("it could not read the file"), "{said}");
        let missing = VoiceConfig { kind: "command".into(), label: "Gone".into(), command: "definitely-not-a-program-xyz".into(), ..VoiceConfig::default() };
        let said = work(&missing, dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert!(said.contains("couldn't start"), "{said}");
    }

    #[tokio::test]
    async fn the_test_reports_in_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let ok = test(program(dir.path(), "fine", "", 0), dir.path()).await;
        assert!(ok.ok && ok.message.starts_with("It works."), "{ok:?}");
        let bad = test(VoiceConfig { kind: "command".into(), command: "definitely-not-a-program-xyz".into(), ..VoiceConfig::default() }, dir.path()).await;
        assert!(!bad.ok && bad.message.starts_with("Couldn't start") && bad.message.ends_with(['.', '?']), "{bad:?}");
        assert!(!test(VoiceConfig::default(), dir.path()).await.ok);
    }

    /// A server of the kind Whisper is run as: it keeps what it was sent and answers with `reply`.
    async fn fake_server(status: u16, reply: &'static str) -> (String, Arc<Mutex<Vec<u8>>>) {
        use axum::{body::Bytes, http::StatusCode, routing::post, Router};
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        let app = Router::new().route(
            "/v1/audio/transcriptions",
            post(move |body: Bytes| {
                let kept = kept.clone();
                async move {
                    *kept.lock().unwrap() = body.to_vec();
                    (StatusCode::from_u16(status).unwrap(), reply)
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (address, seen)
    }

    #[tokio::test]
    async fn a_server_gets_the_recording_the_model_and_the_language_and_answers_with_text() {
        let dir = tempfile::tempdir().unwrap();
        let (address, seen) = fake_server(200, r#"{"text": " hello from the server "}"#).await;
        let mut cfg = clean(server(&address)).unwrap();
        cfg.language = "en".into();
        let said = work(&cfg, dir.path(), &silence_wav(1)).await.unwrap();
        assert_eq!(said, "hello from the server");
        let body = seen.lock().unwrap().clone();
        let text = String::from_utf8_lossy(&body);
        for part in ["name=\"model\"\r\n\r\nsmall", "name=\"language\"\r\n\r\nen", "name=\"response_format\"\r\n\r\njson", "name=\"file\"; filename=\"recording.wav\"", "audio/wav", "RIFF"] {
            assert!(text.contains(part), "the request is missing {part:?}");
        }
    }

    #[tokio::test]
    async fn a_server_that_refuses_or_answers_oddly_is_explained() {
        let dir = tempfile::tempdir().unwrap();
        let (address, _) = fake_server(404, "model 'small' not found").await;
        let said = work(&clean(server(&address)).unwrap(), dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert!(said.contains("404") && said.contains("model 'small' not found"), "{said}");
        let (address, _) = fake_server(200, "not json").await;
        let said = work(&clean(server(&address)).unwrap(), dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert!(said.contains("not what a Whisper server sends"), "{said}");
        // Nothing is listening there.
        let said = work(&clean(server("http://127.0.0.1:9")).unwrap(), dir.path(), &silence_wav(1)).await.unwrap_err().to_string();
        assert!(said.contains("Couldn't reach"), "{said}");
    }

    #[test]
    fn a_second_recording_has_to_wait_for_the_first() {
        let turn = Semaphore::new(1);
        let first = take_turn(&turn).unwrap();
        let said = take_turn(&turn).unwrap_err().to_string();
        assert!(said.contains("still being turned into text"), "{said}");
        drop(first);
        assert!(take_turn(&turn).is_ok(), "the next one may go when the first is done");
    }

    /// The helper is Python and its worry is a graphics card that is found but can't be used (CUDA's
    /// libraries missing: `cublas64_12.dll is not found`), which only shows once the model runs. Stand-ins
    /// for `faster_whisper` and `ctranslate2` fail the way the real ones did, and the helper is run for real.
    #[test]
    fn the_helper_does_it_on_the_processor_when_the_graphics_card_cannot_be_used() {
        let python = resolve_command("python");
        let works = python.is_file() && std::process::Command::new(&python).args(["-c", "pass"]).output().map(|o| o.status.success()).unwrap_or(false);
        if !works {
            eprintln!("no Python here: the helper is not run");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("faster_whisper.py"),
            r#"import os
def download_model(name, local_files_only=False):
    return "fake-" + name
class Segment:
    def __init__(self, text):
        self.text = text
class WhisperModel:
    def __init__(self, where, device="auto", compute_type="default"):
        self.device = device
    def transcribe(self, path, **options):
        def read():
            if self.device != "cpu" and os.environ.get("CARD") == "broken":
                raise RuntimeError("Library cublas64_12.dll is not found or cannot be loaded")
            if self.device == "cpu" and os.environ.get("PROCESSOR") == "broken":
                raise RuntimeError("the processor failed too")
            yield Segment(" hello ")
            yield Segment("there ")
        return read(), None
"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("ctranslate2.py"), "import os\ndef get_cuda_device_count():\n    return int(os.environ.get('CARDS', '1'))\n").unwrap();
        let helper = dir.path().join(HELPER_NAME);
        std::fs::write(&helper, HELPER).unwrap();
        let run = |env: &[(&str, &str)]| {
            let mut cmd = std::process::Command::new(&python);
            cmd.arg(&helper).args(["transcribe", "--model", "tiny", "recording.wav"]).env("PYTHONPATH", dir.path()).env("PYTHONIOENCODING", "utf-8");
            for (k, v) in env {
                cmd.env(k, v);
            }
            let done = cmd.output().unwrap();
            (done.status.code(), String::from_utf8_lossy(&done.stdout).trim().to_string(), String::from_utf8_lossy(&done.stderr).trim().to_string())
        };

        assert_eq!(run(&[]), (Some(0), "hello there".into(), String::new()), "a card that works is used as it is");
        assert_eq!(run(&[("CARD", "broken")]), (Some(0), "hello there".into(), String::new()), "a card that can't be used is not the end of it");

        let (code, _, said) = run(&[("CARD", "broken"), ("PROCESSOR", "broken")]);
        assert_eq!(code, Some(1));
        assert!(said.contains("the processor failed too") && said.contains("cublas64_12.dll"), "both reasons are given: {said}");

        let (code, _, said) = run(&[("CARD", "broken"), ("CARDS", "0")]);
        assert_eq!(code, Some(1), "with no card there is nothing else to try");
        assert!(said.contains("cublas64_12.dll") && !said.contains("graphics card was tried"), "{said}");
    }

    #[test]
    fn errors_become_sentences() {
        assert_eq!(sentence("couldn't start x: nope"), "Couldn't start x: nope.");
        assert_eq!(sentence("Already a sentence."), "Already a sentence.");
        assert_eq!(sentence("  "), "");
    }
}
