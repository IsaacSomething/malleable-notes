//! The model and thinking-level choices an agent offers the user.
//!
//! An ACP agent reports "session config options" when a session starts and
//! again after each change (switching the model can change which thinking
//! levels exist). Only the two the AI panel shows are kept: the model and the
//! thinking level (ACP calls that category `thought_level`). The agent's own
//! ids, names and values are passed through untouched, so this works for any
//! agent, not just Claude.
//!
//! The list is read from JSON rather than from the protocol crate's types
//! because those enums are `#[non_exhaustive]`: a new kind of option from a
//! newer agent must not break the panel.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

/// Category of the option that picks the model.
pub const MODEL: &str = "model";
/// Category of the option that picks how hard the model thinks.
pub const THOUGHT_LEVEL: &str = "thought_level";

/// One entry of a picker.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One picker: what the AI panel draws as a drop-down.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OptionView {
    /// The agent's id for the option; what gets sent back to change it.
    pub id: String,
    /// Label, for example "Model" or "Effort".
    pub name: String,
    /// [`MODEL`] or [`THOUGHT_LEVEL`].
    pub category: String,
    /// The value in force now.
    pub current: String,
    pub choices: Vec<Choice>,
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// The value of an agent's permission mode in which it asks before acting. Claude Code calls it
/// "Manual".
pub const ASK_FIRST: &str = "default";

/// A select's choices. They are either a flat list or grouped; groups are flattened.
fn entries(option: &Value) -> impl Iterator<Item = &Value> {
    option["options"].as_array().into_iter().flatten().flat_map(|entry| match entry["options"].as_array() {
        Some(group) => group.as_slice(),
        None => std::slice::from_ref(entry),
    })
}

/// The id of the permission-mode option that has to be set to [`ASK_FIRST`], or `None` when the
/// agent already asks or offers no such mode (Codex's modes are named differently).
///
/// Claude Code's adapter starts in `auto` mode, where it approves much by itself. The app promises
/// to ask, and answers for its own tools itself, so every session is switched.
pub fn ask_first_step<T: Serialize>(options: &[T]) -> Option<String> {
    let options = serde_json::to_value(options).ok()?;
    let mode = options.as_array()?.iter().find(|o| o["category"] == "mode" && o["type"] == "select")?;
    let offered = entries(mode).any(|c| c["value"] == ASK_FIRST);
    if !offered || mode["currentValue"] == ASK_FIRST {
        return None;
    }
    text(&mode["id"])
}

/// Pick the model and thinking-level selects out of an agent's option list
/// (the JSON form of ACP `SessionConfigOption`s). Model comes first.
pub fn views_from_json(options: &Value) -> Vec<OptionView> {
    let mut out: Vec<OptionView> = Vec::new();
    for o in options.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(category) = o["category"].as_str().filter(|c| *c == MODEL || *c == THOUGHT_LEVEL) else {
            continue;
        };
        // Toggles and anything else that is not a drop-down are not shown.
        if o["type"].as_str() != Some("select") {
            continue;
        }
        let (Some(id), Some(current)) = (text(&o["id"]), text(&o["currentValue"])) else { continue };
        let mut choices = Vec::new();
        for c in entries(o) {
            if let Some(value) = text(&c["value"]) {
                choices.push(Choice {
                    name: text(&c["name"]).filter(|n| !n.is_empty()).unwrap_or_else(|| value.clone()),
                    description: text(&c["description"]).filter(|d| !d.is_empty()),
                    value,
                });
            }
        }
        if choices.is_empty() || out.iter().any(|v| v.category == category) {
            continue; // nothing to pick, or a second option of a kind already shown
        }
        out.push(OptionView {
            name: text(&o["name"]).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
            category: category.to_string(),
            id,
            current,
            choices,
        });
    }
    out.sort_by_key(|v| v.category != MODEL);
    out
}

/// [`views_from_json`] for the protocol crate's own option type.
pub fn views<T: Serialize>(options: &[T]) -> Vec<OptionView> {
    serde_json::to_value(options).map(|v| views_from_json(&v)).unwrap_or_default()
}

/// True when `value` is one of the choices the agent offers for option `id`.
/// What the panel sends is checked against this, never forwarded blindly.
pub fn accepts(views: &[OptionView], id: &str, value: &str) -> bool {
    views.iter().any(|v| v.id == id && v.choices.iter().any(|c| c.value == value))
}

/// The next change needed to bring the agent to what the user picked last time,
/// for the option of `category`: `(id, value)`, or `None` when it already matches,
/// nothing was saved or the saved value is no longer offered.
///
/// The model must be restored before the thinking level, because the levels on
/// offer depend on the model: call this again with the agent's refreshed list.
pub fn restore_step(
    views: &[OptionView],
    saved: &BTreeMap<String, String>,
    category: &str,
) -> Option<(String, String)> {
    let option = views.iter().find(|v| v.category == category)?;
    let want = saved.get(&option.id)?;
    (*want != option.current && option.choices.iter().any(|c| c.value == *want))
        .then(|| (option.id.clone(), want.clone()))
}

/// One choice in words, as the panel names it: "Model: Opus 5.5", "Level: High" (the AI's own
/// names; the value itself when the option or the value is not on offer).
pub fn describe_choice(views: &[OptionView], id: &str, value: &str) -> String {
    let Some(view) = views.iter().find(|v| v.id == id) else { return format!("{id}: {value}") };
    let label = if view.category == THOUGHT_LEVEL { "Level" } else { view.name.as_str() };
    let name = view.choices.iter().find(|c| c.value == value).map_or(value, |c| c.name.as_str());
    format!("{label}: {name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn choices_are_described_in_the_panels_words() {
        let views = views_from_json(&claude());
        assert_eq!(describe_choice(&views, "model", "opus"), "Model: Opus 5.5");
        assert_eq!(describe_choice(&views, "effort", "max"), "Level: Max");
        assert_eq!(describe_choice(&views, "effort", "weird"), "Level: weird");
        assert_eq!(describe_choice(&views, "nope", "x"), "nope: x");
    }

    /// What the Claude adapter really sent (trimmed), including options we ignore.
    fn claude() -> Value {
        json!([
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "auto",
             "options": [{"value": "default", "name": "Manual"}]},
            {"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": "xhigh",
             "options": [{"value": "default", "name": "Default"}, {"value": "low", "name": "Low"}, {"value": "max", "name": "Max"}]},
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "sonnet",
             "options": [
                {"value": "opus", "name": "Opus 5.5", "description": "For complex work"},
                {"value": "sonnet", "name": "Sonnet 5.5", "description": ""}]},
            {"id": "agent", "name": "Agent", "type": "select", "currentValue": "default", "options": [{"value": "default", "name": "Default"}]},
            {"id": "fast", "name": "Fast", "category": "model_config", "type": "select", "currentValue": "off",
             "options": [{"value": "on", "name": "On"}]}
        ])
    }

    #[test]
    fn an_agent_that_decides_for_itself_is_switched_to_asking() {
        let step = |v: Value| ask_first_step(v.as_array().unwrap());
        assert_eq!(step(claude()), Some("mode".into()), "Claude Code starts in auto");

        let mode = |current: &str, values: &[&str]| {
            let options: Vec<Value> = values.iter().map(|v| json!({"value": v, "name": v})).collect();
            json!([{"id": "mode", "category": "mode", "type": "select", "currentValue": current, "options": options}])
        };
        assert_eq!(step(mode("bypassPermissions", &["default", "bypassPermissions"])), Some("mode".into()));
        assert_eq!(step(mode("default", &["default", "auto"])), None, "already asks");
        // Codex's modes have other names: left alone rather than guessed at.
        assert_eq!(step(mode("agent", &["read-only", "agent"])), None);
        // "default" as the value of something that is not the permission mode.
        assert_eq!(step(json!([{"id": "agent", "type": "select", "currentValue": "x", "options": [{"value": "default"}]}])), None);
        assert_eq!(step(json!([])), None);
    }

    #[test]
    fn only_the_model_and_thinking_level_are_kept_model_first() {
        let v = views_from_json(&claude());
        assert_eq!(v.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["model", "effort"]);
        assert_eq!(v[0].current, "sonnet");
        assert_eq!(v[0].choices[0].name, "Opus 5.5");
        assert_eq!(v[0].choices[0].description.as_deref(), Some("For complex work"));
        assert_eq!(v[0].choices[1].description, None, "an empty description is dropped");
        assert_eq!(v[1].category, THOUGHT_LEVEL);
        assert_eq!(v[1].choices.len(), 3);
    }

    #[test]
    fn grouped_choices_are_flattened_and_odd_options_are_skipped() {
        let v = views_from_json(&json!([
            {"id": "m", "name": "Model", "category": "model", "type": "select", "currentValue": "a",
             "options": [{"group": "g1", "name": "One", "options": [{"value": "a", "name": "A"}]},
                         {"group": "g2", "name": "Two", "options": [{"value": "b"}]}]},
            // A toggle in the model category, an option with no choices, one with no current value.
            {"id": "t", "name": "T", "category": "model", "type": "boolean", "currentValue": true},
            {"id": "e", "name": "E", "category": "thought_level", "type": "select", "currentValue": "x", "options": []},
            {"id": "n", "name": "N", "category": "thought_level", "type": "select", "options": [{"value": "x"}]}
        ]));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(v[0].choices[1].name, "b", "a missing name falls back to the value");
        assert!(views_from_json(&Value::Null).is_empty());
        assert!(views_from_json(&json!({"not": "a list"})).is_empty());
    }

    #[test]
    fn only_offered_choices_are_accepted() {
        let v = views_from_json(&claude());
        assert!(accepts(&v, "model", "opus"));
        assert!(accepts(&v, "effort", "max"));
        assert!(!accepts(&v, "model", "gpt-9"), "a value the agent never offered");
        assert!(!accepts(&v, "effort", "opus"), "a value from another option");
        assert!(!accepts(&v, "mode", "default"), "options the panel does not show");
        assert!(!accepts(&v, "../x", "low"));
    }

    #[test]
    fn restoring_applies_only_what_differs_and_is_still_offered() {
        let v = views_from_json(&claude());
        let saved = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let s = saved(&[("model", "opus"), ("effort", "low")]);
        assert_eq!(restore_step(&v, &s, MODEL), Some(("model".into(), "opus".into())));
        assert_eq!(restore_step(&v, &s, THOUGHT_LEVEL), Some(("effort".into(), "low".into())));
        // Already in force: nothing to do.
        assert_eq!(restore_step(&v, &saved(&[("model", "sonnet")]), MODEL), None);
        // Gone from the agent's list (a retired model): leave the agent's own setting.
        assert_eq!(restore_step(&v, &saved(&[("model", "claude-2")]), MODEL), None);
        // Nothing saved.
        assert_eq!(restore_step(&v, &BTreeMap::new(), MODEL), None);
        // No such option reported (an agent without a thinking level).
        assert_eq!(restore_step(&v[..1], &s, THOUGHT_LEVEL), None);
    }
}
