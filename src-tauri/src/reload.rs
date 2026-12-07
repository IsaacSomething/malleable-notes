//! Debounced UI reloads, page-ready tracking and runtime error capture.
//!
//! Every source of UI change (file watcher, MCP writes, revert) calls
//! [`ReloadBus::request`]. Requests within 150 ms are coalesced into a single
//! reload. MCP writes then call [`ReloadBus::await_settled`] to wait for the
//! reloaded page to report ready and collect any errors it produced.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

pub const DEBOUNCE: Duration = Duration::from_millis(150);
pub const GRACE: Duration = Duration::from_millis(350);
pub const SETTLE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_ERRORS: usize = 50;
const MAX_ERROR_LEN: usize = 2048;

/// Performs the actual reload (in the app: reload the main webview).
pub type ReloadSink = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy)]
struct Status {
    /// Number of reloads emitted so far.
    gen: u64,
    /// When the latest reload was emitted.
    emitted_at: Option<Instant>,
    /// The generation the page last reported ready for.
    ready_gen: u64,
}

#[derive(Debug, Clone)]
struct ErrorEntry {
    text: String,
    count: u32,
}

pub struct ReloadBus {
    tx: mpsc::UnboundedSender<()>,
    status: watch::Sender<Status>,
    errors: Mutex<Vec<ErrorEntry>>,
    log_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub errors: Vec<String>,
    pub timed_out: bool,
}

impl ReloadBus {
    /// Create the bus and spawn its debounce task on the current tokio runtime.
    pub fn new(sink: ReloadSink, log_path: PathBuf) -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        let (status, _) = watch::channel(Status {
            gen: 0,
            emitted_at: None,
            ready_gen: 0,
        });
        let bus = Arc::new(Self {
            tx,
            status,
            errors: Mutex::new(Vec::new()),
            log_path,
        });
        let weak = Arc::downgrade(&bus);
        tauri::async_runtime::spawn(async move {
            while rx.recv().await.is_some() {
                // Trailing debounce: keep waiting while requests keep coming.
                loop {
                    match tokio::time::timeout(DEBOUNCE, rx.recv()).await {
                        Ok(Some(())) => continue,
                        Ok(None) => return,
                        Err(_) => break,
                    }
                }
                let Some(bus) = weak.upgrade() else { return };
                bus.clear_errors();
                bus.status.send_modify(|s| {
                    s.gen += 1;
                    s.emitted_at = Some(Instant::now());
                });
                sink();
            }
        });
        bus
    }

    /// Ask for a (debounced) reload of the UI.
    pub fn request(&self) {
        let _ = self.tx.send(());
    }

    /// Called by the page (via the bootstrap) once it has finished loading.
    pub fn mark_ready(&self) {
        self.status.send_modify(|s| s.ready_gen = s.gen);
    }

    /// Wait until a reload emitted after `after` has finished loading, then
    /// give late errors [`GRACE`] to arrive and return what was captured.
    pub async fn await_settled(&self, after: Instant) -> Settled {
        let mut rx = self.status.subscribe();
        let waited = tokio::time::timeout(SETTLE_TIMEOUT, async {
            loop {
                {
                    let s = *rx.borrow_and_update();
                    if s.emitted_at.is_some_and(|t| t >= after) && s.ready_gen == s.gen {
                        return;
                    }
                }
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
        .await;
        let timed_out = waited.is_err();
        if !timed_out {
            tokio::time::sleep(GRACE).await;
        }
        Settled {
            errors: self.errors(),
            timed_out,
        }
    }

    /// Record an error reported by the page.
    pub fn report_error(&self, payload: &str) {
        let mut text: String = payload.trim().chars().take(MAX_ERROR_LEN).collect();
        if text.is_empty() {
            return;
        }
        if payload.len() > text.len() {
            text.push('…');
        }
        {
            let mut errs = self.errors.lock().unwrap();
            if let Some(e) = errs.iter_mut().find(|e| e.text == text) {
                e.count = e.count.saturating_add(1);
                // A page stuck in a loop repeats one error thousands of times. The file is
                // rewritten only when the count doubles; `errors` always has the exact one.
                if !e.count.is_power_of_two() {
                    return;
                }
            } else if errs.len() < MAX_ERRORS {
                errs.push(ErrorEntry { text, count: 1 });
            } else {
                return;
            }
        }
        self.write_log();
    }

    /// The reports themselves, without how often each came.
    pub fn error_texts(&self) -> Vec<String> {
        self.errors.lock().unwrap().iter().map(|e| e.text.clone()).collect()
    }

    pub fn errors(&self) -> Vec<String> {
        self.errors
            .lock()
            .unwrap()
            .iter()
            .map(|e| {
                if e.count > 1 {
                    format!("{} (x{})", e.text, e.count)
                } else {
                    e.text.clone()
                }
            })
            .collect()
    }

    pub fn clear_errors(&self) {
        self.errors.lock().unwrap().clear();
        self.write_log();
    }

    fn write_log(&self) {
        let body = self.errors().join("\n");
        let body = if body.is_empty() { body } else { body + "\n" };
        let _ = std::fs::write(&self.log_path, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn bus() -> (Arc<ReloadBus>, Arc<AtomicU32>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let count = Arc::new(AtomicU32::new(0));
        let c = count.clone();
        let bus = ReloadBus::new(
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
            dir.path().join("runtime_errors.log"),
        );
        (bus, count, dir)
    }

    #[tokio::test]
    async fn coalesces_bursts() {
        let (bus, count, _d) = bus();
        for _ in 0..5 {
            bus.request();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        tokio::time::sleep(DEBOUNCE * 2).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        bus.request();
        tokio::time::sleep(DEBOUNCE * 2).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn settles_after_ready_and_collects_errors() {
        let (bus, _count, dir) = bus();
        let start = Instant::now();
        bus.report_error("stale error from the old page");
        bus.request();
        let b = bus.clone();
        tokio::spawn(async move {
            tokio::time::sleep(DEBOUNCE + Duration::from_millis(60)).await;
            b.mark_ready();
            b.report_error("[RuntimeError] boom");
            b.report_error("[RuntimeError] boom");
        });
        let settled = bus.await_settled(start).await;
        assert!(!settled.timed_out);
        assert_eq!(settled.errors, vec!["[RuntimeError] boom (x2)".to_string()]);
        let log = std::fs::read_to_string(dir.path().join("runtime_errors.log")).unwrap();
        assert!(log.contains("boom (x2)"));
    }

    #[test]
    fn an_error_repeated_in_a_loop_rarely_rewrites_the_log() {
        let (bus, _count, dir) = bus();
        let log = dir.path().join("runtime_errors.log");
        let on_disk = || std::fs::read_to_string(&log).unwrap();
        let mut writes = 0;
        for _ in 0..1000 {
            std::fs::write(&log, "untouched").unwrap();
            bus.report_error("[ConsoleError] again");
            writes += usize::from(on_disk() != "untouched");
        }
        assert_eq!(writes, 10, "at 1, 2, 4 … 512");
        assert_eq!(bus.errors(), ["[ConsoleError] again (x1000)"], "the count is still exact");
        bus.report_error("[ConsoleError] something new");
        assert!(on_disk().contains("something new") && on_disk().contains("(x1000)"), "{}", on_disk());
    }

    #[tokio::test]
    async fn times_out_without_ready() {
        let (bus, _count, _d) = bus();
        let start = Instant::now();
        bus.request();
        let settled = bus.await_settled(start).await;
        assert!(settled.timed_out);
    }
}
