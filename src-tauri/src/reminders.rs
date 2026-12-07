//! Reminders: a desktop notification when the time in an item's `meta.remind_at` comes.
//!
//! There is no command for a page to call. An interface sets that field with `notesApi.upsert`
//! like any other, and the core does the timing, so a reminder survives a reload, a restart and a
//! rewrite of the interface. What was announced is recorded beside the items, never in them.
//! Nothing is sent while the app is closed: what came due meanwhile is announced soon after the
//! next start.
//!
//! The page that sets reminders is AI-written, so what it can make appear on the desktop is
//! limited here: short plain text and a few notifications a minute. `notifications = false` in
//! `config.toml` turns them off.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};

use crate::db::{Db, Reminder};
use crate::state::AppState;

/// How often the app looks for reminders that have come due.
const CHECK_EVERY: Duration = Duration::from_secs(5);
/// More than this many due at once become one notification that lists them.
const MAX_SEPARATE: usize = 3;
/// At most this many notifications in any minute; the rest wait.
const MAX_PER_MINUTE: usize = 6;
const MAX_TITLE_CHARS: usize = 80;
const MAX_BODY_CHARS: usize = 160;

/// What one notification says.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// When the notifications of the last minute were sent.
#[derive(Default)]
pub struct Recent(VecDeque<Instant>);

impl Recent {
    /// Count one more notification, unless the last minute has had its share.
    fn take(&mut self, now: Instant) -> bool {
        while self.0.front().is_some_and(|sent| now.duration_since(*sent) >= Duration::from_secs(60)) {
            self.0.pop_front();
        }
        if self.0.len() >= MAX_PER_MINUTE {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

/// An ISO-8601 time with a zone (what `Date.toISOString()` gives), or without one (what
/// `<input type="datetime-local">` gives), which means this computer's time.
pub fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.with_timezone(&Utc));
    }
    let local = ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S%.f"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())?;
    Local.from_local_datetime(&local).earliest().map(|time| time.with_timezone(&Utc))
}

/// `text` as one line of at most `max` characters, without control characters.
fn one_line(text: &str, max: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = words.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() <= max {
        return clean;
    }
    clean.chars().take(max - 1).chain(['…']).collect()
}

fn name(reminder: &Reminder) -> String {
    let title = one_line(&reminder.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        "Reminder".into()
    } else {
        title
    }
}

fn notice(batch: &[Reminder]) -> Notice {
    match batch {
        [one] => Notice { title: name(one), body: one_line(&one.body, MAX_BODY_CHARS) },
        many => Notice {
            title: format!("{} reminders", many.len()),
            body: one_line(&many.iter().map(name).collect::<Vec<_>>().join(", "), MAX_BODY_CHARS),
        },
    }
}

/// Announce what has come due by `now`, earliest first. A reminder is recorded as announced only
/// once `show` has succeeded, so one that fails is tried again.
pub fn check(
    db: &Db,
    now: DateTime<Utc>,
    recent: &mut Recent,
    mut show: impl FnMut(&Notice) -> Result<()>,
) -> Result<()> {
    let mut due: Vec<(DateTime<Utc>, Reminder)> = db
        .unsent_reminders()?
        .into_iter()
        .filter_map(|r| parse_time(&r.due).filter(|time| *time <= now).map(|time| (time, r)))
        .collect();
    due.sort_by_key(|(time, _)| *time);
    let due: Vec<Reminder> = due.into_iter().map(|(_, r)| r).collect();
    if due.is_empty() {
        return Ok(());
    }
    let each = if due.len() > MAX_SEPARATE { due.len() } else { 1 };
    for batch in due.chunks(each) {
        if !recent.take(Instant::now()) {
            break;
        }
        show(&notice(batch))?;
        for reminder in batch {
            db.mark_reminder_sent(&reminder.item_id, &reminder.due)?;
        }
    }
    Ok(())
}

/// Hand one notification to the operating system, under the app's own name.
fn deliver(app_id: &str, app_name: &str, home: &Path, notice: &Notice) -> Result<()> {
    let mut toast = notify_rust::Notification::new();
    toast.summary(&notice.title).body(&notice.body).appname(app_name);
    // Without a registered id, Windows shows a notification as coming from PowerShell.
    #[cfg(windows)]
    match register(app_id, app_name, home) {
        Ok(()) => {
            toast.app_id(app_id);
        }
        Err(e) => tracing::warn!("could not register the app for notifications: {e:#}"),
    }
    #[cfg(not(windows))]
    let _ = (app_id, home);
    toast.show()?;
    Ok(())
}

/// Tell Windows what to call the sender of this app's notifications and which icon to show: the
/// name the user gave the app. This works for a build that was never installed, too.
#[cfg(windows)]
fn register(app_id: &str, app_name: &str, home: &Path) -> Result<()> {
    const ICON: &[u8] = include_bytes!("../icons/128x128.png");
    let icon = home.join("notification-icon.png");
    if std::fs::read(&icon).ok().as_deref() != Some(ICON) {
        std::fs::write(&icon, ICON)?;
    }
    let key = windows_registry::CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{app_id}"))?;
    key.set_string("DisplayName", app_name)?;
    key.set_string("IconUri", icon.to_string_lossy())?;
    Ok(())
}

/// Look for due reminders every few seconds for as long as the app runs.
pub fn start(state: Arc<AppState>, app_id: String) {
    if !state.config.notifications {
        return;
    }
    let spawned = std::thread::Builder::new().name("reminders".into()).spawn(move || {
        let mut recent = Recent::default();
        loop {
            std::thread::sleep(CHECK_EVERY);
            let checked = check(&state.db, Utc::now(), &mut recent, |notice| {
                deliver(&app_id, &state.ai.app_name(), &state.paths.home, notice)
            });
            if let Err(e) = checked {
                tracing::warn!("reminders: {e:#}");
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("could not start the reminder thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ItemUpsertInput;
    use serde_json::json;

    fn now() -> DateTime<Utc> {
        parse_time("2026-12-07T12:00:00Z").unwrap()
    }

    fn remind(db: &Db, title: &str, at: &str) -> String {
        db.upsert(ItemUpsertInput {
            title: Some(title.into()),
            meta: Some(json!({ "remind_at": at })),
            ..Default::default()
        })
        .unwrap()
        .id
    }

    fn run(db: &Db, recent: &mut Recent) -> Vec<Notice> {
        let mut shown = Vec::new();
        check(db, now(), recent, |n| {
            shown.push(n.clone());
            Ok(())
        })
        .unwrap();
        shown
    }

    #[test]
    fn a_due_reminder_is_announced_once_and_again_after_a_new_time() {
        let db = Db::open_in_memory().unwrap();
        let mut recent = Recent::default();
        let id = remind(&db, "Call the bank", "2026-12-07T11:59:00.000Z");
        remind(&db, "Later", "2026-12-07T12:01:00Z");
        remind(&db, "Not a time", "tomorrow");

        let shown = run(&db, &mut recent);
        assert_eq!(shown, [Notice { title: "Call the bank".into(), body: String::new() }]);
        assert!(run(&db, &mut recent).is_empty(), "once is enough");
        // Announcing it did not touch the item.
        let item = db.get(&id).unwrap().unwrap();
        assert_eq!(item.created_at, item.updated_at);

        db.upsert(ItemUpsertInput {
            id: Some(id),
            meta: Some(json!({ "remind_at": "2026-12-07T11:59:30Z" })),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(run(&db, &mut recent).len(), 1);
    }

    #[test]
    fn a_failed_notification_is_tried_again_and_archived_items_are_left_alone() {
        let db = Db::open_in_memory().unwrap();
        let mut recent = Recent::default();
        let id = remind(&db, "x", "2026-12-07T11:00:00Z");
        assert!(check(&db, now(), &mut recent, |_| anyhow::bail!("no notification service")).is_err());
        assert_eq!(db.unsent_reminders().unwrap().len(), 1);
        db.upsert(ItemUpsertInput { id: Some(id), archived: Some(true), ..Default::default() }).unwrap();
        assert!(run(&db, &mut recent).is_empty());
    }

    #[test]
    fn many_at_once_become_one_and_a_busy_minute_makes_the_rest_wait() {
        let db = Db::open_in_memory().unwrap();
        let mut recent = Recent::default();
        for i in 0..5 {
            remind(&db, &format!("n{i}"), &format!("2026-12-07T11:0{i}:00Z"));
        }
        let shown = run(&db, &mut recent);
        assert_eq!(shown, [Notice { title: "5 reminders".into(), body: "n0, n1, n2, n3, n4".into() }]);

        // That was one; five more fit in this minute.
        for i in 0..5 {
            remind(&db, &format!("m{i}"), "2026-12-07T11:30:00Z");
            assert_eq!(run(&db, &mut recent).len(), 1);
        }
        remind(&db, "over the limit", "2026-12-07T11:30:00Z");
        assert!(run(&db, &mut recent).is_empty());
        assert_eq!(db.unsent_reminders().unwrap().len(), 1, "kept for later, not dropped");
    }

    #[test]
    fn times_with_and_without_a_zone_are_read_and_text_is_kept_short() {
        assert_eq!(parse_time("2026-12-07T13:00:00+01:00"), Some(now()));
        assert!(parse_time("2026-12-07T12:00").is_some(), "from a datetime-local input");
        assert!(parse_time("2026-12-07").is_none());
        assert_eq!(one_line("a\n\n b\u{7}", 10), "a b");
        assert_eq!(one_line(&"é".repeat(20), 5), "éééé…");
    }
}
