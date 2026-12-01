//! What the AI panel shows while the AI starts.
//!
//! A command-line agent can take a while to start (the first `npx` start downloads it), and an
//! API provider has to answer before its model list is known. Until the AI is ready the panel
//! can't do anything useful, so it shows this report where the conversation goes: the steps the
//! start goes through, how long each took, a few facts that help when it doesn't start (the
//! command, the program that was found, the agent's name and version) and the last lines the
//! agent printed to its error output. A start that fails says which step it stopped at.
//!
//! The hub keeps one report, for the session being started, and sends the whole of it as the
//! panel's `startup` event every time it changes (it is small). Times are worked out when the
//! report is sent; the panel counts on from there for the step that is still running.

use std::collections::VecDeque;
use std::time::Instant;

use serde::Serialize;

/// How many of the agent's own lines are kept (the newest).
const OUTPUT_LINES: usize = 30;
/// A longer line is cut: the report goes to the panel whole, every time it changes.
const LINE_CHARS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed,
    /// Passed over: the start went straight on to a later step.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Running,
    Ready,
    Failed,
}

struct Step {
    id: &'static str,
    label: String,
    state: StepState,
    detail: Option<String>,
    started: Option<Instant>,
    ended: Option<Instant>,
}

/// The start of one session. `epoch` is the hub's session counter, so news from a session that
/// has been replaced can be told apart and dropped.
pub struct Startup {
    pub epoch: u64,
    agent: String,
    program: bool,
    began: Instant,
    ended: Option<Instant>,
    outcome: Outcome,
    error: Option<String>,
    steps: Vec<Step>,
    facts: Vec<Fact>,
    output: VecDeque<String>,
}

/// What the panel is sent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub agent: String,
    /// A command-line agent: a program of its own, whose output is shown. (An API provider is not.)
    pub program: bool,
    /// "running" | "ready" | "failed"
    pub state: &'static str,
    /// Since the start began, up to now or to when it ended.
    pub elapsed_ms: u64,
    pub error: Option<String>,
    pub steps: Vec<StepView>,
    pub facts: Vec<Fact>,
    /// The agent's own lines (its error output) while it started, oldest first.
    pub output: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepView {
    pub id: &'static str,
    pub label: String,
    pub state: StepState,
    pub detail: Option<String>,
    /// How long it took, or for the running step how long it has been going. `None` before it began.
    pub ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

fn ms(from: Instant, to: Instant) -> u64 {
    u64::try_from(to.saturating_duration_since(from).as_millis()).unwrap_or(u64::MAX)
}

impl Startup {
    /// A start that has just begun: every step still to come, in order.
    pub fn new(epoch: u64, agent: impl Into<String>, program: bool, steps: Vec<(&'static str, String)>) -> Self {
        Self {
            epoch,
            agent: agent.into(),
            program,
            began: Instant::now(),
            ended: None,
            outcome: Outcome::Running,
            error: None,
            steps: steps
                .into_iter()
                .map(|(id, label)| Step { id, label, state: StepState::Pending, detail: None, started: None, ended: None })
                .collect(),
            facts: Vec::new(),
            output: VecDeque::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.outcome == Outcome::Running
    }

    /// Finish the step that is running, if any.
    fn finish_running(&mut self, state: StepState, now: Instant) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.state == StepState::Running) {
            step.state = state;
            step.ended = Some(now);
        }
    }

    /// Move on to step `id`: the one before it is done, and any still waiting before it were not needed.
    pub fn begin(&mut self, id: &str) -> bool {
        if !self.is_running() {
            return false;
        }
        let Some(index) = self.steps.iter().position(|s| s.id == id) else { return false };
        let now = Instant::now();
        self.finish_running(StepState::Done, now);
        for step in &mut self.steps[..index] {
            if step.state == StepState::Pending {
                step.state = StepState::Skipped;
            }
        }
        let step = &mut self.steps[index];
        step.state = StepState::Running;
        step.started = Some(now);
        step.ended = None;
        true
    }

    /// A word on a step: what it ran, what it found.
    pub fn detail(&mut self, id: &str, text: impl Into<String>) -> bool {
        match self.steps.iter_mut().find(|s| s.id == id) {
            Some(step) => {
                step.detail = Some(text.into());
                true
            }
            None => false,
        }
    }

    /// A fact for the details (a later one with the same label replaces it).
    pub fn fact(&mut self, label: &str, value: impl Into<String>) -> bool {
        let value = value.into();
        match self.facts.iter_mut().find(|f| f.label == label) {
            Some(fact) => fact.value = value,
            None => self.facts.push(Fact { label: label.into(), value }),
        }
        true
    }

    /// A line the agent printed. Kept only while it starts: what it prints later is not about the start.
    pub fn output(&mut self, line: &str) -> bool {
        let line = line.trim_end();
        if !self.is_running() || line.trim().is_empty() {
            return false;
        }
        let line = match line.char_indices().nth(LINE_CHARS) {
            Some((cut, _)) => format!("{}…", &line[..cut]),
            None => line.to_string(),
        };
        if self.output.len() == OUTPUT_LINES {
            self.output.pop_front();
        }
        self.output.push_back(line);
        true
    }

    /// The AI is ready: the running step is done and any left were not needed.
    pub fn ready(&mut self) -> bool {
        if !self.is_running() {
            return false;
        }
        let now = Instant::now();
        self.finish_running(StepState::Done, now);
        for step in &mut self.steps {
            if step.state == StepState::Pending {
                step.state = StepState::Skipped;
            }
        }
        self.outcome = Outcome::Ready;
        self.ended = Some(now);
        true
    }

    /// The start failed, at the step that was running. Does nothing once the AI was ready: a
    /// session that ends badly later is not a failed start.
    pub fn fail(&mut self, error: impl Into<String>) -> bool {
        if !self.is_running() {
            return false;
        }
        let now = Instant::now();
        self.finish_running(StepState::Failed, now);
        self.outcome = Outcome::Failed;
        self.error = Some(error.into());
        self.ended = Some(now);
        true
    }

    pub fn report(&self) -> Report {
        let now = Instant::now();
        Report {
            agent: self.agent.clone(),
            program: self.program,
            state: match self.outcome {
                Outcome::Running => "running",
                Outcome::Ready => "ready",
                Outcome::Failed => "failed",
            },
            elapsed_ms: ms(self.began, self.ended.unwrap_or(now)),
            error: self.error.clone(),
            steps: self
                .steps
                .iter()
                .map(|s| StepView {
                    id: s.id,
                    label: s.label.clone(),
                    state: s.state,
                    detail: s.detail.clone(),
                    ms: s.started.map(|from| ms(from, s.ended.unwrap_or(now))),
                })
                .collect(),
            facts: self.facts.clone(),
            output: self.output.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps() -> Vec<(&'static str, String)> {
        vec![("a", "First".into()), ("b", "Second".into()), ("c", "Third".into())]
    }

    fn states(s: &Startup) -> Vec<StepState> {
        s.report().steps.iter().map(|s| s.state).collect()
    }

    #[test]
    fn steps_run_in_order_and_the_rest_are_skipped_when_ready() {
        use StepState::*;
        let mut s = Startup::new(1, "Agent", true, steps());
        assert_eq!(states(&s), [Pending, Pending, Pending]);
        assert!(s.report().steps.iter().all(|s| s.ms.is_none()), "no time before a step begins");
        s.begin("a");
        assert_eq!(states(&s), [Running, Pending, Pending]);
        assert!(s.report().steps[0].ms.is_some(), "the running step reports how long it has been going");
        s.begin("b");
        assert_eq!(states(&s), [Done, Running, Pending]);
        assert!(s.ready());
        assert_eq!(states(&s), [Done, Done, Skipped]);
        assert_eq!(s.report().state, "ready");
        // Once ready, nothing about the start changes any more.
        assert!(!s.begin("c"));
        assert!(!s.fail("late"));
        assert!(!s.output("late line"));
        assert_eq!(s.report().error, None);
    }

    #[test]
    fn jumping_ahead_skips_the_steps_in_between() {
        use StepState::*;
        let mut s = Startup::new(1, "Agent", true, steps());
        s.begin("a");
        s.begin("c");
        assert_eq!(states(&s), [Done, Skipped, Running]);
        assert!(!s.begin("nope"), "an unknown step changes nothing");
        assert_eq!(states(&s), [Done, Skipped, Running]);
    }

    #[test]
    fn a_failure_marks_the_step_it_stopped_at() {
        use StepState::*;
        let mut s = Startup::new(1, "Agent", true, steps());
        s.begin("a");
        s.begin("b");
        assert!(s.fail("it broke"));
        assert_eq!(states(&s), [Done, Failed, Pending]);
        let report = s.report();
        assert_eq!(report.state, "failed");
        assert_eq!(report.error.as_deref(), Some("it broke"));
        assert!(!s.ready(), "a failed start does not become ready");
    }

    #[test]
    fn output_keeps_the_newest_lines_and_cuts_long_ones() {
        let mut s = Startup::new(1, "Agent", true, steps());
        assert!(!s.output("   "), "blank lines are left out");
        for i in 0..(OUTPUT_LINES + 5) {
            s.output(&format!("line {i}"));
        }
        let out = s.report().output;
        assert_eq!(out.len(), OUTPUT_LINES);
        assert_eq!(out[0], "line 5");
        assert_eq!(out.last().unwrap(), &format!("line {}", OUTPUT_LINES + 4));
        s.output(&"é".repeat(LINE_CHARS + 10)); // cut on a character, not a byte
        let last = s.report().output.last().unwrap().clone();
        assert_eq!(last.chars().count(), LINE_CHARS + 1);
        assert!(last.ends_with('…'));
    }

    #[test]
    fn facts_are_replaced_by_label() {
        let mut s = Startup::new(1, "Agent", true, steps());
        s.fact("Agent", "x 1.0");
        s.fact("Folder", "C:/ui");
        s.fact("Agent", "x 1.1");
        let facts = s.report().facts;
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0], Fact { label: "Agent".into(), value: "x 1.1".into() });
    }
}
