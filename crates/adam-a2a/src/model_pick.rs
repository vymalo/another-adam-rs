//! `model-pick/v1`: the model a message names for its run.
//!
//! A client that lets the person pick the model names the **alias** for each message, in the
//! message's metadata under [`MODEL_PICK_EXTENSION`], as `{"model": "<alias>"}`. The card lists the
//! aliases the deployment offers, `params.choices`, and a message may name only one of them
//! (ADR 0064, amended 2026-11-23).
//!
//! Three rules keep the reading honest:
//!
//! * **Only an activated extension is read.** A message whose request did not name the extension
//!   carries no pick, whatever its metadata says. Activation is the caller's check
//!   ([`Caller::has_extension`](crate::Caller::has_extension)), as for every extension; the runtime
//!   wires it.
//! * **Only an offered alias is accepted, fail closed.** A pick outside [`ModelChoices::aliases`]
//!   is refused with [`MODEL_NOT_OFFERED`] and the choices, before anything is written. The one
//!   exception is the name of a person's own model (`own.` and a well-formed name,
//!   [`adam_model::is_own_model_alias`]): it passes unchanged, is never listed, and the gateway
//!   decides whether it is the caller's.
//! * **The gateway still decides.** A pick is a request, never an authorisation: the model call
//!   goes through the deployment's gateway as any other, and a locked model is refused there
//!   (`model_locked`, ADR 0067).
//!
//! Each choice also carries the deployment's **endpoint label** for its alias, when
//! `MODEL_ALIASES_FILE` names one ([`ModelProfiles::endpoint_of`](adam_model::ModelProfiles::endpoint_of),
//! ANR-623): a label only, never a provider, a host, a URL or a key. A deployment that names none
//! lists no `endpoint`, and a malformed label is omitted rather than guessed.
//!
//! So a client can draw a picker that **names the default** and shows each model's levels, the entry
//! also carries, all additive and all optional:
//!
//! * `params.defaultModel`: the alias of the agent's **own** model, the one that answers a message
//!   that names no pick. It is left out of `choices` and is **not** a pick: naming it is refused like
//!   any alias outside the list, so a client that means the default sends no pick. The member is not
//!   called `default`: a client may read `default` as one of the `choices` (the orchestrator does,
//!   and counts a card whose `default` is no choice as malformed);
//! * `params.defaultEfforts`: the reasoning levels that model takes, lowest first (the profile's
//!   `reasoningEfforts`), when it lists any;
//! * `efforts` beside a choice's `id`: the levels that model's profile lists, lowest first, when it
//!   lists any.
//!
//! A message that picks a model and names a reasoning effort (`reasoning/v1`) is checked against the
//! **picked** model's levels when the card lists them for it, not the agent's own.

use std::collections::{BTreeMap, HashSet};

use a2a::Message;
use serde_json::{Value, json};

use crate::extensions::MODEL_PICK_EXTENSION;
use adam_model::{ModelProfiles, ReasoningEffort};

/// The member of the entry under [`MODEL_PICK_EXTENSION`] that carries the alias:
/// `{"model": "alias-a"}`. It is part of the wire: clients and agents read it by name.
pub const MODEL_PICK_MEMBER: &str = "model";

/// The code a refusal carries, first in the sentence, so a client can tell a pick outside the
/// card's choices from any other `InvalidParams`: `model_not_offered`.
pub const MODEL_NOT_OFFERED: &str = "model_not_offered";

/// The model aliases a served agent offers a message to pick: what the card's `model-pick/v1`
/// entry advertises (`params.choices`) and what a message's `model` is checked against.
///
/// The deployment's list is the models of `MODEL_ALIASES_FILE` that this agent can be bound to, its
/// own model left out; an agent the deployment gives one alias offers none, so its card lists no
/// extension. Each choice may also carry the deployment's endpoint label for that alias
/// ([`Self::endpoint_of`], ANR-623).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoices {
    aliases: Vec<String>,
    /// The endpoint label of each offered alias that names one, and only those: the label is a
    /// property of the choice, so it never outlives the alias.
    endpoints: BTreeMap<String, String>,
    /// The reasoning levels of each offered alias whose profile lists any, lowest first.
    efforts: BTreeMap<String, Vec<ReasoningEffort>>,
    /// The agent's own model, left out of the choices, and the levels it takes.
    default: Option<DefaultModel>,
}

/// The agent's own model: what answers a message that names no pick.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DefaultModel {
    alias: String,
    efforts: Vec<ReasoningEffort>,
}

/// The levels `profiles` lists for `alias`, lowest first, each once; empty when it lists none.
fn levels_of(profiles: &ModelProfiles, alias: &str) -> Vec<ReasoningEffort> {
    let named = profiles
        .profile(alias)
        .and_then(|profile| profile.reasoning_efforts.as_deref())
        .unwrap_or_default();
    ReasoningEffort::ALL
        .into_iter()
        .filter(|effort| named.contains(effort))
        .collect()
}

impl ModelChoices {
    /// The empty set: no model is offered, so no card lists the extension.
    pub fn new() -> Self {
        Self::default()
    }

    /// The choices `aliases`, in the order given, each once, blank ones left out.
    pub fn from_aliases<I, S>(aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut seen = HashSet::new();
        Self {
            aliases: aliases
                .into_iter()
                .map(Into::into)
                .filter(|alias| !alias.trim().is_empty())
                .filter(|alias| seen.insert(alias.clone()))
                .collect(),
            endpoints: BTreeMap::new(),
            efforts: BTreeMap::new(),
            default: None,
        }
    }

    /// The choices `aliases` with the endpoint label each one's profile names in `profiles`
    /// (ANR-623): the same list [`Self::from_aliases`] builds, each offered alias carrying its
    /// profile's `endpoint` when the deployment names a well-formed one.
    ///
    /// A profile that names no endpoint, and a malformed one, leave the choice without a label.
    pub fn from_profiles<I, S>(aliases: I, profiles: &ModelProfiles) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut choices = Self::from_aliases(aliases);
        choices.endpoints = choices
            .aliases
            .iter()
            .filter_map(|alias| {
                profiles
                    .endpoint_of(alias)
                    .map(|endpoint| (alias.clone(), endpoint.to_owned()))
            })
            .collect();
        choices.efforts = choices
            .aliases
            .iter()
            .map(|alias| (alias.clone(), levels_of(profiles, alias)))
            .filter(|(_, levels)| !levels.is_empty())
            .collect();
        choices
    }

    /// `self` naming `alias`, the agent's **own** model, as the default, with the levels its profile
    /// lists in `profiles`. The default is left out of the choices and is not a pick: [`Self::offers`]
    /// still refuses it. A blank alias, and one that is itself a choice, name no default.
    #[must_use]
    pub fn with_default(mut self, alias: &str, profiles: &ModelProfiles) -> Self {
        self.default = (!alias.trim().is_empty() && !self.offers(alias)).then(|| DefaultModel {
            alias: alias.to_owned(),
            efforts: levels_of(profiles, alias),
        });
        self
    }

    /// The alias of the agent's own model, when the deployment named it ([`Self::with_default`]).
    pub fn default_alias(&self) -> Option<&str> {
        self.default.as_ref().map(|default| default.alias.as_str())
    }

    /// The levels the agent's own model takes, lowest first; empty when none or no default.
    pub fn default_efforts(&self) -> &[ReasoningEffort] {
        self.default
            .as_ref()
            .map(|default| default.efforts.as_slice())
            .unwrap_or_default()
    }

    /// The levels the offered `alias`'s profile lists, lowest first; empty when it lists none or is
    /// not offered.
    pub fn efforts_of(&self, alias: &str) -> &[ReasoningEffort] {
        self.efforts
            .get(alias)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Whether any offered model, or the agent's own, lists a reasoning level: what makes a card
    /// list `reasoning/v1` even when the agent's own model lists none.
    pub fn lists_efforts(&self) -> bool {
        !self.efforts.is_empty() || !self.default_efforts().is_empty()
    }

    /// The aliases offered, in the order the deployment lists them.
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }

    /// The endpoint label the deployment names for `alias`, when it names one: its own name for the
    /// model's endpoint, never a provider, a host, a URL or a key.
    pub fn endpoint_of(&self, alias: &str) -> Option<&str> {
        self.endpoints.get(alias).map(String::as_str)
    }

    /// The choices as the card's `params.choices` lists them: each `{"id": "<alias>"}`, with
    /// `"endpoint": "<label>"` beside the `id` when the deployment names one and `"efforts": [..]`
    /// (lowest first) when its profile lists levels. `label` is left out: the alias is the name a
    /// person reads, and a client falls back to the `id`.
    pub fn entries(&self) -> Vec<Value> {
        self.aliases
            .iter()
            .map(|alias| {
                let mut entry = serde_json::Map::new();
                entry.insert("id".into(), json!(alias));
                if let Some(endpoint) = self.endpoint_of(alias) {
                    entry.insert("endpoint".into(), json!(endpoint));
                }
                let levels = self.efforts_of(alias);
                if !levels.is_empty() {
                    entry.insert("efforts".into(), json!(effort_words(levels)));
                }
                Value::Object(entry)
            })
            .collect()
    }

    /// The members the card's `model-pick/v1` params carry beside `choices`: `defaultModel` (the alias of
    /// the agent's own model) and `defaultEfforts` (its levels, when it lists any). Empty when no
    /// default is named.
    pub fn default_params(&self) -> Vec<(&'static str, Value)> {
        let Some(default) = &self.default else {
            return Vec::new();
        };
        let mut members = vec![("defaultModel", json!(default.alias))];
        if !default.efforts.is_empty() {
            members.push(("defaultEfforts", json!(effort_words(&default.efforts))));
        }
        members
    }

    /// Whether the agent offers no model at all.
    pub fn is_empty(&self) -> bool {
        self.aliases.is_empty()
    }

    /// Whether `alias` is one of the offered models.
    pub fn offers(&self, alias: &str) -> bool {
        self.aliases.iter().any(|offered| offered == alias)
    }

    /// The model `message` names for its run, from
    /// `metadata[MODEL_PICK_EXTENSION] = {"model": "<alias>"}`.
    ///
    /// Activation is the caller's to check, as for every extension: only a request that named
    /// [`MODEL_PICK_EXTENSION`] (`Caller::has_extension`) may call this, and the runtime wires it. A
    /// missing entry, an entry that is not an object, a missing, blank or non-string
    /// [`MODEL_PICK_MEMBER`], and an alias [`Self::offers`] does not list are each a refusal that
    /// begins with [`MODEL_NOT_OFFERED`] and names the choices. Other members of the entry are
    /// ignored.
    ///
    /// # Errors
    ///
    /// The refusal sentence, to be the `InvalidParams` message.
    pub fn requested(&self, message: &Message) -> Result<String, String> {
        let entry = message
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get(MODEL_PICK_EXTENSION))
            .ok_or_else(|| {
                self.refusal(format!(
                    "the message activates {MODEL_PICK_EXTENSION} and names no model: put \
                     {{\"{MODEL_PICK_MEMBER}\": ..}} in its metadata under that URI"
                ))
            })?;
        let object = entry.as_object().ok_or_else(|| {
            self.refusal(format!(
                "the message's {MODEL_PICK_EXTENSION} entry is not an object"
            ))
        })?;
        let alias = object
            .get(MODEL_PICK_MEMBER)
            .and_then(Value::as_str)
            .filter(|alias| !alias.trim().is_empty())
            .ok_or_else(|| {
                self.refusal(format!(
                    "the message's {MODEL_PICK_EXTENSION} entry has no string \
                     {MODEL_PICK_MEMBER:?}"
                ))
            })?;
        // A person's own model is the gateway's to judge (it knows whose it is): the shape passes, the
        // name is not in the choices, and a call to it by anyone else is refused there.
        if !self.offers(alias) && !adam_model::is_own_model_alias(alias) {
            return Err(self.refusal(format!(
                "the message names the model {alias:?}, which this agent does not offer"
            )));
        }
        Ok(alias.to_owned())
    }

    /// `MODEL_NOT_OFFERED: <why>; it offers <the choices>`, the sentence of every refusal.
    fn refusal(&self, why: String) -> String {
        let offers = if self.aliases.is_empty() {
            "no model".to_owned()
        } else {
            self.aliases.join(", ")
        };
        format!("{MODEL_NOT_OFFERED}: {why}; it offers {offers}")
    }
}

/// The wire words of `levels`.
fn effort_words(levels: &[ReasoningEffort]) -> Vec<&'static str> {
    levels.iter().map(|effort| effort.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use a2a::{Part, Role};
    use std::collections::HashMap;

    fn choices() -> ModelChoices {
        ModelChoices::from_aliases(["alias-a", "alias-b"])
    }

    fn saying(entry: Option<Value>) -> Message {
        let mut message = Message::new(Role::User, vec![Part::text("go")]);
        message.metadata =
            entry.map(|entry| HashMap::from([(MODEL_PICK_EXTENSION.to_owned(), entry)]));
        message
    }

    fn refused(message: &Message) -> String {
        choices().requested(message).expect_err("refused")
    }

    #[test]
    fn the_choices_are_the_deployments_each_once_in_order() {
        let set = ModelChoices::from_aliases(["alias-b", " ", "alias-a", "alias-b"]);
        assert_eq!(set.aliases(), ["alias-b", "alias-a"]);
        assert!(!set.is_empty());
        assert!(set.offers("alias-a"));
        assert!(!set.offers("alias-c"));
        assert!(ModelChoices::new().is_empty());
        assert!(!ModelChoices::new().offers("alias-a"));
        // No endpoint label is invented for a list built from aliases alone.
        assert_eq!(
            set.entries(),
            [
                serde_json::json!({"id": "alias-b"}),
                serde_json::json!({"id": "alias-a"})
            ]
        );
        assert_eq!(set.endpoint_of("alias-a"), None);
    }

    #[test]
    fn a_choice_carries_the_endpoint_label_its_profile_names() {
        use adam_model::ModelProfiles;

        let profiles = ModelProfiles::parse_json(
            r#"{"profiles": {
                "alias-a": {"endpoint": "gateway-a"},
                "alias-b": {"endpoint": "   "}
            }}"#,
        )
        .expect("valid profiles");
        let set = ModelChoices::from_profiles(["alias-a", "alias-b", "unprofiled"], &profiles);
        assert_eq!(set.aliases(), ["alias-a", "alias-b", "unprofiled"]);
        assert_eq!(set.endpoint_of("alias-a"), Some("gateway-a"));
        // A malformed label and a model with no profile are both absent, never guessed.
        assert_eq!(set.endpoint_of("alias-b"), None);
        assert_eq!(set.endpoint_of("unprofiled"), None);
        assert_eq!(
            set.entries(),
            [
                serde_json::json!({"id": "alias-a", "endpoint": "gateway-a"}),
                serde_json::json!({"id": "alias-b"}),
                serde_json::json!({"id": "unprofiled"}),
            ]
        );
        // A choice the deployment does not offer never carries a label.
        assert_eq!(set.endpoint_of("not-offered"), None);
    }

    #[test]
    fn an_offered_alias_is_the_pick() {
        for alias in ["alias-a", "alias-b"] {
            assert_eq!(
                choices().requested(&saying(Some(
                    serde_json::json!({ MODEL_PICK_MEMBER: alias })
                ))),
                Ok(alias.to_owned())
            );
        }
    }

    #[test]
    fn other_members_of_the_entry_are_ignored() {
        assert_eq!(
            choices().requested(&saying(Some(serde_json::json!({
                MODEL_PICK_MEMBER: "alias-a",
                "why": "the person's",
            })))),
            Ok("alias-a".to_owned())
        );
    }

    #[test]
    fn a_missing_entry_is_refused_naming_the_choices() {
        let error = refused(&saying(None));
        assert!(error.starts_with(MODEL_NOT_OFFERED), "{error}");
        assert!(error.contains(MODEL_PICK_EXTENSION), "{error}");
        assert!(error.contains("alias-a, alias-b"), "{error}");
        // No choice is said as none, never as an empty list.
        let error = ModelChoices::new()
            .requested(&saying(None))
            .expect_err("refused");
        assert!(error.contains("offers no model"), "{error}");
    }

    #[test]
    fn an_entry_that_is_not_an_object_is_refused() {
        for entry in [
            serde_json::json!("alias-a"),
            serde_json::json!(["alias-a"]),
            serde_json::json!(3),
            serde_json::json!(null),
        ] {
            let error = refused(&saying(Some(entry.clone())));
            assert!(error.starts_with(MODEL_NOT_OFFERED), "{entry}: {error}");
            assert!(error.contains("not an object"), "{entry}: {error}");
            assert!(error.contains("alias-a, alias-b"), "{entry}: {error}");
        }
    }

    #[test]
    fn a_missing_blank_or_non_string_model_is_refused() {
        for entry in [
            serde_json::json!({}),
            serde_json::json!({ "model": "" }),
            serde_json::json!({ "model": "  " }),
            serde_json::json!({ "model": 3 }),
            serde_json::json!({ "model": null }),
            serde_json::json!({ "model": ["alias-a"] }),
            serde_json::json!({ "alias": "alias-a" }),
        ] {
            let error = refused(&saying(Some(entry.clone())));
            assert!(error.starts_with(MODEL_NOT_OFFERED), "{entry}: {error}");
            assert!(error.contains("no string"), "{entry}: {error}");
            assert!(error.contains("alias-a, alias-b"), "{entry}: {error}");
        }
    }

    #[test]
    fn an_alias_outside_the_choices_is_refused_naming_them() {
        for alias in ["alias-c", "Alias-A", " alias-a", "alias-a "] {
            let error = refused(&saying(Some(
                serde_json::json!({ MODEL_PICK_MEMBER: alias }),
            )));
            assert!(error.starts_with(MODEL_NOT_OFFERED), "{alias:?}: {error}");
            assert!(error.contains("does not offer"), "{alias:?}: {error}");
            assert!(error.contains("alias-a, alias-b"), "{alias:?}: {error}");
        }
    }

    fn profiles() -> ModelProfiles {
        ModelProfiles::parse_json(
            r#"{"profiles": {
                "alias-a": {"endpoint": "gateway-a", "reasoningEfforts": ["high", "low"],
                            "reasoningWire": "reasoning_effort"},
                "alias-b": {},
                "own": {"reasoningEfforts": ["none", "medium"], "reasoningWire": "reasoning_effort"}
            }}"#,
        )
        .expect("valid profiles")
    }

    #[test]
    fn a_choice_lists_its_levels_lowest_first_and_only_when_it_has_some() {
        let set = ModelChoices::from_profiles(["alias-a", "alias-b"], &profiles());
        assert_eq!(
            set.efforts_of("alias-a"),
            [ReasoningEffort::Low, ReasoningEffort::High]
        );
        assert!(set.efforts_of("alias-b").is_empty());
        assert!(set.efforts_of("not-offered").is_empty());
        assert_eq!(
            set.entries(),
            [
                serde_json::json!({"id": "alias-a", "endpoint": "gateway-a",
                                   "efforts": ["low", "high"]}),
                serde_json::json!({"id": "alias-b"}),
            ]
        );
    }

    #[test]
    fn the_default_is_named_with_its_levels_and_is_not_a_pick() {
        let set =
            ModelChoices::from_profiles(["alias-a"], &profiles()).with_default("own", &profiles());
        assert_eq!(set.default_alias(), Some("own"));
        assert_eq!(
            set.default_efforts(),
            [ReasoningEffort::None, ReasoningEffort::Medium]
        );
        assert_eq!(
            set.default_params(),
            [
                ("defaultModel", serde_json::json!("own")),
                ("defaultEfforts", serde_json::json!(["none", "medium"]))
            ]
        );
        // Naming the default stays refused: the choices are the only picks.
        assert!(!set.offers("own"));
        assert_eq!(set.aliases(), ["alias-a"]);
        let error = set
            .requested(&saying(Some(
                serde_json::json!({ MODEL_PICK_MEMBER: "own" }),
            )))
            .expect_err("refused");
        assert!(error.starts_with(MODEL_NOT_OFFERED), "{error}");
    }

    #[test]
    fn a_default_without_levels_lists_no_efforts_and_a_blank_or_offered_one_is_no_default() {
        let set = ModelChoices::from_profiles(["alias-a"], &profiles())
            .with_default("plain", &profiles());
        assert_eq!(
            set.default_params(),
            [("defaultModel", serde_json::json!("plain"))]
        );
        assert!(set.default_efforts().is_empty());
        for alias in ["", "  ", "alias-a"] {
            let set = ModelChoices::from_aliases(["alias-a"]).with_default(alias, &profiles());
            assert_eq!(set.default_alias(), None, "{alias:?}");
            assert!(set.default_params().is_empty());
        }
        assert!(ModelChoices::new().default_params().is_empty());
    }

    #[test]
    fn a_well_formed_own_name_is_a_pick_without_being_offered() {
        for alias in ["own.openai.gpt-4.1", "own.deepinfra.qwen_q-1.5", "own.x"] {
            assert_eq!(
                choices().requested(&saying(Some(
                    serde_json::json!({ MODEL_PICK_MEMBER: alias })
                ))),
                Ok(alias.to_owned()),
                "{alias}"
            );
        }
        // Also when the agent offers nothing else.
        assert_eq!(
            ModelChoices::new().requested(&saying(Some(
                serde_json::json!({ MODEL_PICK_MEMBER: "own.openai.gpt-4.1" })
            ))),
            Ok("own.openai.gpt-4.1".to_owned())
        );
    }

    #[test]
    fn an_own_name_that_is_not_well_formed_is_refused_as_before() {
        for alias in [
            "own.",
            "own",
            "own.a b",
            "own.a/b",
            "own.a:b",
            "own.a\u{e9}",
            "Own.openai.x",
            "own.deepinfra.Qwen_Q-1.5",
            "own.openai.GPT",
            "other.openai.x",
        ] {
            let why = refused(&saying(Some(
                serde_json::json!({ MODEL_PICK_MEMBER: alias }),
            )));
            assert!(why.starts_with(MODEL_NOT_OFFERED), "{alias}: {why}");
        }
        let long = format!("own.{}", "a".repeat(61));
        assert!(
            refused(&saying(Some(
                serde_json::json!({ MODEL_PICK_MEMBER: long })
            )))
            .starts_with(MODEL_NOT_OFFERED)
        );
    }

    #[test]
    fn an_own_name_is_still_not_listed_in_the_choices() {
        let set = choices();
        assert!(!set.offers("own.openai.gpt-4.1"));
        assert_eq!(set.aliases(), ["alias-a", "alias-b"]);
    }
}
