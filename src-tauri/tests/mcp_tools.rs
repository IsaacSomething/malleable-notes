//! Drives the MCP tool server through a real rmcp client over an in-memory
//! duplex, with a fake page that reports ready (and errors) after reloads.

mod common;

use std::sync::Arc;

use malleable_notes_lib::mcp::NotesMcp;
use malleable_notes_lib::state::AppState;
use rmcp::model::{CallToolRequestParams, CallToolResult, ReadResourceRequestParams};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Value};

use common::WATCHED_FILE;

struct Harness {
    client: RunningService<RoleClient, ()>,
    state: Arc<AppState>,
    _dir: tempfile::TempDir,
}

async fn harness() -> Harness {
    let app = common::test_app().await;
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server_state = app.state.clone();
    tokio::spawn(async move {
        let running = NotesMcp::new(server_state).serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    Harness {
        client,
        state: app.state,
        _dir: app._dir,
    }
}

async fn call(h: &Harness, name: &'static str, args: Value) -> CallToolResult {
    let params = CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone());
    h.client.call_tool(params).await.unwrap()
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_nine_tools_and_guidelines() {
    let h = harness().await;
    let tools = h.client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "data_inspect_shape",
            "ui_delete_file",
            "ui_get_errors",
            "ui_history",
            "ui_list_files",
            "ui_patch_file",
            "ui_read_file",
            "ui_revert",
            "ui_write_file"
        ]
    );
    let info = h.client.peer_info().unwrap();
    let instructions = info.instructions.as_deref().unwrap();
    assert!(instructions.contains("window.notesApi"));
    assert!(instructions.contains("FEATURES.md"), "agents are told about the map");
    let res = h
        .client
        .read_resource(ReadResourceRequestParams::new("ui://guidelines"))
        .await
        .unwrap();
    assert_eq!(res.contents.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn default_ui_is_a_thin_shell_with_a_map() {
    let h = harness().await;
    let files = text(&call(&h, "ui_list_files", json!({})).await);
    for expected in [
        "index.html",
        "FEATURES.md",
        "core/features.js",
        "core/theme.css",
        "core/base.css",
        "features/notes/notes.js",
        "features/notes/notes.css",
    ] {
        assert!(files.contains(expected), "missing {expected} in {files}");
    }
    let index = text(&call(&h, "ui_read_file", json!({"path": "index.html"})).await);
    assert!(index.lines().count() <= 60, "index.html must stay thin");
    assert!(index.contains("features/notes/notes.js"));
    // The shipped UI follows its own housekeeping rules: a no-op write is quiet.
    let notes = text(&call(&h, "ui_read_file", json!({"path": "features/notes/notes.js"})).await);
    let r = call(&h, "ui_write_file", json!({"path": "features/notes/notes.js", "content": notes, "summary": "same"})).await;
    assert!(text(&r).starts_with("No changes"), "{}", text(&r));
    for f in ["features/notes/notes.js", "features/notes/notes.css", "core/base.css"] {
        let body = text(&call(&h, "ui_read_file", json!({"path": f})).await);
        assert!(body.lines().count() <= 300, "{f} is over the size limit");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tidy_up_installs_the_registry_into_older_uis() {
    let h = harness().await;
    // Already present in the default UI: nothing to do.
    assert!(!h.state.ensure_feature_registry().unwrap());

    // An older UI without it gets exactly that file, as one undoable commit.
    std::fs::remove_file(h.state.ui_dir().join("core/features.js")).unwrap();
    h.state.snapshots.commit_all("[manual] simulate an older UI").unwrap();
    assert!(h.state.ensure_feature_registry().unwrap());
    let js = std::fs::read_to_string(h.state.ui_dir().join("core/features.js")).unwrap();
    assert!(js.contains("Features.register") || js.contains("function register"), "registry restored");
    let hist: Value = serde_json::from_str(&text(&call(&h, "ui_history", json!({"limit": 3})).await)).unwrap();
    assert_eq!(hist[0]["summary"], "[app] Add the feature registry (core/features.js)");
    assert!(!h.state.ensure_feature_registry().unwrap(), "idempotent");
    h.state.revert(1).unwrap();
    assert!(!h.state.ui_dir().join("core/features.js").exists(), "undoable");
}

#[tokio::test(flavor = "multi_thread")]
async fn write_commit_reload_and_self_heal() {
    let h = harness().await;
    let r = call(&h, "ui_write_file", json!({"path": WATCHED_FILE, "content": "// BROKEN\n", "summary": "Break things"})).await;
    let t = text(&r);
    assert!(t.contains("ACTION REQUIRED"), "{t}");
    assert!(t.contains("filteredNotes is not defined"), "{t}");

    let r = call(&h, "ui_get_errors", json!({})).await;
    assert!(text(&r).contains("filteredNotes"));

    let r = call(&h, "ui_patch_file", json!({"path": WATCHED_FILE, "search": "BROKEN", "replace": "fixed", "summary": "Fix the bug"})).await;
    let t = text(&r);
    assert!(t.starts_with("Success: UI reloaded cleanly."), "{t}");

    // Both writes of this session's burst are a single undoable commit.
    let r = call(&h, "ui_history", json!({"limit": 5})).await;
    let hist: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(hist[0]["summary"], "[agent] Fix the bug (+1 more)");
    assert_eq!(hist[1]["summary"], "Initial baseline UI");

    // Writing identical content is a no-op.
    let r = call(&h, "ui_write_file", json!({"path": WATCHED_FILE, "content": "// fixed\n", "summary": "same"})).await;
    assert!(text(&r).starts_with("No changes"), "{}", text(&r));

    // One revert undoes the whole burst and restores the seed UI.
    let r = call(&h, "ui_revert", json!({"steps": 1})).await;
    let t = text(&r);
    assert!(t.starts_with("Success: UI reloaded cleanly."), "{t}");
    let notes = std::fs::read_to_string(h.state.ui_dir().join(WATCHED_FILE)).unwrap();
    assert!(notes.contains("function notesFeature"));
}

#[tokio::test(flavor = "multi_thread")]
async fn housekeeping_nudges_follow_the_agent_around() {
    let h = harness().await;

    // A clean, well-placed, documented feature gets no nudge at all.
    let r = call(&h, "ui_write_file", json!({"path": "FEATURES.md", "content": "see features/notes/, features/status/ and features/clock/\n", "summary": "Map"})).await;
    assert!(text(&r).contains("still mentions features/clock/"), "{}", text(&r));
    let r = call(&h, "ui_write_file", json!({"path": "features/clock/clock.js", "content": "// clock\n", "summary": "Add clock"})).await;
    let t = text(&r);
    assert!(t.starts_with("Success: UI reloaded cleanly."), "{t}");
    assert!(!t.contains("Housekeeping"), "no nudge expected: {t}");

    // Feature code at the top level, and a feature the map doesn't know.
    let r = call(&h, "ui_write_file", json!({"path": "kanban.js", "content": "// kanban\n", "summary": "Add kanban"})).await;
    let t = text(&r);
    assert!(t.starts_with("Success: UI reloaded cleanly."), "still a success: {t}");
    assert!(t.contains("Housekeeping (not errors"), "{t}");
    assert!(t.contains("kanban.js is at the top level"), "{t}");
    assert!(!t.contains("ACTION REQUIRED"), "nudges are not errors: {t}");

    let r = call(&h, "ui_write_file", json!({"path": "features/board/board.js", "content": "// board\n", "summary": "Add board"})).await;
    assert!(text(&r).contains("no entry for features/board/"), "{}", text(&r));

    // A bloated stylesheet.
    let big = "a { color: red; }\n".repeat(400);
    let r = call(&h, "ui_write_file", json!({"path": "features/board/board.css", "content": big, "summary": "Style board"})).await;
    let t = text(&r);
    assert!(t.contains("400 lines") && t.contains("aim for under 300"), "{t}");

    // A fat index.html.
    let mut index = text(&call(&h, "ui_read_file", json!({"path": "index.html"})).await);
    index.push_str(&"<!-- filler -->\n".repeat(80));
    let r = call(&h, "ui_write_file", json!({"path": "index.html", "content": index, "summary": "Fatten"})).await;
    assert!(text(&r).contains("thin shell"), "{}", text(&r));

    // Fixing the map silences the map nudges for the folders that exist.
    let map = "features/notes/ features/status/ features/clock/ features/board/\n";
    let r = call(&h, "ui_write_file", json!({"path": "FEATURES.md", "content": map, "summary": "Map"})).await;
    assert!(!text(&r).contains("FEATURES.md has no entry"), "{}", text(&r));

    // Deleting a feature's files flags a stale map entry.
    for f in ["features/board/board.js", "features/board/board.css"] {
        call(&h, "ui_delete_file", json!({"path": f})).await;
    }
    let r = call(&h, "ui_delete_file", json!({"path": "kanban.js"})).await;
    assert!(text(&r).contains("still mentions features/board/"), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn jail_and_protection() {
    let h = harness().await;
    for (tool, args) in [
        ("ui_write_file", json!({"path": "../escape.js", "content": "x", "summary": "x"})),
        ("ui_write_file", json!({"path": ".git/config", "content": "x", "summary": "x"})),
        ("ui_write_file", json!({"path": "evil.exe", "content": "x", "summary": "x"})),
        ("ui_read_file", json!({"path": "C:/Windows/win.ini"})),
        ("ui_read_file", json!({"path": "runtime_errors.log"})),
        ("ui_delete_file", json!({"path": "index.html"})),
        ("ui_delete_file", json!({"path": "./vendor//alpine.min.js"})),
        ("ui_patch_file", json!({"path": "core/theme.css", "search": "no such text", "replace": "", "summary": "x"})),
    ] {
        let r = call(&h, tool, args.clone()).await;
        assert_eq!(r.is_error, Some(true), "{tool} {args} → {}", text(&r));
    }
    assert!(!h.state.paths.home.join("escape.js").exists());

    let r = call(&h, "ui_write_file", json!({"path": "views/board.js", "content": "// ok", "summary": "Add board"})).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let r = call(&h, "ui_list_files", json!({})).await;
    assert!(text(&r).contains("views/board.js"));
    let r = call(&h, "ui_delete_file", json!({"path": "views/board.js"})).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn inspect_shape_is_redacted() {
    let h = harness().await;
    let r = call(&h, "data_inspect_shape", json!({})).await;
    let t = text(&r);
    assert!(!t.contains("Private"), "{t}");
    let shape: Value = serde_json::from_str(&t).unwrap();
    assert_eq!(shape["kinds"]["task"]["count"], 1);
    assert_eq!(shape["meta_keys"]["status"]["values"], json!(["todo"]));
}
