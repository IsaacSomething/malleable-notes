//! Shared harness: an `AppState` over a temp home with a fake page that reports
//! ready (and errors) after each reload, the way the real bootstrap would.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use malleable_notes_lib::config::Config;
use malleable_notes_lib::db::{Db, ItemUpsertInput};
use malleable_notes_lib::paths::Paths;
use malleable_notes_lib::reload::ReloadBus;
use malleable_notes_lib::snapshot::Snapshots;
use malleable_notes_lib::state::AppState;
use serde_json::json;

/// If this file contains "BROKEN", the fake page reports a runtime error.
pub const WATCHED_FILE: &str = "features/notes/notes.js";

pub struct TestApp {
    pub state: Arc<AppState>,
    /// How many times the page was reloaded.
    pub reloads: Arc<AtomicUsize>,
    pub _dir: tempfile::TempDir,
}

pub async fn test_app() -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_path).unwrap();
    db.upsert(ItemUpsertInput {
        kind: Some("task".into()),
        title: Some("Private title".into()),
        body: Some("Private body".into()),
        meta: Some(json!({"status": "todo"})),
        ..Default::default()
    })
    .unwrap();
    let snapshots = Arc::new(Snapshots::open_or_init(&paths.ui_dir).unwrap());

    let bus_cell: Arc<OnceLock<Arc<ReloadBus>>> = Arc::new(OnceLock::new());
    let cell = bus_cell.clone();
    let ui_dir = paths.ui_dir.clone();
    let reloads = Arc::new(AtomicUsize::new(0));
    let counted = reloads.clone();
    let sink = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let cell = cell.clone();
        let ui_dir = ui_dir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let bus = cell.get().unwrap();
            bus.mark_ready();
            let watched = std::fs::read_to_string(ui_dir.join(WATCHED_FILE)).unwrap_or_default();
            if watched.contains("BROKEN") {
                bus.report_error("[RuntimeError] ReferenceError: filteredNotes is not defined (features/notes/notes.js:3:1)");
            }
        });
    });
    let bus = ReloadBus::new(sink, paths.errors_log.clone());
    bus_cell.set(bus.clone()).ok();

    let state = Arc::new(AppState::new(
        paths,
        Config::default(),
        db,
        snapshots,
        bus,
        Arc::new(|| {}),
    ));
    TestApp { state, reloads, _dir: dir }
}
