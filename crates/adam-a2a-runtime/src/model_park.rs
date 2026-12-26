//! A run parked on the model (ADR 0067 decision 4): what its task shows, and the resume that
//! wakes it. The section "A run parked on the model" of `docs/reference/a2a-server.md` is the
//! contract.

use a2a::Message;
use adam_core::RunStatus;
use adam_runtime::{Inbound, RESUME_KIND, RunView};
use serde_json::{Value, json};

pub(crate) use adam_a2a::is_resume;

/// The reason a resume to a task that is not parked on the model is refused with.
pub const NOT_PARKED: &str = "the task is not parked on the model";

/// The reason a resume with no `taskId` is refused with.
pub(crate) const RESUME_NAMES_ITS_TASK: &str = "a resume names the task it resumes (taskId)";

/// What a resume delivers: a wake-up with no text, under the message's id.
pub(crate) fn resume_inbound(message: &Message) -> Inbound {
    Inbound::new(RESUME_KIND, json!({})).with_id(message.message_id.clone())
}

/// The model wait the run's state holds (`/model_wait`, what `adam_llm_agent::Conversation`
/// writes), when it has one.
fn model_wait(view: &RunView) -> Option<&Value> {
    view.state.get("model_wait").filter(|w| w.is_object())
}

/// The model wait of the child the run waits on (`/pending_wait/model_wait`, the copy
/// `adam_llm_agent::PendingRun` keeps of it, ADR 0067 decision 5), when it has one. The loop keeps
/// it up to date from the child's record at each look, so a task reads it from the head.
fn child_model_wait(view: &RunView) -> Option<&Value> {
    view.state
        .pointer("/pending_wait/model_wait")
        .filter(|w| w.is_object())
}

/// Whether the run is parked on the model: parked, and its own state holds a model wait **or** it
/// waits on a child that has one (ADR 0067 decision 5: a parked child is shown through its parent
/// and woken through it). A run woken a moment ago, working on the call it waited to make, is not:
/// it is `working`, and a resume says nothing to it (the contract's refusal, `NOT_PARKED`).
pub(crate) fn parked_on_model(view: &RunView) -> bool {
    parked_now(view).is_some()
}

/// Whether the run waits on the model, parked: what its task's state and message come from.
fn parked_now(view: &RunView) -> Option<&Value> {
    (view.status == RunStatus::Parked)
        .then(|| model_wait(view).or_else(|| child_model_wait(view)))
        .flatten()
}

/// Whether the run is parked on a refusal of status 401 or 403: its task is `auth-required`.
///
/// Only the run's **own** wait counts: a child's refusal is shown on the root as `working` with
/// its reason, never as `auth-required` (ADR 0067 decision 5: the root is not the run the gateway
/// refused).
pub(crate) fn needs_auth(view: &RunView) -> bool {
    (view.status == RunStatus::Parked)
        .then(|| model_wait(view))
        .flatten()
        .and_then(|w| w.get("status"))
        .and_then(Value::as_u64)
        .is_some_and(|s| matches!(s, 401 | 403))
}

/// The reason of a run parked on the model, its own wait's or the wait of the child it waits on,
/// as its task's status message.
pub(crate) fn reason(view: &RunView) -> Option<String> {
    parked_now(view)?
        .get("reason")?
        .as_str()
        .filter(|r| !r.trim().is_empty())
        .map(str::to_owned)
}

/// The seconds the gateway asked a run to wait, when the run is parked on a model that answered busy
/// (`state.model_wait.busy`, what `adam_llm_agent::BusyWait` writes): its task says
/// `adam.wait: "model_busy"`. The run's own wait only, or the copy of its child's, as for the reason.
pub(crate) fn busy_retry_after_secs(view: &RunView) -> Option<u64> {
    parked_now(view)?
        .get("busy")?
        .get("retry_after_secs")?
        .as_u64()
}

/// The refusal of a shared project's call the run is parked on, its own or its child's: one of
/// [`PROJECT_WAITS`](adam_a2a::PROJECT_WAITS), what its task says as `adam.wait`. `None` for every
/// other park.
pub(crate) fn project_stop(view: &RunView) -> Option<&'static str> {
    let slug = parked_now(view)?.get("slug")?.as_str()?;
    adam_a2a::PROJECT_WAITS
        .into_iter()
        .find(|known| *known == slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_is_the_one_the_agent_loop_reads() {
        assert_eq!(RESUME_KIND, adam_llm_agent::MODEL_RESUME_KIND);
    }

    #[test]
    fn the_waits_of_a_project_are_the_gateways_slugs() {
        assert_eq!(adam_a2a::PROJECT_WAITS, adam_model::PROJECT_STOP_SLUGS);
    }

    #[test]
    fn only_true_makes_a_resume() {
        let with = |v: Value| {
            let mut m = Message::new(a2a::Role::User, vec![]);
            m.metadata = Some(
                [(adam_a2a::RESUME_METADATA_KEY.to_owned(), v)]
                    .into_iter()
                    .collect(),
            );
            m
        };
        assert!(is_resume(&with(json!(true))));
        for v in [json!(false), json!("true"), json!(1), Value::Null] {
            assert!(!is_resume(&with(v)));
        }
        assert!(!is_resume(&Message::new(a2a::Role::User, vec![])));
    }
}
