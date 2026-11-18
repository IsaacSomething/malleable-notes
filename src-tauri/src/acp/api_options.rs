//! The model and thinking pickers for API providers (Ollama, OpenAI and the like).
//!
//! A command-line agent reports its own options over ACP (see [`super::options`]). An API
//! provider has no such thing, so the app makes the same pickers up from what the service
//! says: the models it lists and, for Ollama, which of them can think. They are shown by
//! the panel exactly like an agent's, so the panel needs no special case.
//!
//! What is sent for a thinking choice depends on the service:
//! * Ollama: `think`, a true/false for most thinking models, or `low`/`medium`/`high` for
//!   the gpt-oss family;
//! * OpenAI-style services: `reasoning_effort` (`low`/`medium`/`high`). Not every model
//!   accepts it, so nothing is sent until the user picks a level.

use std::collections::BTreeMap;
use std::time::Duration;

use super::options::{Choice, OptionView, MODEL, THOUGHT_LEVEL};
use crate::ai::{probe, ResolvedApi};
use crate::config::Protocol;

/// Ids of the two pickers, as the panel sends them back.
pub const MODEL_ID: &str = "model";
pub const THINKING_ID: &str = "thinking";
/// The choice that sends nothing and leaves the decision to the service.
pub const DEFAULT: &str = "default";

/// What a model can do about thinking, which decides what the picker offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thinking {
    /// Nothing to choose: no picker.
    Unsupported,
    /// Think or don't.
    OnOff,
    /// How hard: low, medium or high.
    Levels,
}

/// What was learned from the service about its models.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Models worth offering, sorted.
    pub models: Vec<String>,
    /// Ollama only: how each installed model can think.
    pub thinking: BTreeMap<String, Thinking>,
    /// Ollama only: whether each installed model can see images (only models that said).
    pub vision: BTreeMap<String, bool>,
}

/// Whether the provider's current model takes images: known for Ollama (each model says), unknown
/// (`None`) for OpenAI-style services, which are then simply sent the image and may refuse it.
pub fn accepts_images(api: &ResolvedApi, facts: &Facts) -> Option<bool> {
    match api.protocol {
        Protocol::Ollama => facts.vision.get(&api.model).copied(),
        Protocol::Openai => None,
    }
}

/// How an installed Ollama model can think.
pub fn ollama_thinking(name: &str, can_think: bool) -> Thinking {
    match (can_think, name.to_ascii_lowercase().starts_with("gpt-oss")) {
        (false, _) => Thinking::Unsupported,
        // gpt-oss takes a level, not a yes/no.
        (true, true) => Thinking::Levels,
        (true, false) => Thinking::OnOff,
    }
}

/// True unless the id plainly names something other than a chat model.
fn looks_like_chat_model(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !["embed", "whisper", "tts", "dall-e", "moderation", "rerank", "transcribe", "image"]
        .iter()
        .any(|word| id.contains(word))
}

/// Ask the service which models it has. Never fails: a service that is down or slow just
/// means no model list, and the panel then shows no model picker.
pub async fn fetch(api: &ResolvedApi) -> Facts {
    let key = api.api_key.as_deref();
    match api.protocol {
        Protocol::Ollama => {
            let found = tokio::time::timeout(Duration::from_secs(8), probe::ollama_models(&api.base_url, key)).await;
            let Ok(Ok(models)) = found else { return Facts::default() };
            let mut facts = Facts::default();
            for m in models {
                facts.thinking.insert(m.name.clone(), ollama_thinking(&m.name, m.thinking));
                if let Some(vision) = m.vision {
                    facts.vision.insert(m.name.clone(), vision);
                }
                // A model that says it can't use tools (an embedding model, say) is of no use here.
                if m.tools != Some(false) {
                    facts.models.push(m.name);
                }
            }
            facts.models.sort();
            facts
        }
        Protocol::Openai => {
            let found =
                tokio::time::timeout(Duration::from_secs(5), probe::list_models(api.protocol, &api.base_url, key)).await;
            let Ok(Ok(ids)) = found else { return Facts::default() };
            Facts { models: ids.into_iter().filter(|id| looks_like_chat_model(id)).collect(), ..Facts::default() }
        }
    }
}

/// The model picker, or `None` when there is nothing to choose between.
fn model_view(current: &str, models: &[String]) -> Option<OptionView> {
    let mut names: Vec<&str> = models.iter().map(String::as_str).collect();
    if !current.is_empty() && !names.contains(&current) {
        names.push(current); // the one in use is always on the list
        names.sort_unstable();
    }
    (names.len() > 1).then(|| OptionView {
        id: MODEL_ID.into(),
        name: "Model".into(),
        category: MODEL.into(),
        current: current.into(),
        choices: names.iter().map(|n| choice(n, n, None)).collect(),
    })
}

fn choice(value: &str, name: &str, description: Option<&str>) -> Choice {
    Choice { value: value.into(), name: name.into(), description: description.map(str::to_string) }
}

/// The thinking picker for what the model supports, showing `saved` when it is one of the choices.
fn thinking_view(kind: Thinking, saved: &str) -> Option<OptionView> {
    let mut choices = vec![choice(DEFAULT, "Default", Some("Let the service decide"))];
    match kind {
        Thinking::Unsupported => return None,
        Thinking::OnOff => choices.extend([choice("on", "On", None), choice("off", "Off", None)]),
        Thinking::Levels => choices.extend([
            choice("low", "Low", None),
            choice("medium", "Medium", None),
            choice("high", "High", Some("Some models ignore or reject this")),
        ]),
    }
    let current = if choices.iter().any(|c| c.value == saved) { saved } else { DEFAULT };
    Some(OptionView {
        id: THINKING_ID.into(),
        name: "Thinking".into(),
        category: THOUGHT_LEVEL.into(),
        current: current.into(),
        choices,
    })
}

/// What `model` can do about thinking on this service.
fn thinking_for(protocol: Protocol, model: &str, facts: &Facts) -> Thinking {
    match protocol {
        // Unknown from the service's side: offer levels, and send them only when asked.
        Protocol::Openai => Thinking::Levels,
        Protocol::Ollama => facts.thinking.get(model).copied().unwrap_or(Thinking::Unsupported),
    }
}

/// The pickers to show for `model`, and the thinking value to send with each request
/// (`None` = send nothing). `saved_thinking` is what the user picked before.
pub fn build(protocol: Protocol, model: &str, facts: &Facts, saved_thinking: Option<&str>) -> (Vec<OptionView>, Option<String>) {
    let mut views = Vec::new();
    views.extend(model_view(model, &facts.models));
    let mut send = None;
    if let Some(v) = thinking_view(thinking_for(protocol, model, facts), saved_thinking.unwrap_or(DEFAULT)) {
        if v.current != DEFAULT {
            send = Some(v.current.clone());
        }
        views.push(v);
    }
    (views, send)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(models: &[&str], thinking: &[(&str, Thinking)]) -> Facts {
        Facts {
            models: models.iter().map(|m| m.to_string()).collect(),
            thinking: thinking.iter().map(|(n, t)| (n.to_string(), *t)).collect(),
            ..Facts::default()
        }
    }

    #[test]
    fn ollama_models_think_on_off_except_gpt_oss_which_takes_levels() {
        assert_eq!(ollama_thinking("qwen3.5:9b", true), Thinking::OnOff);
        assert_eq!(ollama_thinking("GPT-OSS:20b", true), Thinking::Levels);
        assert_eq!(ollama_thinking("qwen3-coder:30b", false), Thinking::Unsupported);
    }

    #[test]
    fn the_model_picker_always_includes_the_model_in_use_and_hides_when_there_is_no_choice() {
        let f = facts(&["a", "c"], &[]);
        let (views, _) = build(Protocol::Ollama, "b", &f, None);
        let model = &views[0];
        assert_eq!(model.id, MODEL_ID);
        assert_eq!(model.category, MODEL);
        assert_eq!(model.current, "b");
        assert_eq!(model.choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        // A service that is down lists nothing: only the model in use, so no picker.
        assert!(build(Protocol::Ollama, "b", &Facts::default(), None).0.is_empty());
        // One model that is also the one in use is no choice either.
        assert!(build(Protocol::Ollama, "a", &facts(&["a"], &[]), None).0.is_empty());
    }

    #[test]
    fn thinking_choices_follow_what_the_model_supports() {
        let f = facts(
            &["think", "plain", "oss"],
            &[("think", Thinking::OnOff), ("plain", Thinking::Unsupported), ("oss", Thinking::Levels)],
        );
        let values = |model: &str| -> Option<Vec<String>> {
            build(Protocol::Ollama, model, &f, None).0.into_iter().find(|v| v.id == THINKING_ID).map(|v| v.choices.into_iter().map(|c| c.value).collect())
        };
        assert_eq!(values("think").unwrap(), ["default", "on", "off"]);
        assert_eq!(values("oss").unwrap(), ["default", "low", "medium", "high"]);
        assert_eq!(values("plain"), None, "no picker for a model that cannot think");
        assert_eq!(values("never-heard-of"), None);
        // OpenAI-style services get levels whatever the model, since nothing says otherwise.
        let (views, _) = build(Protocol::Openai, "gpt-x", &Facts::default(), None);
        assert_eq!(views[0].choices.len(), 4);
    }

    #[test]
    fn nothing_is_sent_until_a_level_is_chosen_and_a_stale_choice_is_ignored() {
        let f = facts(&["think", "oss"], &[("think", Thinking::OnOff), ("oss", Thinking::Levels)]);
        assert_eq!(build(Protocol::Ollama, "think", &f, None).1, None);
        assert_eq!(build(Protocol::Ollama, "think", &f, Some("default")).1, None);
        assert_eq!(build(Protocol::Ollama, "think", &f, Some("off")).1.as_deref(), Some("off"));
        assert_eq!(build(Protocol::Ollama, "oss", &f, Some("high")).1.as_deref(), Some("high"));
        // "high" was picked for another model; this one only knows on/off, so nothing is sent
        // and the picker shows Default.
        let (views, send) = build(Protocol::Ollama, "think", &f, Some("high"));
        assert_eq!(send, None);
        assert_eq!(views.iter().find(|v| v.id == THINKING_ID).unwrap().current, DEFAULT);
    }

    #[test]
    fn plain_non_chat_models_are_left_out_of_an_openai_style_list() {
        assert!(looks_like_chat_model("gpt-5"));
        assert!(looks_like_chat_model("llama-3.3-70b"));
        for id in ["text-embedding-3-small", "whisper-1", "gpt-4o-mini-tts", "dall-e-3", "omni-moderation-latest", "gpt-image-1"] {
            assert!(!looks_like_chat_model(id), "{id}");
        }
    }
}
