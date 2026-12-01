//! The built-in agent end to end: a scripted fake model server (OpenAI-style
//! SSE and Ollama-style NDJSON) drives the app's real MCP tools in-process,
//! and the setup window's probes are exercised against the same fakes.

mod common;

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use malleable_notes_lib::ai::chat::{ChatSession, Event};
use malleable_notes_lib::ai::probe;
use malleable_notes_lib::ai::ResolvedApi;
use malleable_notes_lib::config::Protocol;
use serde_json::{json, Value};

#[derive(Default)]
struct Mock {
    requests: Mutex<Vec<Value>>,
    auth: Mutex<Vec<String>>,
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://127.0.0.1:{port}")
}

fn api(base_url: String, protocol: Protocol, key: Option<&str>) -> ResolvedApi {
    ResolvedApi {
        name: "mock".into(),
        label: "Mock".into(),
        base_url,
        model: "mock-model".into(),
        protocol,
        context_length: 16384,
        api_key: key.map(str::to_string),
    }
}

fn has_tool_result(body: &Value) -> bool {
    body["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool")
}

fn sse(chunks: &[Value]) -> String {
    let mut out: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    out.push_str("data: [DONE]\n\n");
    out
}

async fn openai_chat(State(m): State<Arc<Mock>>, headers: HeaderMap, Json(body): Json<Value>) -> impl IntoResponse {
    m.auth
        .lock()
        .unwrap()
        .push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
    let second = has_tool_result(&body);
    m.requests.lock().unwrap().push(body);
    let text = if !second {
        let args = json!({"path": "features/hello/hello.js", "content": "// hello\n", "summary": "Add hello"}).to_string();
        let (a, b) = args.split_at(20); // arguments arrive in fragments
        sse(&[
            json!({"choices": [{"delta": {"role": "assistant", "content": "On it. "}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "ui_write_file", "arguments": a}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": b}}]}}]}),
        ])
    } else {
        sse(&[json!({"choices": [{"delta": {"content": "Added the hello feature."}}]})])
    };
    ([(header::CONTENT_TYPE, "text/event-stream")], text)
}

fn collector() -> (Arc<Mutex<Vec<Event>>>, impl Fn(Event) + Send + Sync) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let l = log.clone();
    (log, move |e| l.lock().unwrap().push(e))
}

#[tokio::test(flavor = "multi_thread")]
async fn openai_agent_edits_the_ui_through_the_real_tools() {
    let app = common::test_app().await;
    let mock = Arc::new(Mock::default());
    let base = serve(Router::new().route("/v1/chat/completions", post(openai_chat)).with_state(mock.clone())).await;

    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, Some("test-key")))
        .await
        .unwrap();
    let (log, emit) = collector();
    session.turn("Add a hello feature", &emit).await.unwrap();

    // The model's tool call really changed the UI.
    assert_eq!(std::fs::read_to_string(app.state.ui_dir().join("features/hello/hello.js")).unwrap(), "// hello\n");

    let events = log.lock().unwrap().clone();
    assert_eq!(events[0], Event::Text("On it. ".into()));
    assert!(matches!(&events[1], Event::ToolStart { title, .. } if title == "ui_write_file features/hello/hello.js"), "{events:?}");
    assert!(matches!(&events[2], Event::ToolEnd { ok: true, .. }), "{events:?}");
    assert_eq!(events[3], Event::Text("Added the hello feature.".into()));

    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "one model call for the tool call, one for the answer");
    assert!(mock.auth.lock().unwrap().iter().all(|a| a == "Bearer test-key"));

    // First request: system prompt with the contract, and the app's tools in plain-schema form.
    let first = &requests[0];
    assert_eq!(first["stream"], true);
    assert_eq!(first["messages"][0]["role"], "system");
    let system = first["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("Malleable Notes") && system.contains("FEATURES.md"));
    let tools = first["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 12);
    for t in tools {
        let schema = t["function"]["parameters"].to_string();
        assert!(!schema.contains("$schema") && !schema.contains("\"format\""), "schema not simplified: {schema}");
    }

    // Second request: the tool result is in the history, housekeeping nudge included.
    let tool_msg = requests[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(tool_msg["role"], "tool");
    assert_eq!(tool_msg["tool_call_id"], "call_1");
    let content = tool_msg["content"].as_str().unwrap();
    assert!(content.starts_with("Success: UI reloaded cleanly."), "{content}");
    assert!(content.contains("no entry for features/hello/"), "{content}");
    // The assistant turn is stored with valid JSON arguments.
    let assistant = requests[1]["messages"].as_array().unwrap().iter().rev().find(|m| m["role"] == "assistant").unwrap().clone();
    let args: Value = serde_json::from_str(assistant["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(args["path"], "features/hello/hello.js");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_tool_call_is_reported_back_to_the_model() {
    let app = common::test_app().await;
    let mock = Arc::new(Mock::default());
    async fn handler(State(m): State<Arc<Mock>>, Json(body): Json<Value>) -> impl IntoResponse {
        let second = has_tool_result(&body);
        m.requests.lock().unwrap().push(body);
        let text = if !second {
            // Escapes the UI folder: the app must refuse.
            sse(&[json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c", "function": {"name": "ui_read_file", "arguments": "{\"path\":\"../secret.txt\"}"}}]}}]})])
        } else {
            sse(&[json!({"choices": [{"delta": {"content": "Sorry, I can't."}}]})])
        };
        ([(header::CONTENT_TYPE, "text/event-stream")], text)
    }
    let base = serve(Router::new().route("/v1/chat/completions", post(handler)).with_state(mock.clone())).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, None)).await.unwrap();
    let (log, emit) = collector();
    session.turn("read a secret", &emit).await.unwrap();
    let events = log.lock().unwrap().clone();
    assert!(events.iter().any(|e| matches!(e, Event::ToolEnd { ok: false, .. })), "{events:?}");
    let requests = mock.requests.lock().unwrap();
    let tool_msg = requests[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert!(tool_msg["content"].as_str().unwrap().starts_with("Error:"), "{tool_msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn services_that_ignore_streaming_still_work() {
    let app = common::test_app().await;
    async fn handler() -> impl IntoResponse {
        Json(json!({"choices": [{"message": {"role": "assistant", "content": "plain reply"}}]}))
    }
    let base = serve(Router::new().route("/v1/chat/completions", post(handler))).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, None)).await.unwrap();
    let (log, emit) = collector();
    session.turn("hi", &emit).await.unwrap();
    assert_eq!(log.lock().unwrap().as_slice(), [Event::Text("plain reply".into())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn http_errors_become_readable_messages() {
    let app = common::test_app().await;
    async fn handler() -> impl IntoResponse {
        (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "Incorrect API key provided"}})))
    }
    let base = serve(Router::new().route("/v1/chat/completions", post(handler))).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, Some("bad"))).await.unwrap();
    let (_log, emit) = collector();
    let err = session.turn("hi", &emit).await.unwrap_err().to_string();
    assert!(err.contains("rejected the API key") && err.contains("Incorrect API key provided"), "{err}");

    // A server that isn't there at all.
    let mut gone = ChatSession::start(app.state.clone(), api("http://127.0.0.1:1/v1".into(), Protocol::Openai, None)).await.unwrap();
    let err = gone.turn("hi", &emit).await.unwrap_err().to_string();
    assert!(err.contains("Couldn't reach"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_leaves_a_well_formed_history() {
    let app = common::test_app().await;
    let base = serve(Router::new()).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, None)).await.unwrap();
    let before = session.mark();
    session.rollback(before, "do a thing");
    // Exactly the user's words and a note that it was stopped: no dangling tool calls.
    assert_eq!(session.mark(), before + 2);
}

// ----------------------------------------------------------------- Ollama

async fn ollama_chat(State(m): State<Arc<Mock>>, Json(body): Json<Value>) -> impl IntoResponse {
    let second = has_tool_result(&body);
    m.requests.lock().unwrap().push(body);
    let lines = if !second {
        vec![
            json!({"message": {"role": "assistant", "content": "Looking. "}, "done": false}),
            json!({"message": {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "ui_list_files", "arguments": {}}}]}, "done": true}),
        ]
    } else {
        vec![
            json!({"message": {"role": "assistant", "content": "All listed."}, "done": false}),
            json!({"message": {"role": "assistant", "content": ""}, "done": true, "done_reason": "stop"}),
        ]
    };
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    ([(header::CONTENT_TYPE, "application/x-ndjson")], body)
}

#[tokio::test(flavor = "multi_thread")]
async fn ollama_native_protocol_sets_the_context_window_and_round_trips_tools() {
    let app = common::test_app().await;
    let mock = Arc::new(Mock::default());
    let base = serve(Router::new().route("/api/chat", post(ollama_chat)).with_state(mock.clone())).await;
    // A pasted OpenAI-style "/v1" suffix is tolerated for the native protocol.
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Ollama, None)).await.unwrap();
    let (log, emit) = collector();
    session.turn("what files exist?", &emit).await.unwrap();

    let events = log.lock().unwrap().clone();
    assert_eq!(events[0], Event::Text("Looking. ".into()));
    assert!(matches!(&events[1], Event::ToolStart { title, .. } if title == "ui_list_files"));
    assert!(matches!(&events[2], Event::ToolEnd { ok: true, .. }));
    assert_eq!(events[3], Event::Text("All listed.".into()));

    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["options"]["num_ctx"], 16384, "Ollama's tiny default context is overridden");
    assert_eq!(requests[0]["stream"], true);
    let msgs = requests[1]["messages"].as_array().unwrap();
    let assistant = msgs.iter().find(|m| m["role"] == "assistant").unwrap();
    assert_eq!(assistant["tool_calls"][0]["function"]["arguments"], json!({}), "arguments are an object for Ollama");
    let tool = msgs.last().unwrap();
    assert_eq!(tool["role"], "tool");
    assert_eq!(tool["tool_name"], "ui_list_files");
    assert!(tool["content"].as_str().unwrap().contains("features/notes/notes.js"));
}

/// What the AI panel's model and Thinking pickers do to the requests on the wire.
#[tokio::test(flavor = "multi_thread")]
async fn the_panels_model_and_thinking_choices_reach_the_requests() {
    let app = common::test_app().await;
    let (_log, emit) = collector();

    // OpenAI-style: nothing extra until a level is chosen; then `reasoning_effort` rides on every request.
    let mock = Arc::new(Mock::default());
    let base = serve(Router::new().route("/v1/chat/completions", post(openai_chat)).with_state(mock.clone())).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, None)).await.unwrap();
    session.turn("Add a hello feature", &emit).await.unwrap();
    session.set_reasoning(Some("low".into()));
    session.set_model("other-model"); // the conversation carries over to the new model
    session.turn("And again", &emit).await.unwrap();
    session.set_reasoning(None);
    session.turn("Once more", &emit).await.unwrap();
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 4, "two for the first turn, one each for the others");
    for r in &requests[..2] {
        assert!(r.get("reasoning_effort").is_none(), "nothing is sent until the user picks a level");
        assert_eq!(r["model"], "mock-model");
    }
    assert_eq!(requests[2]["reasoning_effort"], "low");
    assert_eq!(requests[2]["model"], "other-model");
    assert!(requests[2].get("think").is_none());
    assert!(requests[3].get("reasoning_effort").is_none(), "back to Default sends nothing again");
    assert_eq!(requests[3]["model"], "other-model", "the model pick stays");
    drop(requests);

    // Ollama: `think` is a yes/no for most models and a level for gpt-oss; unset sends nothing.
    let mock = Arc::new(Mock::default());
    let base = serve(Router::new().route("/api/chat", post(ollama_chat)).with_state(mock.clone())).await;
    let mut session = ChatSession::start(app.state.clone(), api(base, Protocol::Ollama, None)).await.unwrap();
    session.turn("List the files", &emit).await.unwrap();
    session.set_reasoning(Some("off".into()));
    session.turn("again", &emit).await.unwrap();
    session.set_reasoning(Some("on".into()));
    session.turn("again", &emit).await.unwrap();
    session.set_reasoning(Some("high".into()));
    session.turn("again", &emit).await.unwrap();
    let requests = mock.requests.lock().unwrap();
    assert!(requests[0].get("think").is_none());
    assert_eq!(requests[2]["think"], json!(false));
    assert_eq!(requests[3]["think"], json!(true));
    assert_eq!(requests[4]["think"], json!("high"));
    assert!(requests[2].get("reasoning_effort").is_none());
    assert_eq!(requests[2]["options"]["num_ctx"], 16384, "the context window is still set");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_over_the_thinking_setting_says_how_to_undo_it() {
    let app = common::test_app().await;
    let (_log, emit) = collector();
    async fn refuses() -> impl IntoResponse {
        (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "Unrecognized request argument supplied: reasoning_effort"}})))
    }
    let base = serve(Router::new().route("/v1/chat/completions", post(refuses))).await;
    let mut session = ChatSession::start(app.state.clone(), api(format!("{base}/v1"), Protocol::Openai, None)).await.unwrap();
    session.set_reasoning(Some("high".into()));
    let msg = format!("{:#}", session.turn("hi", &emit).await.unwrap_err());
    assert!(msg.contains("reasoning_effort"), "the service's own words are kept: {msg}");
    assert!(msg.contains("Set it back to Default"), "{msg}");
    // Without the setting, the same refusal is reported as it is, with no advice about it.
    session.set_reasoning(None);
    let msg = format!("{:#}", session.turn("hi", &emit).await.unwrap_err());
    assert!(!msg.contains("Thinking setting"), "{msg}");
}

fn ndjson(lines: &[Value]) -> impl IntoResponse {
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    ([(header::CONTENT_TYPE, "application/x-ndjson")], body)
}

/// A reply with thinking but no answer and no tool call, as small reasoning
/// models sometimes produce.
fn thinks_then_stops() -> Vec<Value> {
    vec![
        json!({"message": {"role": "assistant", "content": "", "thinking": "Let me create the files first."}, "done": false}),
        json!({"message": {"role": "assistant", "content": ""}, "done": true, "done_reason": "stop"}),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_stops_without_acting_is_nudged_to_continue() {
    let app = common::test_app().await;
    let mock = Arc::new(Mock::default());
    async fn handler(State(m): State<Arc<Mock>>, Json(body): Json<Value>) -> impl IntoResponse {
        let n = {
            let mut r = m.requests.lock().unwrap();
            r.push(body);
            r.len()
        };
        match n {
            1 => ndjson(&thinks_then_stops()),
            2 => ndjson(&[json!({"message": {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "ui_list_files", "arguments": {}}}]}, "done": true})]),
            _ => ndjson(&[json!({"message": {"role": "assistant", "content": "Done."}, "done": true})]),
        }
    }
    let base = serve(Router::new().route("/api/chat", post(handler)).with_state(mock.clone())).await;
    let mut session = ChatSession::start(app.state.clone(), api(base, Protocol::Ollama, None)).await.unwrap();
    let (log, emit) = collector();
    session.turn("add a clock", &emit).await.unwrap();

    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 3, "empty turn → nudge → tool call → answer");
    let nudge = requests[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(nudge["role"], "user");
    assert!(nudge["content"].as_str().unwrap().contains("without calling a tool"), "{nudge}");
    let events = log.lock().unwrap().clone();
    assert!(events.iter().any(|e| matches!(e, Event::ToolStart { title, .. } if title == "ui_list_files")), "{events:?}");
    assert_eq!(events.last().unwrap(), &Event::Text("Done.".into()));
    assert!(!events.iter().any(|e| matches!(e, Event::Notice(_))), "no give-up notice when the nudge worked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_never_acts_gets_two_nudges_then_an_honest_notice() {
    let app = common::test_app().await;
    let mock = Arc::new(Mock::default());
    async fn handler(State(m): State<Arc<Mock>>, Json(body): Json<Value>) -> impl IntoResponse {
        m.requests.lock().unwrap().push(body);
        ndjson(&thinks_then_stops())
    }
    let base = serve(Router::new().route("/api/chat", post(handler)).with_state(mock.clone())).await;
    let mut session = ChatSession::start(app.state.clone(), api(base, Protocol::Ollama, None)).await.unwrap();
    let (log, emit) = collector();
    session.turn("add a clock", &emit).await.unwrap();
    assert_eq!(mock.requests.lock().unwrap().len(), 3, "the request plus exactly two nudges");
    let events = log.lock().unwrap().clone();
    let notice = events.iter().find_map(|e| if let Event::Notice(n) = e { Some(n.clone()) } else { None }).expect("a notice");
    assert!(notice.contains("ended its turn") && notice.contains("stopped because: stop"), "{notice}");
}

// ----------------------------------------------------------------- probes

#[tokio::test(flavor = "multi_thread")]
async fn model_listing_and_connection_tests() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s = seen.clone();
    let router = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let s = s.clone();
                async move {
                    s.lock().unwrap().push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
                    Json(json!({"object": "list", "data": [{"id": "b-model"}, {"id": "a-model"}]}))
                }
            }),
        )
        .route("/api/tags", get(|| async { Json(json!({"models": [{"name": "qwen3:8b"}]})) }))
        .route(
            "/v1/chat/completions",
            post(|Json(body): Json<Value>| async move {
                if body["model"] == "no-tools" {
                    return (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "registry.example/no-tools does not support tools"}}))).into_response();
                }
                Json(json!({"choices": [{"message": {"role": "assistant", "content": "ready"}}]})).into_response()
            }),
        )
        .route(
            "/api/chat",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["options"]["num_ctx"], 16384);
                Json(json!({"message": {"role": "assistant", "content": "ready"}, "done": true}))
            }),
        );
    let base = serve(router).await;

    let models = probe::list_models(Protocol::Openai, &format!("{base}/v1/"), Some("sk-1")).await.unwrap();
    assert_eq!(models, ["a-model", "b-model"]);
    assert_eq!(seen.lock().unwrap().as_slice(), ["Bearer sk-1"]);
    assert_eq!(probe::list_models(Protocol::Ollama, &format!("{base}/v1"), None).await.unwrap(), ["qwen3:8b"]);

    let ok = probe::test_chat(Protocol::Openai, &format!("{base}/v1"), "any", None, 0).await;
    assert!(ok.ok && ok.tools_ok == Some(true), "{ok:?}");
    let refused = probe::test_chat(Protocol::Openai, &format!("{base}/v1"), "no-tools", None, 0).await;
    assert!(!refused.ok && refused.tools_ok == Some(false), "{refused:?}");
    assert!(refused.message.contains("can't use tools"), "{}", refused.message);
    let ollama = probe::test_chat(Protocol::Ollama, &base, "qwen3:8b", None, 0).await;
    assert!(ollama.ok, "{ollama:?}");
    let empty = probe::test_chat(Protocol::Openai, &format!("{base}/v1"), "  ", None, 0).await;
    assert!(!empty.ok && empty.message.contains("Choose a model"));

    // Wrong address: a readable error, not a stack trace.
    let wrong = probe::test_chat(Protocol::Openai, &format!("{base}/nope"), "m", None, 0).await;
    assert!(!wrong.ok && wrong.message.contains("404"), "{}", wrong.message);
    let down = probe::list_models(Protocol::Openai, "http://127.0.0.1:1/v1", None).await.unwrap_err().to_string();
    assert!(down.contains("Couldn't reach"), "{down}");
}
