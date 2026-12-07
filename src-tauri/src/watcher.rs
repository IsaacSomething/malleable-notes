//! Watches the UI folder: every relevant change requests a (debounced) reload
//! right away, and edits made outside MCP are auto-committed shortly after.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use notify::{EventKind, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::paths::ERRORS_LOG;
use crate::reload::ReloadBus;
use crate::snapshot::Snapshots;

const COMMIT_DEBOUNCE: Duration = Duration::from_millis(600);

/// Returns the relative path if the event path is one we care about.
fn relevant(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let rel = rel.to_string_lossy().replace('\\', "/");
    let first = rel.split('/').next().unwrap_or("");
    // `.claude` is Claude Code's own bookkeeping, not part of the app: no reload, no version.
    let not_the_app = [".git", ".claude"].iter().any(|d| first.eq_ignore_ascii_case(d));
    if rel.is_empty() || not_the_app || rel.eq_ignore_ascii_case(ERRORS_LOG) {
        return None;
    }
    Some(rel)
}

/// Start watching. The returned watcher must be kept alive.
pub fn start(
    snapshots: Arc<Snapshots>,
    reload: Arc<ReloadBus>,
    on_commit: Arc<dyn Fn() + Send + Sync>,
) -> Result<notify::RecommendedWatcher> {
    let root = dunce::canonicalize(snapshots.ui_dir())?;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let watch_root = root.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for p in &event.paths {
            if let Some(rel) = relevant(&watch_root, p) {
                let _ = tx.send(rel);
            }
        }
    })?;
    watcher.watch(&root, RecursiveMode::Recursive)?;

    tauri::async_runtime::spawn(async move {
        while let Some(first) = rx.recv().await {
            reload.request();
            let mut changed = BTreeSet::from([first]);
            loop {
                match tokio::time::timeout(COMMIT_DEBOUNCE, rx.recv()).await {
                    Ok(Some(p)) => {
                        reload.request();
                        changed.insert(p);
                    }
                    Ok(None) => return,
                    Err(_) => break,
                }
            }
            let files: Vec<_> = changed.into_iter().take(8).collect();
            let msg = format!("[manual] edited {}", files.join(", "));
            let snaps = snapshots.clone();
            let committed = tauri::async_runtime::spawn_blocking(move || snaps.commit_all(&msg))
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .is_some();
            if committed {
                on_commit();
            }
        }
    });
    Ok(watcher)
}
