//! Network and machine probes used by the setup window: list a provider's
//! models, test a connection with a readable verdict, and detect what is
//! already available on this computer (Ollama, LM Studio, agent CLIs, keys).

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};

use super::{normalize_for, TEMPLATES};
use crate::acp::process::resolve_command;
use crate::config::{Protocol, DEFAULT_OLLAMA_CONTEXT};

const OLLAMA_URL: &str = "http://127.0.0.1:11434";
const LMSTUDIO_URL: &str = "http://127.0.0.1:1234";

/// True for localhost / loopback addresses.
pub fn is_local(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| h == "localhost" || h == "127.0.0.1" || h == "[::1]" || h == "::1")
}

/// A client for talking to `base_url`. Loopback targets bypass any system
/// proxy; there is no overall timeout because local models can be slow to load
/// and streamed replies are long-lived (callers set per-request timeouts).
pub fn http_client(base_url: &str) -> Result<Client> {
    let mut b = Client::builder()
        .user_agent(concat!("malleable-notes/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        // A model may be silent while it loads, but never for ten minutes.
        .read_timeout(Duration::from_secs(600));
    if is_local(base_url) {
        b = b.no_proxy();
    }
    Ok(b.build()?)
}

fn host_of(base: &str) -> String {
    reqwest::Url::parse(base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| base.to_string())
}

/// A sentence a non-programmer can act on for a failed request.
pub fn describe_send_error(e: &reqwest::Error, base: &str) -> String {
    let host = host_of(base);
    if e.is_timeout() {
        return format!("{host} took too long to answer. If this is a local model it may still be loading; try again in a moment.");
    }
    if e.is_connect() {
        return if is_local(base) {
            format!("Couldn't reach {host}. Is the server running? (Start it, then try again.)")
        } else {
            format!("Couldn't connect to {host}. Check your internet connection and the address.")
        };
    }
    format!("The request to {host} failed: {e}")
}

fn error_message(body: &str) -> String {
    let from_json = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        let e = &v["error"];
        e["message"]
            .as_str()
            .or_else(|| e.as_str())
            .or_else(|| v["message"].as_str())
            .map(str::to_string)
    });
    let text = from_json.unwrap_or_else(|| body.trim().to_string());
    let mut out: String = text.chars().take(300).collect();
    if text.chars().count() > 300 {
        out.push('…');
    }
    out
}

/// Providers answer 400 when the model can't do tool calling.
pub fn is_tools_unsupported(status: u16, body: &str) -> bool {
    if !(400..500).contains(&status) {
        return false;
    }
    let b = body.to_ascii_lowercase();
    b.contains("tool") && (b.contains("support") || b.contains("not available") || b.contains("invalid"))
}

/// A readable explanation for an unsuccessful HTTP status.
pub fn describe_http_error(status: u16, body: &str, base: &str, model: &str) -> String {
    let msg = error_message(body);
    let tail = if msg.is_empty() { String::new() } else { format!(" The service said: {msg}") };
    if is_tools_unsupported(status, body) {
        return format!(
            "{} can't use tools, and this app needs tools to edit its own interface. Choose a different model.{tail}",
            if model.is_empty() { "This model" } else { model }
        );
    }
    match status {
        401 | 403 => format!("The service rejected the API key (HTTP {status}). Check that the key is right and has access to this model.{tail}"),
        404 if is_local(base) && !model.is_empty() => format!(
            "Not found (HTTP 404). The model \"{model}\" may not be installed. In a terminal run: ollama pull {model}"
        ),
        404 => format!("Not found (HTTP 404). Check the address (it usually ends in /v1) and the model name.{tail}"),
        429 => format!("The service is rate-limiting you or the account is out of credit (HTTP 429).{tail}"),
        500..=599 => format!("The service had a problem (HTTP {status}).{tail}"),
        _ => format!("HTTP {status}.{tail}"),
    }
}

/// Model ids from a `/models` reply (OpenAI-style `data[].id`, a bare array,
/// or Gemini/Ollama-style `models[].name`).
pub fn parse_models(body: &str) -> Result<Vec<String>> {
    let v: Value = serde_json::from_str(body).map_err(|_| anyhow!("the service didn't return a model list"))?;
    let items = v["data"]
        .as_array()
        .or_else(|| v["models"].as_array())
        .or_else(|| v.as_array())
        .ok_or_else(|| anyhow!("the service didn't return a model list"))?;
    let mut ids: Vec<String> = items
        .iter()
        .filter_map(|m| {
            m["id"]
                .as_str()
                .or_else(|| m["name"].as_str())
                .or_else(|| m.as_str())
                .map(|s| s.strip_prefix("models/").unwrap_or(s).to_string())
        })
        .collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub async fn list_models(protocol: Protocol, base_url: &str, key: Option<&str>) -> Result<Vec<String>> {
    let base = normalize_for(protocol, base_url);
    let client = http_client(&base)?;
    let path = match protocol {
        Protocol::Openai => "/models",
        Protocol::Ollama => "/api/tags",
    };
    let mut req = client.get(format!("{base}{path}")).timeout(Duration::from_secs(15));
    if let Some(k) = key {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| anyhow!(describe_send_error(&e, &base)))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("{}", describe_http_error(status.as_u16(), &body, &base, ""));
    }
    parse_models(&body)
}

/// An installed Ollama model and what it says it can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaModel {
    pub name: String,
    /// Whether it can call tools; `None` when the server wouldn't say.
    pub tools: Option<bool>,
    /// Whether it can think before answering (the `thinking` capability).
    pub thinking: bool,
    /// Whether it can see images (the `vision` capability); `None` when the server wouldn't say.
    pub vision: Option<bool>,
}

/// Every model installed on an Ollama server and what each can do, for the AI panel's model
/// and thinking pickers. One quick `/api/show` per model, all at once; a model that doesn't
/// answer is kept with nothing known about it.
pub async fn ollama_models(base_url: &str, key: Option<&str>) -> Result<Vec<OllamaModel>> {
    let base = normalize_for(Protocol::Ollama, base_url);
    let names = list_models(Protocol::Ollama, &base, key).await?;
    let client = http_client(&base)?;
    let shows = names.iter().take(40).map(|name| {
        let (client, base, name) = (client.clone(), base.clone(), name.clone());
        async move {
            let caps = async {
                let mut req = client
                    .post(format!("{base}/api/show"))
                    .timeout(Duration::from_secs(3))
                    .json(&json!({ "model": name }));
                if let Some(k) = key {
                    req = req.bearer_auth(k);
                }
                let v: Value = req.send().await.ok()?.json().await.ok()?;
                Some(v["capabilities"].as_array()?.iter().filter_map(|c| c.as_str().map(str::to_string)).collect::<Vec<_>>())
            }
            .await;
            OllamaModel {
                tools: caps.as_ref().map(|c| c.iter().any(|c| c == "tools")),
                thinking: caps.as_ref().is_some_and(|c| c.iter().any(|c| c == "thinking")),
                vision: caps.as_ref().map(|c| c.iter().any(|c| c == "vision")),
                name,
            }
        }
    });
    let mut out = futures::future::join_all(shows).await;
    out.extend(names.iter().skip(40).map(|name| OllamaModel { name: name.clone(), tools: None, thinking: false, vision: None }));
    Ok(out)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct TestOutcome {
    pub ok: bool,
    pub message: String,
    /// `Some(false)` when the model was refused because it can't use tools.
    pub tools_ok: Option<bool>,
}

/// Send one small chat request (carrying a tool definition, as real use will)
/// and report whether it worked.
pub async fn test_chat(
    protocol: Protocol,
    base_url: &str,
    model: &str,
    key: Option<&str>,
    context_length: u32,
) -> TestOutcome {
    let fail = |message: String, tools_ok| TestOutcome { ok: false, message, tools_ok };
    let base = normalize_for(protocol, base_url);
    if model.trim().is_empty() {
        return fail("Choose a model first.".into(), None);
    }
    let client = match http_client(&base) {
        Ok(c) => c,
        Err(e) => return fail(format!("{e:#}"), None),
    };
    let tool = json!({
        "type": "function",
        "function": {
            "name": "noop",
            "description": "Does nothing.",
            "parameters": { "type": "object", "properties": {} }
        }
    });
    let messages = json!([{ "role": "user", "content": "Reply with the single word: ready" }]);
    let (path, body) = match protocol {
        Protocol::Openai => (
            "/chat/completions",
            json!({ "model": model, "messages": messages, "tools": [tool], "stream": false }),
        ),
        Protocol::Ollama => (
            "/api/chat",
            json!({
                "model": model, "messages": messages, "tools": [tool], "stream": false,
                "options": { "num_ctx": if context_length == 0 { DEFAULT_OLLAMA_CONTEXT } else { context_length } }
            }),
        ),
    };
    let mut req = client
        .post(format!("{base}{path}"))
        .timeout(Duration::from_secs(180))
        .json(&body);
    if let Some(k) = key {
        req = req.bearer_auth(k);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return fail(describe_send_error(&e, &base), None),
    };
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let unsupported = is_tools_unsupported(status.as_u16(), &text);
        return fail(
            describe_http_error(status.as_u16(), &text, &base, model),
            unsupported.then_some(false),
        );
    }
    let well_formed = match (protocol, serde_json::from_str::<Value>(&text)) {
        (Protocol::Openai, Ok(v)) => v["choices"].is_array(),
        (Protocol::Ollama, Ok(v)) => v["message"].is_object(),
        (_, Err(_)) => false,
    };
    if well_formed {
        TestOutcome { ok: true, message: format!("Connected. {model} answered."), tools_ok: Some(true) }
    } else {
        fail(
            match protocol {
                Protocol::Openai => "The service answered, but not in the OpenAI chat format. Is the address right (it usually ends in /v1)?",
                Protocol::Ollama => "The server answered, but it doesn't look like Ollama. Is the address right (usually http://localhost:11434)?",
            }
            .into(),
            None,
        )
    }
}

// ---------------------------------------------------------------- detection

#[derive(Debug, Serialize, Default, PartialEq)]
pub struct LocalModel {
    pub name: String,
    /// Whether the model advertises tool support (`None` = unknown).
    pub tools: Option<bool>,
    /// Ollama only: it runs on Ollama's servers, not this computer, though it is reached through
    /// the local server (see [`is_cloud_entry`]).
    pub cloud: bool,
}

/// Whether a model's name marks it as one of Ollama's cloud models (`…:cloud`, `…-cloud`).
pub fn is_cloud_name(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase(); // Ollama ignores case in names
    name.ends_with(":cloud") || name.ends_with("-cloud")
}

/// Whether an entry of Ollama's `/api/tags`, or its answer to `/api/show`, is a model that runs
/// elsewhere: the local server lists it and passes requests on. Ollama says so (`remote_host`,
/// `remote_model`); so does the name.
fn is_cloud_entry(entry: &Value) -> bool {
    let filled = |key: &str| entry[key].as_str().is_some_and(|s| !s.is_empty());
    filled("remote_host") || filled("remote_model") || is_cloud_name(entry["name"].as_str().unwrap_or_default())
}

/// Whether `model` at `base_url` runs on this computer, so that giving it the text of the notes
/// sends the text nowhere. A local address is not enough: Ollama passes requests for its cloud
/// models on to its own servers. A copy of one can have any name, so a local server is asked.
///
/// When Ollama's own protocol is in use and it can't say, the answer is no. Other local servers
/// (LM Studio and the like) don't have the question, and no cloud models either.
pub async fn runs_on_this_computer(protocol: Protocol, base_url: &str, model: &str) -> bool {
    if !is_local(base_url) || is_cloud_name(model) {
        return false;
    }
    // Ollama's native API is at the server's root, also when it is used through `/v1`.
    let root = normalize_for(Protocol::Ollama, base_url);
    let show = async {
        let response = http_client(base_url)
            .ok()?
            .post(format!("{root}/api/show"))
            .timeout(Duration::from_secs(5))
            .json(&json!({ "model": model }))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.json::<Value>().await.ok()
    };
    match show.await {
        Some(answer) => !is_cloud_entry(&answer),
        None => protocol != Protocol::Ollama,
    }
}

#[derive(Debug, Serialize, Default)]
pub struct LocalServer {
    pub running: bool,
    pub installed: bool,
    pub base_url: String,
    pub models: Vec<LocalModel>,
}

#[derive(Debug, Serialize)]
pub struct CliInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub found: bool,
    /// What is missing when not found, for example "claude".
    pub missing: Option<String>,
    pub install_hint: &'static str,
}

#[derive(Debug, Serialize)]
pub struct EnvKey {
    pub template: &'static str,
    pub env: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Detection {
    pub ollama: LocalServer,
    pub lmstudio: LocalServer,
    pub clis: Vec<CliInfo>,
    pub env_keys: Vec<EnvKey>,
}

fn on_path(cmd: &str) -> bool {
    resolve_command(cmd).is_file()
}

/// Order models: tool-capable first, unknown next, known-incapable last.
fn sort_models(models: &mut [LocalModel]) {
    let rank = |m: &LocalModel| match m.tools {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    };
    models.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name)));
}

async fn detect_ollama() -> LocalServer {
    let mut out = LocalServer {
        installed: on_path("ollama"),
        base_url: TEMPLATES[0].base_url.to_string(),
        ..Default::default()
    };
    let Ok(client) = http_client(OLLAMA_URL) else { return out };
    let tags = client
        .get(format!("{OLLAMA_URL}/api/tags"))
        .timeout(Duration::from_millis(1500))
        .send()
        .await;
    let Ok(resp) = tags else { return out };
    let Ok(v) = resp.json::<Value>().await else { return out };
    out.running = true;
    // Each model's name, and whether it is one that runs on Ollama's servers.
    let found: Vec<(String, bool)> = v["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["name"].as_str().map(|n| (n.to_string(), is_cloud_entry(m)))).collect())
        .unwrap_or_default();
    // Ask each model what it can do, so models that can't use tools are flagged.
    let shows = found.iter().take(40).map(|(name, cloud)| {
        let client = client.clone();
        let (name, cloud) = (name.clone(), *cloud);
        async move {
            let tools = async {
                let r = client
                    .post(format!("{OLLAMA_URL}/api/show"))
                    .timeout(Duration::from_secs(3))
                    .json(&json!({ "model": name }))
                    .send()
                    .await
                    .ok()?;
                let v: Value = r.json().await.ok()?;
                let caps = v["capabilities"].as_array()?;
                Some(caps.iter().any(|c| c.as_str() == Some("tools")))
            }
            .await;
            LocalModel { name, tools, cloud }
        }
    });
    out.models = futures::future::join_all(shows).await;
    for (name, cloud) in found.iter().skip(40) {
        out.models.push(LocalModel { name: name.clone(), tools: None, cloud: *cloud });
    }
    sort_models(&mut out.models);
    out
}

async fn detect_lmstudio() -> LocalServer {
    let mut out = LocalServer {
        base_url: TEMPLATES[1].base_url.to_string(),
        ..Default::default()
    };
    let Ok(client) = http_client(LMSTUDIO_URL) else { return out };
    let resp = client
        .get(format!("{LMSTUDIO_URL}/v1/models"))
        .timeout(Duration::from_millis(1500))
        .send()
        .await;
    let Ok(resp) = resp else { return out };
    let Ok(body) = resp.text().await else { return out };
    if let Ok(ids) = parse_models(&body) {
        out.running = true;
        out.models = ids.into_iter().map(|name| LocalModel { name, tools: None, cloud: false }).collect();
    }
    out
}

fn detect_clis() -> Vec<CliInfo> {
    let check = |id, label, needs: &[&'static str], hint| {
        let missing = needs.iter().find(|c| !on_path(c)).map(|c| c.to_string());
        CliInfo { id, label, found: missing.is_none(), missing, install_hint: hint }
    };
    vec![
        check("claude", "Claude Code", &["claude", "npx"], "npm install -g @anthropic-ai/claude-code"),
        check("gemini", "Gemini CLI", &["gemini"], "npm install -g @google/gemini-cli"),
        check("codex", "Codex CLI", &["codex", "npx"], "npm install -g @openai/codex"),
    ]
}

fn detect_env_keys() -> Vec<EnvKey> {
    TEMPLATES
        .iter()
        .filter(|t| !t.key_env.is_empty())
        .filter(|t| std::env::var(t.key_env).is_ok_and(|v| !v.trim().is_empty()))
        .map(|t| EnvKey { template: t.id, env: t.key_env })
        .collect()
}

pub async fn detect() -> Detection {
    let (ollama, lmstudio) = tokio::join!(detect_ollama(), detect_lmstudio());
    Detection {
        ollama,
        lmstudio,
        clis: detect_clis(),
        env_keys: detect_env_keys(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_detection() {
        for yes in ["http://localhost:11434/v1", "http://127.0.0.1:1234", "http://[::1]:8080/v1"] {
            assert!(is_local(yes), "{yes}");
        }
        for no in ["https://api.openai.com/v1", "http://localhost.evil.com/v1", "not a url"] {
            assert!(!is_local(no), "{no}");
        }
    }

    #[test]
    fn parses_model_lists_from_common_shapes() {
        let openai = r#"{"object":"list","data":[{"id":"b-model"},{"id":"a-model"},{"id":"a-model"}]}"#;
        assert_eq!(parse_models(openai).unwrap(), ["a-model", "b-model"]);
        let gemini = r#"{"models":[{"name":"models/gemini-x"}]}"#;
        assert_eq!(parse_models(gemini).unwrap(), ["gemini-x"]);
        assert_eq!(parse_models(r#"["m1","m2"]"#).unwrap(), ["m1", "m2"]);
        assert!(parse_models("<html>").is_err());
        assert!(parse_models(r#"{"ok":true}"#).is_err());
    }

    #[test]
    fn errors_are_readable() {
        let key = describe_http_error(401, r#"{"error":{"message":"Incorrect API key"}}"#, "https://api.openai.com/v1", "gpt");
        assert!(key.contains("rejected the API key") && key.contains("Incorrect API key"), "{key}");

        let pull = describe_http_error(404, r#"{"error":{"message":"model not found"}}"#, "http://localhost:11434/v1", "qwen3");
        assert!(pull.contains("ollama pull qwen3"), "{pull}");
        let remote404 = describe_http_error(404, "", "https://example.com/v1", "m");
        assert!(remote404.contains("/v1"), "{remote404}");

        let tools = describe_http_error(400, r#"{"error":{"message":"registry.ollama.ai/x does not support tools"}}"#, "http://localhost:11434/v1", "x");
        assert!(tools.contains("can't use tools"), "{tools}");
        assert!(is_tools_unsupported(400, "model does not support tools"));
        assert!(!is_tools_unsupported(500, "model does not support tools"));
        assert!(!is_tools_unsupported(400, "bad request"));

        assert!(describe_http_error(429, "", "https://x/v1", "m").contains("rate-limiting"));
        assert!(describe_http_error(503, "overloaded", "https://x/v1", "m").contains("overloaded"));
    }

    #[test]
    fn models_that_run_on_ollamas_servers_are_recognised() {
        for cloud in [
            json!({ "name": "gemma4:cloud" }),
            json!({ "name": "gpt-oss:120b-cloud" }),
            // Renamed: only the server's own marks are left.
            json!({ "name": "mine:latest", "remote_host": "https://ollama.com:443" }),
            json!({ "name": "mine:latest", "remote_model": "gpt-oss:120b" }),
        ] {
            assert!(is_cloud_entry(&cloud), "{cloud}");
        }
        for local in [
            json!({ "name": "qwen3.5:9b" }),
            json!({ "name": "cloudy-model:latest" }),
            json!({ "name": "qwen3.5:9b", "remote_host": "", "remote_model": "" }),
        ] {
            assert!(!is_cloud_entry(&local), "{local}");
        }
    }

    #[test]
    fn tool_capable_models_sort_first() {
        let model = |name: &str, tools| LocalModel { name: name.into(), tools, cloud: false };
        let mut m = vec![
            model("z-chat", Some(false)),
            model("b-unknown", None),
            model("c-tools", Some(true)),
            model("a-tools", Some(true)),
        ];
        sort_models(&mut m);
        let names: Vec<_> = m.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["a-tools", "c-tools", "b-unknown", "z-chat"]);
    }
}
