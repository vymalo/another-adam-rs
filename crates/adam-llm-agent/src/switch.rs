//! A run that goes on at another model, gateway or wire ([ADR 0097], decision 5, amended
//! 2026-11-29).
//!
//! The loop records the binding of each model call it makes ([`LastCall`]). Before the next call it
//! compares that binding with the one the call is about to use ([`classify`]); a difference is a
//! switch ([`SwitchKind`]), and the run tells the person what it costs, and, by default, waits for
//! a yes before it calls ([`SwitchConfirm`](adam_model::SwitchConfirm)). Every switch is a journal
//! record ([`SwitchRecord`]): the notice is a journaled step and so is the person's answer, so a
//! replay after a crash neither asks twice nor calls the model before the decision.
//!
//! [ADR 0097]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md

use adam_model::Wire;
use serde::{Deserialize, Serialize};

/// The tool name a switch's question carries in [`PendingQuestion::tool`](crate::PendingQuestion):
/// there is no tool, and no tool's step is ended when the person answers.
pub const MODEL_SWITCH_TOOL: &str = "adam.model-switch";

/// What a model call was made to: the model alias, the wire of the client and the id of its
/// endpoint. What a provider's opaque items are bound to ([`adam_model::ProviderTurn`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallBinding {
    /// The model alias the request named.
    pub model: String,
    /// The wire of the client.
    pub wire: Wire,
    /// The stable id of the client's endpoint ([`adam_model::ModelClient::endpoint`]); absent when
    /// the client does not say, and then never compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// The binding of the last model call of a run, and what the call said of its prompt: the base of
/// the estimate a switch warns with. Carried by a run that continues this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastCall {
    /// What the call was made to.
    pub binding: CallBinding,
    /// The prompt tokens the call was charged for, cached ones included.
    #[serde(default)]
    pub input_tokens: u64,
    /// The part of them read from the provider's cache, when the provider said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
}

/// What differs between the last call's binding and the next one's. Closed on purpose: a new kind
/// must fail to compile in every host that matches on it. When several differ, the dearest wins
/// (wire, then gateway, then model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchKind {
    /// The same wire and the same endpoint, another model: the cache is lost (it is per model) and
    /// so are the provider's items for the old one.
    Model,
    /// The same wire, another endpoint (another gateway): nothing the provider kept is reused.
    Gateway,
    /// Another wire: the conversation is rendered anew from its neutral fields.
    Wire,
}

impl SwitchKind {
    /// The word a record and a log spell it with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Gateway => "gateway",
            Self::Wire => "wire",
        }
    }
}

/// Who made the switch: decides whether the run may ask. Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchOrigin {
    /// A message picked another model (`model-pick/v1`).
    Pick,
    /// The endpoint refused the model as locked and the run continues on its fallback (ADR 0064):
    /// nobody chose it, so it never waits.
    Fallback,
    /// The deployment changed under the run (another gateway, wire or default model since the last
    /// call).
    Config,
}

/// What became of a switch. Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchDecision {
    /// The run told the person and went on (`MODEL_SWITCH_CONFIRM=off`, a switch nobody chose, a
    /// run nobody can answer).
    Warned,
    /// The run asked and waits for the answer.
    Asked,
    /// The person said yes: the run calls the new binding.
    Confirmed,
    /// The person said anything else: the run stays on the old binding, or ends when it cannot.
    Declined,
}

/// A switch, as the journal and the run's state hold it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchRecord {
    /// The id of the notice, and of the question when the run asked (`switch:<turn>:<n>`).
    pub id: String,
    /// The turn of the call the switch precedes ([`Conversation::turns`](crate::Conversation::turns)).
    pub turn: u32,
    /// The binding of the last call.
    pub from: CallBinding,
    /// The binding the next call would use.
    pub to: CallBinding,
    /// What differs.
    pub kind: SwitchKind,
    /// Who made it.
    pub origin: SwitchOrigin,
    /// The prompt tokens of the last call, which the new binding reads uncached; `0` when unknown.
    #[serde(default)]
    pub prompt_tokens: u64,
    /// The part of them the last call read from the cache, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    /// The alias a refusal keeps the run on, when the deployment still serves it; absent when it
    /// does not (a refusal then ends the run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<String>,
    /// What became of it.
    pub decision: SwitchDecision,
}

/// A switch the run asked about and waits on ([`Conversation::pending_switch`](crate::Conversation::pending_switch)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSwitch {
    /// The switch, with decision [`SwitchDecision::Asked`].
    pub record: SwitchRecord,
}

/// A refusal's effect on the model a run's context names: while the context still names `declined`
/// the run calls `keep`; a message that names another model ends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelHold {
    /// The alias the context names and the person refused.
    pub declined: String,
    /// The alias the run stays on.
    pub keep: String,
}

/// What differs between two bindings, `None` when nothing the run should warn about does.
///
/// Endpoints are compared only when both are known: a client that does not say its endpoint is
/// never reported as having changed gateway.
#[must_use]
pub fn classify(from: &CallBinding, to: &CallBinding) -> Option<SwitchKind> {
    if from.wire != to.wire {
        return Some(SwitchKind::Wire);
    }
    if let (Some(a), Some(b)) = (&from.endpoint, &to.endpoint)
        && a != b
    {
        return Some(SwitchKind::Gateway);
    }
    (from.model != to.model).then_some(SwitchKind::Model)
}

/// What the switch costs, in plain words: what the person reads in the step and, when the run
/// asks, at the head of the question.
#[must_use]
pub fn warning(record: &SwitchRecord) -> String {
    let from = &record.from.model;
    let to = &record.to.model;
    let mut words = match record.kind {
        SwitchKind::Model => {
            format!("This conversation is moving from the model `{from}` to `{to}`.")
        }
        SwitchKind::Gateway => format!(
            "This conversation is moving to another gateway, to call `{to}` (it was `{from}`)."
        ),
        SwitchKind::Wire => format!(
            "This conversation is moving from the `{}` protocol to `{}`, to call `{to}` (it was `{from}`).",
            record.from.wire, record.to.wire
        ),
    };
    words.push_str(" The provider's cache of the conversation is lost, so the next call reads the whole conversation again at full price");
    if record.prompt_tokens > 0 {
        words.push_str(&format!(" (about {} tokens", record.prompt_tokens));
        if let Some(cached) = record.cached_input_tokens.filter(|c| *c > 0) {
            words.push_str(&format!(
                ", {cached} of which the last call read from the cache"
            ));
        }
        words.push(')');
    }
    words.push('.');
    if record.kind == SwitchKind::Wire {
        words.push_str(" The conversation is written again for the other protocol.");
    }
    words.push_str(
        " What the provider kept for the old model, such as encrypted reasoning, is dropped; your messages and the results of the work are not.",
    );
    words
}

/// The question a person reads when the run asks: the warning, then what each answer does.
#[must_use]
pub fn question(record: &SwitchRecord) -> String {
    let refusal = match &record.keep {
        Some(keep) => format!("any other answer keeps `{keep}`"),
        None => format!(
            "any other answer ends this run, because `{}` is not served here any more",
            record.from.model
        ),
    };
    format!(
        "{}\n\nSwitch to `{}`? Answer yes to switch; {refusal}.",
        warning(record),
        record.to.model
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(model: &str, wire: Wire, endpoint: Option<&str>) -> CallBinding {
        CallBinding {
            model: model.into(),
            wire,
            endpoint: endpoint.map(str::to_owned),
        }
    }

    #[test]
    fn each_kind_is_found_and_the_dearest_wins() {
        let base = at("a", Wire::Responses, Some("gw1"));
        assert_eq!(classify(&base, &base), None);
        assert_eq!(
            classify(&base, &at("b", Wire::Responses, Some("gw1"))),
            Some(SwitchKind::Model)
        );
        assert_eq!(
            classify(&base, &at("a", Wire::Responses, Some("gw2"))),
            Some(SwitchKind::Gateway)
        );
        assert_eq!(
            classify(&base, &at("b", Wire::Responses, Some("gw2"))),
            Some(SwitchKind::Gateway)
        );
        assert_eq!(
            classify(&base, &at("b", Wire::Chat, Some("gw2"))),
            Some(SwitchKind::Wire)
        );
    }

    #[test]
    fn an_endpoint_nobody_named_is_never_a_gateway_switch() {
        let known = at("a", Wire::Chat, Some("gw1"));
        let unknown = at("a", Wire::Chat, None);
        assert_eq!(classify(&known, &unknown), None);
        assert_eq!(classify(&unknown, &known), None);
    }

    fn record(kind: SwitchKind, keep: Option<&str>) -> SwitchRecord {
        SwitchRecord {
            id: "switch:3:0".into(),
            turn: 3,
            from: at("old-model", Wire::Chat, None),
            to: at("new-model", Wire::Responses, None),
            kind,
            origin: SwitchOrigin::Pick,
            prompt_tokens: 12_000,
            cached_input_tokens: Some(11_000),
            keep: keep.map(str::to_owned),
            decision: SwitchDecision::Asked,
        }
    }

    #[test]
    fn the_warning_names_the_costs_in_plain_words() {
        let words = warning(&record(SwitchKind::Wire, Some("old-model")));
        for part in [
            "`old-model`",
            "`new-model`",
            "cache",
            "12000 tokens",
            "11000 of which",
            "written again",
            "encrypted reasoning",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
        let model = warning(&record(SwitchKind::Model, None));
        assert!(!model.contains("written again"), "{model}");
    }

    #[test]
    fn the_question_says_what_a_refusal_does() {
        assert!(
            question(&record(SwitchKind::Model, Some("old-model")))
                .contains("any other answer keeps `old-model`")
        );
        assert!(
            question(&record(SwitchKind::Model, None)).contains("any other answer ends this run")
        );
    }
}
