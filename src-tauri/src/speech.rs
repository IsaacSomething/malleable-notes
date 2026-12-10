//! A text-to-speech model on this computer, so that the notes interface can read to the user in a
//! voice they chose (the other half of `voice.rs`, which turns speech into text).
//!
//! The user sets one up under AI, Local Models. The interface then reaches it through
//! `notesApi.speak(text)`, which hands some text to the core and gets a WAV file back (see
//! `commands::speech_speak`). Only the setup page can say *which* model: the interface never names a
//! program or an address, so it cannot make the app run something or contact a server. It may pick
//! among the voices the model offers, because a voice is only a name the model looks up.
//!
//! Three ways to reach a voice, because people run them three ways:
//!  * `kokoro`: the kokoro-onnx package. A small helper the app keeps in `<home>/voice/` loads the model
//!    and writes the speech. Nothing is installed or downloaded by the app: the user runs one command
//!    once, in a terminal (`install_command`), which the helper itself carries out.
//!  * `server`: an OpenAI-compatible speech server on this computer (`POST /v1/audio/speech`), such as
//!    speaches, Kokoro-FastAPI or LocalAI.
//!  * `command`: any program that is given the text on its standard input and makes a WAV file, Piper
//!    for one.
//!
//! What is read is the user's notes, so nothing here leaves the computer: a server has to be on a
//! loopback address, and a program runs with the same permissions as the app.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::acp::process::resolve_command;
use crate::ai::probe::{describe_send_error, http_client};
use crate::config::SpeechConfig;
use crate::voice::{capture, sentence, server_root, stopped, voice_dir, Job, Scratch};

/// The ways to reach a voice.
pub const KINDS: &[&str] = &["kokoro", "server", "command"];

/// What `notesApi.speak` says while nothing is set up, for the AI-written page to pass on.
pub const NOT_SET_UP: &str = "No read-aloud voice is set up. The user can add one under AI, Local Models.";

/// The most text one call reads. About five minutes of speech, which a processor with no graphics card
/// takes a minute and a half to make. A page that reads a long note sends it in pieces.
pub const MAX_TEXT_CHARS: usize = 5_000;
/// The most sound one call may hand back.
pub const MAX_AUDIO_BYTES: usize = 60 * 1024 * 1024;

/// How long a voice may take.
const TIME_LIMIT: Duration = Duration::from_secs(300);

pub const DEFAULT_MODEL: &str = "kokoro-v1.0";
pub const DEFAULT_VOICE: &str = "af_heart";

const HELPER: &str = include_str!("kokoro_helper.py");
const HELPER_NAME: &str = "kokoro_helper.py";
/// The helper's exit status for a model that is not on this computer.
const EXIT_NO_MODEL: i32 = 2;

// ---------------------------------------------------------------- settings

/// A voice's name as the models use them (`af_heart`, `en_US-lessac-medium`): short, and plain.
fn voice_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.chars().count() > 80 || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | ':' | '/')) {
        bail!("a voice is named with letters, digits and . _ - : / only, and at most 80 of them");
    }
    Ok(name.to_string())
}

/// A model file's name (`kokoro-v1.0`): no folder, no odd characters.
fn is_model_name(model: &str) -> bool {
    !model.is_empty() && model.len() <= 64 && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Check what the setup page sent and tidy it: what can't be used is refused, what is spare is
/// dropped. An empty kind is "none" (the way to turn it off in a hand-edited `config.toml`).
pub fn clean(raw: SpeechConfig) -> Result<SpeechConfig> {
    let kind = raw.kind.trim().to_string();
    if kind.is_empty() {
        return Ok(SpeechConfig::default());
    }
    if !KINDS.contains(&kind.as_str()) {
        bail!("{kind:?} is not a kind of voice the app knows");
    }
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = |what: &str, s: &str| -> Result<String> {
        let s = s.trim();
        if s.chars().any(char::is_control) {
            bail!("the {what} can't contain control characters");
        }
        Ok(s.to_string())
    };
    let mut out = SpeechConfig { kind: kind.clone(), ..SpeechConfig::default() };
    let default_label = match kind.as_str() {
        "kokoro" => {
            out.model = plain("model", &raw.model)?;
            if out.model.is_empty() {
                out.model = DEFAULT_MODEL.into();
            }
            if !is_model_name(&out.model) {
                bail!("{:?} is not the name of a Kokoro model", out.model);
            }
            out.voice = voice_name(&plain("voice", &raw.voice)?)?;
            if out.voice.is_empty() {
                out.voice = DEFAULT_VOICE.into();
            }
            out.command = plain("program", &raw.command)?;
            if out.command.is_empty() {
                out.command = "python".into();
            }
            "Kokoro".to_string()
        }
        "server" => {
            out.model = plain("model", &raw.model)?;
            if out.model.is_empty() {
                bail!("enter the model name the server knows");
            }
            out.voice = voice_name(&plain("voice", &raw.voice)?)?;
            if out.voice.is_empty() {
                bail!("enter the name of the voice the server should use");
            }
            out.base_url = server_root(&raw.base_url, "your notes stay here")?;
            "Speech server".to_string()
        }
        _ => {
            out.command = plain("program", &raw.command)?;
            if out.command.is_empty() {
                bail!("enter the program that turns text into a WAV file");
            }
            out.args = raw.args.iter().map(|a| plain("arguments", a)).collect::<Result<_>>()?;
            Path::new(&out.command).file_stem().map_or_else(|| "Voice program".to_string(), |s| s.to_string_lossy().into_owned())
        }
    };
    let label = one_line(&plain("name", &raw.label)?);
    out.label = if label.is_empty() { default_label } else { label.chars().take(60).collect() };
    Ok(out)
}

/// What an interface may learn of the voice: that there is one, what to call it, and the voice in use.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SpeechStatus {
    pub label: String,
    /// The voice the user chose; absent for a program, which has its own.
    pub voice: Option<String>,
}

pub fn status(cfg: &SpeechConfig) -> Option<SpeechStatus> {
    if cfg.is_unset() {
        return None;
    }
    Some(SpeechStatus { label: cfg.label.clone(), voice: Some(cfg.voice.clone()).filter(|v| !v.is_empty()) })
}

/// What a page may ask for beyond the text: another of the model's voices, and a speed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Options {
    pub voice: Option<String>,
    pub speed: Option<f32>,
}

/// The voice and speed to use: the page's, if it gave one that is fit to be a voice, else the user's.
fn resolve(cfg: &SpeechConfig, options: &Options) -> Result<(String, f32)> {
    let voice = match options.voice.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) if cfg.kind != "command" => voice_name(v)?,
        _ => cfg.voice.clone(),
    };
    let speed = options.speed.filter(|s| s.is_finite()).map_or(1.0, |s| s.clamp(0.5, 2.0));
    Ok((voice, speed))
}

// ---------------------------------------------------------------- the text and the sound

/// The text to read, tidied, or why it can't be.
pub fn check_text(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() {
        bail!("there is nothing to read");
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        bail!("a text of more than {MAX_TEXT_CHARS} characters can't be read in one go. Read it in pieces: a paragraph at a time");
    }
    Ok(text)
}

/// What a voice hands back has to be a WAV file, the one kind every voice can make and a page can play.
fn check_wav(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        bail!("it made no sound");
    }
    if bytes.len() > MAX_AUDIO_BYTES {
        bail!("it made more than {} MB of sound", MAX_AUDIO_BYTES / (1024 * 1024));
    }
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("what it made is not a WAV file");
    }
    Ok(())
}

/// One call at a time: a voice can take every processor core, and the page that asks is not trusted
/// to take turns.
fn one_at_a_time() -> Result<SemaphorePermit<'static>> {
    static TURN: OnceLock<Semaphore> = OnceLock::new();
    take_turn(TURN.get_or_init(|| Semaphore::new(1)))
}

fn take_turn(turn: &Semaphore) -> Result<SemaphorePermit<'_>> {
    turn.try_acquire().map_err(|_| anyhow!("another text is still being read. Wait for it to finish"))
}

// ---------------------------------------------------------------- doing it

/// Make the speech for `text` with the voice the user set up: a WAV file.
pub async fn speak(cfg: &SpeechConfig, home: &Path, text: &str, options: &Options) -> Result<Vec<u8>> {
    if cfg.is_unset() {
        bail!(NOT_SET_UP);
    }
    let text = check_text(text)?;
    let (voice, speed) = resolve(cfg, options)?;
    let _turn = one_at_a_time()?;
    work(cfg, home, text, &voice, speed).await
}

/// The part of [`speak`] after it has its turn.
async fn work(cfg: &SpeechConfig, home: &Path, text: &str, voice: &str, speed: f32) -> Result<Vec<u8>> {
    if cfg.kind == "server" {
        return ask_server(cfg, text, voice, speed).await;
    }
    let dir = work_dir(home)?;
    let output = Scratch::named(&dir, "wav");
    // A program that gets the text as a file (`{file}`) is given one; it is deleted with the rest.
    let wants_file = cfg.kind == "command" && cfg.args.iter().any(|a| a.contains("{file}"));
    let text_file = if wants_file { Some(Scratch::write(&dir, "txt", text.as_bytes())?) } else { None };
    let (program, args) = command_line(cfg, &dir, voice, speed, &output.path, text_file.as_ref().map(|f| f.path.as_path()));
    let job = Job { shown: &cfg.command, label: &cfg.label, program: &program, args: &args, dir: &dir, input: Some(text.as_bytes().to_vec()), offline: false, limit: TIME_LIMIT };
    let done = capture(job).await?;
    if !done.status.success() {
        if cfg.kind == "kokoro" && done.status.code() == Some(EXIT_NO_MODEL) {
            bail!("{}", missing_model(cfg, &dir));
        }
        return Err(stopped(&cfg.label, &done));
    }
    // A program that was told where to put the sound did; any other prints it.
    let uses_output = cfg.kind == "kokoro" || cfg.args.iter().any(|a| a.contains("{output}"));
    let wav = if uses_output {
        std::fs::read(&output.path).map_err(|_| anyhow!("{} finished, but made no sound file", cfg.label))?
    } else {
        done.stdout
    };
    check_wav(&wav).map_err(|e| anyhow!("{}: {e}", cfg.label))?;
    Ok(wav)
}

/// The folder the helper and the speech go in: in the data folder, never in the interface's.
fn work_dir(home: &Path) -> Result<PathBuf> {
    let dir = voice_dir(home)?;
    let helper = dir.join(HELPER_NAME);
    if std::fs::read_to_string(&helper).ok().as_deref() != Some(HELPER) {
        std::fs::write(&helper, HELPER).with_context(|| format!("writing {}", helper.display()))?;
    }
    Ok(dir)
}

/// The program and its arguments for `cfg`. For a program of the user's, `{file}` stands for the text as
/// a file and `{output}` for where the WAV file goes; with no `{output}` the program prints the sound.
fn command_line(cfg: &SpeechConfig, dir: &Path, voice: &str, speed: f32, output: &Path, text_file: Option<&Path>) -> (PathBuf, Vec<String>) {
    let output = output.to_string_lossy().into_owned();
    if cfg.kind == "kokoro" {
        let args = vec![
            dir.join(HELPER_NAME).to_string_lossy().into_owned(),
            "speak".into(),
            "--model".into(),
            cfg.model.clone(),
            "--voice".into(),
            voice.into(),
            "--speed".into(),
            format!("{speed}"),
            "--output".into(),
            output,
        ];
        return (resolve_command(&cfg.command), args);
    }
    let file = text_file.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let args = cfg.args.iter().map(|a| a.replace("{file}", &file).replace("{output}", &output)).collect();
    (resolve_command(&cfg.command), args)
}

/// What to run, once, to fetch the model and its voices: the helper does it, and shows how far it is.
pub fn download_command(python: &str, helper: &Path, model: &str) -> String {
    format!("{} \"{}\" download --model {model}", shown_python(python), helper.display())
}

/// What to run, once, to set Kokoro up from nothing: a private Python environment, the package in it,
/// then the model and the voices.
pub fn install_command(python: &str, helper: &Path) -> String {
    format!("{} \"{}\" install", shown_python(python), helper.display())
}

/// The name of a Python as it is typed in a terminal: a path (the private environment's) would need
/// `&` in front in PowerShell, and any Python does for the helper's `download`, so say `python`.
fn shown_python(python: &str) -> &str {
    if python.contains(['/', '\\', ' ']) { "python" } else { python }
}

fn missing_model(cfg: &SpeechConfig, dir: &Path) -> String {
    format!(
        "The model “{}” is not on this computer yet. Download it once, in a terminal, then try again: {}",
        cfg.model,
        download_command(&cfg.command, &dir.join(HELPER_NAME), &cfg.model)
    )
}

/// Send the text to a server and take the WAV file it answers with.
async fn ask_server(cfg: &SpeechConfig, text: &str, voice: &str, speed: f32) -> Result<Vec<u8>> {
    let client = http_client(&cfg.base_url)?;
    let body = json!({ "model": cfg.model, "input": text, "voice": voice, "response_format": "wav", "speed": speed });
    let response = client
        .post(format!("{}/v1/audio/speech", cfg.base_url))
        .timeout(TIME_LIMIT)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow!(describe_send_error(&e, &cfg.base_url)))?;
    let status = response.status();
    if !status.is_success() {
        let said = response.text().await.unwrap_or_default();
        let why: String = said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        bail!("the server answered {status}{}", if why.is_empty() { String::new() } else { format!(": {why}") });
    }
    if response.content_length().is_some_and(|n| n > MAX_AUDIO_BYTES as u64) {
        bail!("the server's answer is more than {} MB of sound", MAX_AUDIO_BYTES / (1024 * 1024));
    }
    let wav = response.bytes().await.map_err(|e| anyhow!(describe_send_error(&e, &cfg.base_url)))?.to_vec();
    check_wav(&wav).map_err(|e| anyhow!("the server's answer: {e}. Is it set to answer with WAV?"))?;
    Ok(wav)
}

// ---------------------------------------------------------------- the voices on offer

/// The voices the model offers, for a page to let the user pick from (and for the setup screen). Empty
/// when the model can't say: a program has the one voice its arguments chose.
pub async fn voices(cfg: &SpeechConfig, home: &Path) -> Vec<String> {
    let found = match cfg.kind.as_str() {
        "kokoro" => helper_voices(cfg, home).await,
        "server" => server_voices(cfg).await,
        _ => None,
    };
    let mut names: Vec<String> = found.unwrap_or_default().into_iter().filter(|n| voice_name(n).is_ok_and(|v| !v.is_empty())).collect();
    names.truncate(200);
    names
}

async fn helper_voices(cfg: &SpeechConfig, home: &Path) -> Option<Vec<String>> {
    let dir = work_dir(home).ok()?;
    let args = [dir.join(HELPER_NAME).to_string_lossy().into_owned(), "voices".to_string()];
    let program = resolve_command(&cfg.command);
    let job = Job { shown: &cfg.command, label: &cfg.label, program: &program, args: &args, dir: &dir, input: None, offline: false, limit: Duration::from_secs(30) };
    let done = capture(job).await.ok()?;
    done.status.success().then(|| serde_json::from_slice::<Vec<String>>(&done.stdout).ok()).flatten()
}

/// Ask a server what voices it has. Servers that answer this at all say it as `{"voices": [...]}` (a list
/// of names, or of objects with an `id` or `name`) or as the bare list.
async fn server_voices(cfg: &SpeechConfig) -> Option<Vec<String>> {
    let client = http_client(&cfg.base_url).ok()?;
    let response = client.get(format!("{}/v1/audio/voices", cfg.base_url)).timeout(Duration::from_secs(5)).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let answer: Value = response.json().await.ok()?;
    let list = answer.get("voices").unwrap_or(&answer).as_array()?;
    Some(
        list.iter()
            .filter_map(|v| v.as_str().or_else(|| v["id"].as_str()).or_else(|| v["name"].as_str()).or_else(|| v["voice_id"].as_str()))
            .map(str::to_string)
            .collect(),
    )
}

// ---------------------------------------------------------------- setup

/// The verdict on a voice, in words the user can act on, and what it sounded like.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TestOutcome {
    pub ok: bool,
    pub message: String,
    /// A short sentence in the voice, as a WAV file in Base64, for the setup screen to play.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
}

/// The sentence a voice says to be tried. The first letter of a Kokoro voice says its language.
fn sample_for(voice: &str) -> &'static str {
    // `af_heart`: a language letter, f or m, an underscore. Another model's names (`en_US-lessac`) are not that.
    match voice.as_bytes() {
        [language, b'f' | b'm', b'_', ..] => match language {
            b'e' => "Hola. Así sonarán tus notas cuando se lean en voz alta.",
            b'f' => "Bonjour. Voici comment sonneront vos notes quand elles seront lues à voix haute.",
            b'i' => "Ciao. Ecco come suoneranno le tue note quando verranno lette ad alta voce.",
            b'p' => "Olá. É assim que as suas notas vão soar quando forem lidas em voz alta.",
            b'h' => "नमस्ते। आपके नोट्स ज़ोर से पढ़े जाने पर ऐसे सुनाई देंगे।",
            _ => SAMPLE,
        },
        _ => SAMPLE,
    }
}

const SAMPLE: &str = "Hello. This is how your notes will sound when they are read aloud.";

/// Try a voice on a short sentence, and hand back what it sounded like. Like connecting an AI, it is
/// done before the voice is saved, and the user hears it before choosing it.
pub async fn test(cfg: SpeechConfig, home: &Path) -> TestOutcome {
    let cfg = match clean(cfg) {
        Ok(cfg) if !cfg.is_unset() => cfg,
        Ok(_) => return TestOutcome { ok: false, message: "Choose a voice first.".into(), audio: None },
        Err(e) => return TestOutcome { ok: false, message: sentence(&e.to_string()), audio: None },
    };
    let started = Instant::now();
    match speak(&cfg, home, sample_for(&cfg.voice), &Options::default()).await {
        Ok(wav) => TestOutcome {
            ok: true,
            message: format!("It works. It read a short sentence in {:.1} seconds.", started.elapsed().as_secs_f32()),
            audio: Some(base64::engine::general_purpose::STANDARD.encode(wav)),
        },
        Err(e) => TestOutcome { ok: false, message: sentence(&format!("{e:#}")), audio: None },
    }
}

/// A model of Kokoro, as the helper describes it, with the command that fetches it.
#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct ModelInfo {
    pub name: String,
    pub mb: u32,
    pub suits: String,
    pub downloaded: bool,
    #[serde(default)]
    pub download_command: String,
}

/// What the Read aloud part of the Local Models screen shows about Kokoro.
#[derive(Debug, Serialize, Default)]
pub struct Detection {
    /// A Python is on this computer at all.
    pub python_found: bool,
    /// The program that has kokoro-onnx, as it is to be saved (`python`, `py` or the private environment's).
    pub python: Option<String>,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    /// The voices of the model's voices file, the ones this app can read in.
    pub voices: Vec<String>,
    /// What to run once in a terminal to set Kokoro up from nothing, when there is a Python to run it.
    pub install_command: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Check {
    installed: bool,
    version: String,
    models: Vec<ModelInfo>,
    voices: Vec<String>,
}

/// Where the private environment's Python is (`kokoro_helper.py install` makes it).
fn environment_python(dir: &Path) -> PathBuf {
    dir.join("kokoro-env").join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" })
}

/// Look for a Python that has kokoro-onnx: the private environment first, then the ones on the PATH.
/// Each is run with arguments, because the Microsoft Store's stand-in for `python` only opens the Store
/// when run with none.
pub async fn detect(home: &Path) -> Detection {
    let mut found = Detection::default();
    let Ok(dir) = work_dir(home) else { return found };
    let helper = dir.join(HELPER_NAME);
    let private = environment_python(&dir);
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    if private.is_file() {
        candidates.push((private.to_string_lossy().into_owned(), private));
    }
    candidates.extend(["python", "py", "python3"].map(|name| (name.to_string(), resolve_command(name))));
    let mut system_python: Option<String> = None;
    let mut first_check: Option<Check> = None;
    for (name, program) in candidates {
        if !program.is_file() {
            continue;
        }
        found.python_found = true;
        let args = [helper.to_string_lossy().into_owned(), "check".to_string()];
        let job = Job { shown: &name, label: "Kokoro", program: &program, args: &args, dir: &dir, input: None, offline: false, limit: Duration::from_secs(30) };
        let Ok(done) = capture(job).await else { continue };
        if !done.status.success() {
            continue;
        }
        let Ok(check) = serde_json::from_slice::<Check>(&done.stdout) else { continue };
        if !name.contains(['/', '\\']) && system_python.is_none() {
            system_python = Some(name.clone());
        }
        if check.installed {
            found.python = Some(name);
            found.version = Some(check.version.clone()).filter(|v| !v.is_empty());
            first_check = Some(check);
            break;
        }
        first_check.get_or_insert(check);
    }
    if let Some(check) = first_check {
        let shown = found.python.clone().or_else(|| system_python.clone()).unwrap_or_else(|| "python".into());
        found.models = check
            .models
            .into_iter()
            .map(|m| ModelInfo { download_command: download_command(&shown, &helper, &m.name), ..m })
            .collect();
        found.voices = check.voices;
    }
    found.install_command = system_python.map(|python| install_command(&python, &helper));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Everything that is read goes through one gate, so the tests that read take turns too.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn kokoro(voice: &str) -> SpeechConfig {
        SpeechConfig { kind: "kokoro".into(), voice: voice.into(), ..SpeechConfig::default() }
    }

    fn server(address: &str) -> SpeechConfig {
        SpeechConfig { kind: "server".into(), model: "kokoro".into(), voice: "af_heart".into(), base_url: address.into(), ..SpeechConfig::default() }
    }

    #[test]
    fn an_empty_kind_means_none_and_an_unknown_one_is_refused() {
        assert!(clean(SpeechConfig::default()).unwrap().is_unset());
        assert!(clean(SpeechConfig { kind: "cloud".into(), ..SpeechConfig::default() }).is_err());
    }

    #[test]
    fn kokoro_has_a_default_model_voice_and_program() {
        let c = clean(kokoro("")).unwrap();
        assert_eq!((c.model.as_str(), c.voice.as_str(), c.command.as_str(), c.label.as_str()), ("kokoro-v1.0", "af_heart", "python", "Kokoro"));
        let c = clean(SpeechConfig { model: " kokoro-v1.0.int8 ".into(), ..kokoro(" bm_george ") }).unwrap();
        assert_eq!((c.model.as_str(), c.voice.as_str()), ("kokoro-v1.0.int8", "bm_george"));
        assert_eq!(status(&c).unwrap(), SpeechStatus { label: "Kokoro".into(), voice: Some("bm_george".into()) });
    }

    #[test]
    fn a_model_or_voice_that_is_not_a_plain_name_is_refused() {
        for bad in ["..\\models\\x", "a/b", "x y"] {
            assert!(clean(SpeechConfig { model: bad.into(), ..kokoro("af_heart") }).is_err(), "model {bad}");
        }
        let too_long = "a".repeat(81);
        for bad in ["af_heart; rm", "af\nheart", too_long.as_str(), "voix—élégante"] {
            assert!(clean(kokoro(bad)).is_err(), "voice {bad:?}");
        }
        for ok in ["af_heart", "en_US-lessac-medium", "alloy", "Microsoft David"] {
            assert!(clean(kokoro(ok)).is_ok(), "voice {ok}");
        }
    }

    #[test]
    fn a_server_has_to_be_on_this_computer_and_needs_a_model_and_a_voice() {
        for ok in ["http://127.0.0.1:8880", "http://localhost:8000/", "http://127.0.0.1:8000/v1", "http://127.0.0.1:8000/v1/audio/speech", "http://[::1]:9000"] {
            let c = clean(server(ok)).unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert!(!c.base_url.ends_with('/') && !c.base_url.ends_with("/v1") && !c.base_url.ends_with("speech"), "{}", c.base_url);
        }
        for bad in ["https://api.openai.com/v1", "http://192.168.1.5:8000", "http://user:pw@127.0.0.1:8000", "ftp://127.0.0.1", "127.0.0.1:8000", ""] {
            assert!(clean(server(bad)).is_err(), "{bad}");
        }
        let said = clean(server("https://api.openai.com")).unwrap_err().to_string();
        assert!(said.contains("so that your notes stay here"), "{said}");
        assert!(clean(SpeechConfig { model: String::new(), ..server("http://127.0.0.1:8880") }).is_err());
        assert!(clean(SpeechConfig { voice: String::new(), ..server("http://127.0.0.1:8880") }).is_err());
    }

    #[test]
    fn a_command_needs_a_program_keeps_its_arguments_and_has_no_voice() {
        assert!(clean(SpeechConfig { kind: "command".into(), ..SpeechConfig::default() }).is_err());
        let c = clean(SpeechConfig {
            kind: "command".into(),
            command: "C:\\tools\\piper.exe".into(),
            args: vec!["-m".into(), "voice.onnx".into(), "-f".into(), "{output}".into()],
            voice: "ignored".into(),
            ..SpeechConfig::default()
        })
        .unwrap();
        assert_eq!((c.args.len(), c.label.as_str(), c.voice.as_str()), (4, "piper", ""), "a program's voice is what its arguments chose");
        assert_eq!(status(&c).unwrap(), SpeechStatus { label: "piper".into(), voice: None });
    }

    #[test]
    fn control_characters_are_refused_everywhere() {
        let mut c = server("http://127.0.0.1:8880");
        c.model = "kokoro\nx".into();
        assert!(clean(c).is_err());
        let mut c = SpeechConfig { kind: "command".into(), command: "x".into(), args: vec!["a\u{0}b".into()], ..SpeechConfig::default() };
        assert!(clean(c.clone()).is_err());
        c.args = vec![];
        c.label = "a\tb".into();
        assert!(clean(c).is_err());
    }

    #[test]
    fn nothing_set_up_has_no_status() {
        assert_eq!(status(&SpeechConfig::default()), None);
    }

    #[test]
    fn a_page_may_pick_another_voice_and_a_speed_within_bounds() {
        let cfg = clean(kokoro("af_heart")).unwrap();
        assert_eq!(resolve(&cfg, &Options::default()).unwrap(), ("af_heart".to_string(), 1.0));
        let picked = Options { voice: Some(" bm_george ".into()), speed: Some(1.25) };
        assert_eq!(resolve(&cfg, &picked).unwrap(), ("bm_george".to_string(), 1.25));
        let silly = Options { voice: Some(String::new()), speed: Some(40.0) };
        assert_eq!(resolve(&cfg, &silly).unwrap(), ("af_heart".to_string(), 2.0), "an empty voice is no choice, a speed is held to 0.5 to 2");
        assert_eq!(resolve(&cfg, &Options { voice: None, speed: Some(0.0) }).unwrap().1, 0.5);
        assert_eq!(resolve(&cfg, &Options { voice: None, speed: Some(f32::NAN) }).unwrap().1, 1.0);
        assert!(resolve(&cfg, &Options { voice: Some("x; y".into()), speed: None }).is_err());
        let program = clean(SpeechConfig { kind: "command".into(), command: "piper".into(), ..SpeechConfig::default() }).unwrap();
        assert_eq!(resolve(&program, &picked).unwrap().0, "", "a program has no voices to pick from");
    }

    #[test]
    fn only_some_text_of_a_sensible_size_is_read() {
        assert_eq!(check_text("  hello  ").unwrap(), "hello");
        assert!(check_text("  \n ").is_err());
        assert!(check_text(&"a".repeat(MAX_TEXT_CHARS)).is_ok());
        assert!(check_text(&"a".repeat(MAX_TEXT_CHARS + 1)).unwrap_err().to_string().contains("in pieces"));
        assert!(check_text(&"é".repeat(MAX_TEXT_CHARS)).is_ok(), "characters are counted, not bytes");
    }

    #[test]
    fn only_a_wav_file_of_a_sensible_size_is_taken() {
        assert!(check_wav(&crate::voice::silence_wav(1)).is_ok());
        assert!(check_wav(&[]).is_err());
        assert!(check_wav(b"ID3\x04 an mp3, long enough to have a header of the size of a wav file's...").is_err());
        let mut huge = crate::voice::silence_wav(1);
        huge.resize(MAX_AUDIO_BYTES + 1, 0);
        assert!(check_wav(&huge).is_err());
    }

    #[test]
    fn the_sample_is_read_in_the_language_of_the_voice() {
        assert_eq!(sample_for("af_heart"), SAMPLE);
        assert_eq!(sample_for("bm_george"), SAMPLE);
        assert!(sample_for("ff_siwis").starts_with("Bonjour"));
        assert!(sample_for("em_alex").starts_with("Hola"));
        assert_eq!(sample_for("en_US-lessac-medium"), SAMPLE, "other models' voices get the English one");
        assert_eq!(sample_for(""), SAMPLE);
        assert_eq!(sample_for("é"), SAMPLE);
    }

    #[test]
    fn kokoro_is_run_through_the_helper_and_a_program_gets_its_places_where_asked() {
        let dir = Path::new("home/voice");
        let out = Path::new("home/voice/tmp/a.wav");
        let cfg = clean(kokoro("af_heart")).unwrap();
        let (_, args) = command_line(&cfg, dir, "bf_emma", 1.25, out, None);
        assert!(args[0].ends_with(HELPER_NAME));
        assert_eq!(&args[1..], ["speak", "--model", "kokoro-v1.0", "--voice", "bf_emma", "--speed", "1.25", "--output", &out.to_string_lossy()]);

        let file = Path::new("home/voice/tmp/a.txt");
        let placed = SpeechConfig { kind: "command".into(), command: "p".into(), args: vec!["-f".into(), "{file}".into(), "--output_file={output}".into()], ..SpeechConfig::default() };
        let (_, args) = command_line(&placed, dir, "", 1.0, out, Some(file));
        assert_eq!(args, ["-f", &file.to_string_lossy(), &format!("--output_file={}", out.to_string_lossy())]);
    }

    #[test]
    fn a_model_that_is_not_downloaded_comes_with_the_command_to_get_it() {
        let cfg = clean(kokoro("af_heart")).unwrap();
        let said = missing_model(&cfg, Path::new("C:\\Users\\a\\.malleable-notes\\voice"));
        assert!(said.contains("download --model kokoro-v1.0") && said.contains(HELPER_NAME) && said.contains("python \""), "{said}");
        let private = SpeechConfig { command: "C:\\Users\\a b\\voice\\kokoro-env\\Scripts\\python.exe".into(), ..cfg };
        assert!(missing_model(&private, Path::new("x")).contains("python \"x"), "a path to Python is not typed as the command");
        assert_eq!(install_command("py", Path::new("h/k.py")), "py \"h/k.py\" install");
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
        let said = speak(&SpeechConfig::default(), dir.path(), "hello", &Options::default()).await.unwrap_err().to_string();
        assert_eq!(said, NOT_SET_UP);
    }

    /// A Python that can run the stand-in programs of these tests, if the computer has one.
    fn python() -> Option<PathBuf> {
        let python = resolve_command("python");
        let works = python.is_file() && std::process::Command::new(&python).args(["-c", "pass"]).output().map(|o| o.status.success()).unwrap_or(false);
        if !works {
            eprintln!("no Python here: the program is not run");
        }
        works.then_some(python)
    }

    /// A Python program that stands in for a text-to-speech program: it saves what it was given (on its
    /// standard input and as a file) in `seen`, then makes a WAV file the way `how` says.
    fn stand_in(dir: &Path, python: &Path, how: &str) -> SpeechConfig {
        let script = dir.join("say.py");
        std::fs::write(
            &script,
            r#"import sys, json, wave
text = sys.stdin.read()
seen = {"stdin": text, "argv": sys.argv[1:]}
for a in sys.argv[1:]:
    if a.endswith(".txt"):
        seen["file"] = open(a, encoding="utf-8").read()
json.dump(seen, open(sys.argv[1], "w", encoding="utf-8"))
how = sys.argv[2]
def wav(out):
    with wave.open(out, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(22050); w.writeframes(b"\x00\x00" * 2205)
if how == "file":
    wav(sys.argv[3])
elif how == "stdout":
    import io
    buf = io.BytesIO(); wav(buf); sys.stdout.buffer.write(buf.getvalue())
elif how == "nothing":
    pass
elif how == "fail":
    print("the voice file is missing", file=sys.stderr); sys.exit(4)
"#,
        )
        .unwrap();
        // The script's own arguments: where to save what it saw, how to answer, and for `file` where the
        // sound and the text go.
        let mut args = vec![script.to_string_lossy().into_owned(), dir.join("seen.json").to_string_lossy().into_owned(), how.to_string()];
        if how == "file" {
            args.extend(["{output}".to_string(), "{file}".to_string()]);
        }
        SpeechConfig { kind: "command".into(), label: "Stand-in".into(), command: python.to_string_lossy().into_owned(), args, ..SpeechConfig::default() }
    }

    #[tokio::test]
    async fn a_program_is_given_the_text_and_either_makes_the_file_or_prints_the_sound() {
        let Some(python) = python() else { return };
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("voice").join("tmp");

        let cfg = stand_in(dir.path(), &python, "file");
        let wav = work(&cfg, dir.path(), "Dear diary, today I wrote “a note”.", "", 1.0).await.unwrap();
        assert!(check_wav(&wav).is_ok());
        let seen: Value = serde_json::from_slice(&std::fs::read(dir.path().join("seen.json")).unwrap()).unwrap();
        assert_eq!(seen["stdin"], "Dear diary, today I wrote “a note”.", "the text arrives on standard input, whole");
        assert_eq!(seen["file"], seen["stdin"], "and as a file when the arguments ask for one");
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0, "the text and the sound are deleted once read");

        let cfg = stand_in(dir.path(), &python, "stdout");
        assert!(check_wav(&work(&cfg, dir.path(), "hi", "", 1.0).await.unwrap()).is_ok(), "with no {{output}} the program prints the sound");

        let said = work(&stand_in(dir.path(), &python, "nothing"), dir.path(), "hi", "", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("Stand-in"), "{said}");
        let said = work(&stand_in(dir.path(), &python, "fail"), dir.path(), "hi", "", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("code 4") && said.contains("the voice file is missing"), "{said}");
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0, "nothing is left behind after a failure either");
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_is_explained() {
        let _turn = ONE_AT_A_TIME.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let missing = SpeechConfig { kind: "command".into(), label: "Gone".into(), command: "definitely-not-a-program-xyz".into(), ..SpeechConfig::default() };
        let said = work(&missing, dir.path(), "hi", "", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("couldn't start"), "{said}");
        let bad = test(SpeechConfig { kind: "command".into(), command: "definitely-not-a-program-xyz".into(), ..SpeechConfig::default() }, dir.path()).await;
        assert!(!bad.ok && bad.audio.is_none() && bad.message.starts_with("Couldn't start") && bad.message.ends_with(['.', '?']), "{bad:?}");
        assert!(!test(SpeechConfig::default(), dir.path()).await.ok);
    }

    /// A script that stands in for the helper under another name, and ends with `code`.
    fn exits_with(dir: &Path, code: i32) -> String {
        let (name, body) = if cfg!(windows) { ("fake.cmd", format!("@echo off\r\necho nothing here 1>&2\r\nexit /b {code}\r\n")) } else { ("fake.sh", format!("#!/bin/sh\necho nothing here >&2\nexit {code}\n")) };
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn the_helper_saying_the_model_is_missing_becomes_the_command_to_get_it() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = SpeechConfig { command: exits_with(dir.path(), EXIT_NO_MODEL), ..clean(kokoro("af_heart")).unwrap() };
        let said = work(&cfg, dir.path(), "hi", "af_heart", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("not on this computer yet") && said.contains("download --model kokoro-v1.0"), "{said}");
        let cfg = SpeechConfig { command: exits_with(dir.path(), 3), ..cfg };
        let said = work(&cfg, dir.path(), "hi", "af_heart", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("code 3") && said.contains("nothing here"), "{said}");
    }

    /// A speech server of the kind speaches or Kokoro-FastAPI is: it keeps what it was sent and answers
    /// with `reply`.
    async fn fake_server(status: u16, reply: Vec<u8>) -> (String, Arc<Mutex<Vec<Value>>>) {
        use axum::{extract::Json, http::StatusCode, routing::{get, post}, Router};
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        let app = Router::new()
            .route(
                "/v1/audio/speech",
                post(move |Json(body): Json<Value>| {
                    let kept = kept.clone();
                    let reply = reply.clone();
                    async move {
                        kept.lock().unwrap().push(body);
                        (StatusCode::from_u16(status).unwrap(), reply)
                    }
                }),
            )
            .route("/v1/audio/voices", get(|| async { Json(json!({ "voices": ["af_heart", { "id": "bm_george" }, "not a voice!?;", { "name": "bf_emma" }] })) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (address, seen)
    }

    #[tokio::test]
    async fn a_server_gets_the_text_the_model_the_voice_and_the_speed_and_answers_with_a_wav_file() {
        let _turn = ONE_AT_A_TIME.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let (address, seen) = fake_server(200, crate::voice::silence_wav(1)).await;
        let cfg = clean(server(&address)).unwrap();
        let wav = speak(&cfg, dir.path(), "  Read me.  ", &Options { voice: Some("bm_george".into()), speed: Some(1.5) }).await.unwrap();
        assert!(check_wav(&wav).is_ok());
        let body = seen.lock().unwrap()[0].clone();
        assert_eq!(body, json!({ "model": "kokoro", "input": "Read me.", "voice": "bm_george", "response_format": "wav", "speed": 1.5 }));
    }

    #[tokio::test]
    async fn a_server_that_refuses_or_answers_oddly_is_explained() {
        let dir = tempfile::tempdir().unwrap();
        let (address, _) = fake_server(404, b"model 'kokoro' not found".to_vec()).await;
        let said = work(&clean(server(&address)).unwrap(), dir.path(), "hi", "af_heart", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("404") && said.contains("model 'kokoro' not found"), "{said}");
        let (address, _) = fake_server(200, b"ID3 an mp3 file and not a wav file at all, long enough for a header".to_vec()).await;
        let said = work(&clean(server(&address)).unwrap(), dir.path(), "hi", "af_heart", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("not a WAV file") && said.contains("WAV"), "{said}");
        // Nothing is listening there.
        let said = work(&clean(server("http://127.0.0.1:9")).unwrap(), dir.path(), "hi", "af_heart", 1.0).await.unwrap_err().to_string();
        assert!(said.contains("Couldn't reach"), "{said}");
    }

    #[tokio::test]
    async fn the_voices_of_a_server_are_listed_when_it_says_them_and_only_plain_names_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (address, _) = fake_server(200, vec![]).await;
        let names = voices(&clean(server(&address)).unwrap(), dir.path()).await;
        assert_eq!(names, ["af_heart", "bm_george", "bf_emma"], "an object's id or name counts, an odd name does not");
        // A server that does not say, or does not answer, gives an empty list rather than an error.
        let none = voices(&clean(server("http://127.0.0.1:9")).unwrap(), dir.path()).await;
        assert!(none.is_empty());
        let program = clean(SpeechConfig { kind: "command".into(), command: "piper".into(), ..SpeechConfig::default() }).unwrap();
        assert!(voices(&program, dir.path()).await.is_empty());
    }

    #[tokio::test]
    async fn the_test_hands_back_what_it_sounded_like_and_says_in_a_sentence_when_it_cannot() {
        let _turn = ONE_AT_A_TIME.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let (address, seen) = fake_server(200, crate::voice::silence_wav(1)).await;
        let ok = test(server(&address), dir.path()).await;
        assert!(ok.ok && ok.message.starts_with("It works."), "{ok:?}");
        let wav = base64::engine::general_purpose::STANDARD.decode(ok.audio.unwrap()).unwrap();
        assert!(check_wav(&wav).is_ok());
        assert_eq!(seen.lock().unwrap()[0]["input"], SAMPLE);
        let off = test(server("https://api.openai.com"), dir.path()).await;
        assert!(!off.ok && off.audio.is_none() && off.message.ends_with('.'), "{off:?}");
    }

    #[test]
    fn a_second_text_has_to_wait_for_the_first() {
        let turn = Semaphore::new(1);
        let first = take_turn(&turn).unwrap();
        let said = take_turn(&turn).unwrap_err().to_string();
        assert!(said.contains("still being read"), "{said}");
        drop(first);
        assert!(take_turn(&turn).is_ok(), "the next one may go when the first is done");
    }

    // ------------------------------------------------------------ the helper itself

    /// The helper is Python, and `kokoro_onnx` is a package a test can't ask for. A stand-in with the same
    /// way of being used (`Kokoro(model, voices).create(text, voice=, speed=, lang=)`) lets the helper be
    /// run for real: what it lists, what it refuses, the language it picks and the file it writes.
    #[test]
    fn the_helper_lists_reads_and_refuses_as_it_should() {
        let Some(python) = python() else { return };
        if !std::process::Command::new(&python).args(["-c", "import numpy"]).output().map(|o| o.status.success()).unwrap_or(false) {
            eprintln!("no numpy here: the helper is not run");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("kokoro_onnx.py"),
            r#"import json, os
class Kokoro:
    def __init__(self, model, voices):
        self.model = model
    def create(self, text, voice, speed, lang):
        with open(os.path.join(os.path.dirname(self.model), "asked.json"), "w") as f:
            json.dump({"text": text, "voice": voice, "speed": speed, "lang": lang}, f)
        return [0.25] * 2400 + [2.0] * 10, 24000
"#,
        )
        .unwrap();
        let helper = root.join(HELPER_NAME);
        std::fs::write(&helper, HELPER).unwrap();
        let models = root.join("kokoro");
        std::fs::create_dir(&models).unwrap();
        std::fs::write(models.join("kokoro-v1.0.onnx"), b"not a model").unwrap();
        let made = std::process::Command::new(&python)
            .args(["-c", "import zipfile,sys; z=zipfile.ZipFile(sys.argv[1],'w'); [z.writestr(n+'.npy', b'x') for n in ['af_heart','bf_emma','ff_siwis','jf_alpha','zm_yunxi']]; z.close()"])
            .arg(models.join("voices-v1.0.bin"))
            .output()
            .unwrap();
        assert!(made.status.success());

        let run = |args: &[&str], input: &str| {
            use std::io::Write;
            let mut child = std::process::Command::new(&python)
                .arg(&helper)
                .args(args)
                .env("PYTHONPATH", root)
                .env("PYTHONIOENCODING", "utf-8")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
            let done = child.wait_with_output().unwrap();
            (done.status.code(), String::from_utf8_lossy(&done.stdout).trim().to_string(), String::from_utf8_lossy(&done.stderr).trim().to_string())
        };

        // What is on offer: the voices of languages the app can read in, and which models are here.
        let (code, said, _) = run(&["voices"], "");
        assert_eq!((code, said.as_str()), (Some(0), r#"["af_heart", "bf_emma", "ff_siwis"]"#), "Japanese and Mandarin are left out");
        let (code, said, _) = run(&["check"], "");
        let info: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(code, Some(0));
        assert_eq!(info["installed"], true);
        assert_eq!(info["voices"], json!(["af_heart", "bf_emma", "ff_siwis"]));
        assert_eq!(info["models"][0]["name"], "kokoro-v1.0");
        assert_eq!((info["models"][0]["downloaded"].clone(), info["models"][1]["downloaded"].clone()), (json!(true), json!(false)));

        // Reading: the text arrives whole, the language follows the voice, and a WAV file is written.
        let out = root.join("said.wav");
        let out_arg = out.to_string_lossy().into_owned();
        let (code, _, said) = run(&["speak", "--model", "kokoro-v1.0", "--voice", "bf_emma", "--speed", "1.25", "--output", &out_arg], "  Hello there.\nSecond line.  ");
        assert_eq!((code, said.as_str()), (Some(0), ""));
        let asked: Value = serde_json::from_slice(&std::fs::read(models.join("asked.json")).unwrap()).unwrap();
        assert_eq!(asked, json!({ "text": "Hello there.\nSecond line.", "voice": "bf_emma", "speed": 1.25, "lang": "en-gb" }));
        let wav = std::fs::read(&out).unwrap();
        assert!(check_wav(&wav).is_ok());
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24_000, "the model's own rate is kept");
        assert_eq!(wav.len(), 44 + (2400 + 10) * 2);
        assert_eq!(i16::from_le_bytes(wav[wav.len() - 2..].try_into().unwrap()), 32767, "a sample above full scale is held there, not wrapped");
        let (_, _, _) = run(&["speak", "--model", "kokoro-v1.0", "--voice", "ff_siwis", "--output", &out_arg], "Bonjour");
        let asked: Value = serde_json::from_slice(&std::fs::read(models.join("asked.json")).unwrap()).unwrap();
        assert_eq!(asked["lang"], "fr-fr");

        // Refusals, each with its own status so the app can say the right thing.
        let refused = |args: &[&str], input: &str| run(args, input).0;
        assert_eq!(refused(&["speak", "--model", "kokoro-v1.0", "--voice", "nope", "--output", &out_arg], "hi"), Some(3), "a voice that is not there");
        assert_eq!(refused(&["speak", "--model", "kokoro-v1.0", "--voice", "jf_alpha", "--output", &out_arg], "hi"), Some(3), "a language it can't read yet");
        assert_eq!(refused(&["speak", "--model", "kokoro-v1.0.int8", "--voice", "af_heart", "--output", &out_arg], "hi"), Some(2), "a model that is not downloaded");
        assert_eq!(refused(&["speak", "--model", "kokoro-v9", "--voice", "af_heart", "--output", &out_arg], "hi"), Some(1), "a model it doesn't know");
        assert_eq!(refused(&["speak", "--model", "kokoro-v1.0", "--voice", "af_heart", "--speed", "3", "--output", &out_arg], "hi"), Some(1));
        assert_eq!(refused(&["speak", "--model", "kokoro-v1.0", "--voice", "af_heart", "--output", &out_arg], "   "), Some(1), "no text");
    }

    /// What is fetched has to be the file this app expects. A server of the test's own stands in for
    /// GitHub, so the helper is shown a file that is not the one it knows.
    #[tokio::test]
    async fn a_download_that_is_not_the_expected_file_is_not_kept() {
        let Some(python) = python() else { return };
        use axum::{routing::get, Router};
        let app = Router::new().route("/{*file}", get(|| async { vec![b'x'; 5000] }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join(HELPER_NAME);
        std::fs::write(&helper, HELPER).unwrap();
        let done = tokio::process::Command::new(&python)
            .arg(&helper)
            .arg("download")
            .env("MALLEABLE_KOKORO_RELEASE", &address)
            .env("PYTHONIOENCODING", "utf-8")
            .output()
            .await
            .unwrap();
        assert_eq!(done.status.code(), Some(1));
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains("not the file this app expects"), "{said}");
        let left: Vec<_> = std::fs::read_dir(dir.path().join("kokoro")).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        assert!(left.is_empty(), "nothing is kept, not even a part: {left:?}");
    }

    #[test]
    fn errors_become_sentences_the_same_way_as_for_dictation() {
        assert_eq!(sentence("couldn't start x: nope"), "Couldn't start x: nope.");
    }
}
