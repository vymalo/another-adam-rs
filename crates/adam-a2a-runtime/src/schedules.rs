//! `schedules/v1`: a caller creates, lists, pauses, resumes and deletes schedules of their own.
//!
//! * A message that **activated** the extension carries `metadata[<URI>] = {"op": "create" | "list" |
//!   "pause" | "resume" | "delete", ..}` and **starts no run**. The answer is a task that is already `completed`, in the
//!   message's context (`schedules` when it names none), with one artifact named `schedules` whose
//!   data part is the result: `{"schedule": {..}}` for `create`, `{"schedules": [..]}` for `list`,
//!   `{"deleted": "<id>"}` for `delete`, `{"paused": "<id>"}` for `pause`, `{"resumed": "<id>"}` for
//!   `resume`. A record in `create` and `list` carries `"paused": true` while the schedule is paused.
//!   That task is the answer only: it is not stored, so `GetTask`
//!   does not return it.
//! * `create` takes exactly one of `cron`, `at`, `after`, an optional `timezone`, and a `prompt`;
//!   `delete`, `pause` and `resume` take `id`. `pause` and `resume` are idempotent: a paused schedule
//!   fires nothing and counts no slot as missed; `resume` arms the first slot after the call, a slot
//!   that fell while paused never fires, and a one-time schedule whose time passed while paused is
//!   spent without firing. Every schedule is the authenticated caller's ([`Caller::subject`]): another
//!   caller's id is "no such schedule", and the anonymous caller, who is every client at once, may
//!   make none.
//! * A metadata member under the URI that is not honoured (the deployment has the extension off, or
//!   the request did not activate it) is refused, never read as a plain message.
//! * Each firing is a run of the agent in the caller's context `schedule/<id>@<due>`: an ordinary
//!   task of the caller's for `ListTasks`, `GetTask` and push notifications.
//! * With the person gate on ([`with_person_gate`](crate::RuntimeTaskBackend::with_person_gate)),
//!   a call goes through it first, exactly as a message does (`verified_person`): in `required`
//!   mode a call with no valid assertion is refused as `invalid params`; in `optional` mode a
//!   present assertion is verified and a bad one refused. A `create` records the verified person
//!   with the schedule, and each firing carries them in the run's context
//!   ([`CONTEXT_VERIFIED_PERSON`](crate::CONTEXT_VERIFIED_PERSON)); no assertion is made or
//!   needed when it fires. `list` and `delete` leave out the schedules made for another person.

use std::collections::HashMap;

use a2a::{Artifact, Message, Part, Role, Task, TaskState, TaskStatus};
use adam_a2a::{BackendError, Caller, SCHEDULES_EXTENSION, SchedulesInfo};
use adam_runtime::{Classify, Runtime};
use adam_schedule::{NewSchedule, OwnedError, OwnedLimits, OwnedSchedules};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::backend::map_err;

/// The context of an answer to a message that names none, and the name of its artifact.
const ANSWER_CONTEXT: &str = "schedules";

/// What a deployment that turned `schedules/v1` on serves: the caller-made schedules of one agent.
#[derive(Debug, Clone)]
pub struct Schedules {
    owned: OwnedSchedules,
}

impl Schedules {
    /// The schedules of `agent` on `runtime`, which must have `SchedulerAgent::new(agent)`
    /// registered (a worker steps them) or a starter of that name.
    pub fn new(runtime: Runtime, agent: impl Into<String>, limits: OwnedLimits) -> Self {
        Self {
            owned: OwnedSchedules::new(runtime, agent, limits),
        }
    }

    /// The limits as the card lists them ([`adam_a2a::ExtensionConfig::schedules`]).
    pub fn info(&self) -> SchedulesInfo {
        let limits = self.owned.limits();
        SchedulesInfo {
            max_per_caller: u32::try_from(limits.max_per_caller).unwrap_or(u32::MAX),
            min_interval_secs: limits.min_interval.as_secs(),
            max_prompt_bytes: u32::try_from(limits.max_prompt_bytes).unwrap_or(u32::MAX),
        }
    }

    /// Answer a message that names the extension.
    pub(crate) async fn call(
        &self,
        caller: &Caller,
        said: &crate::verified_person::Said,
        entry: &Value,
        context_id: Option<&str>,
    ) -> Result<Task, BackendError> {
        if !caller.has_extension(SCHEDULES_EXTENSION) {
            return Err(BackendError::InvalidParams(
                "schedules/v1 is not activated by this request".into(),
            ));
        }
        if caller.subject == Caller::ANONYMOUS {
            return Err(BackendError::InvalidParams(
                "schedules/v1 needs an authenticated caller: the anonymous caller is every client"
                    .into(),
            ));
        }
        let op = entry.get("op").and_then(Value::as_str).ok_or_else(|| {
            BackendError::InvalidParams(
                "`op` is a string: create, list, pause, resume or delete".into(),
            )
        })?;
        // The person the gate verified for this call: the facts a `create` records, and the
        // pseudonym `list` and `delete` are scoped by. `None` when the gate did not look or the call
        // named none.
        let person = said.as_ref().and_then(Option::as_ref);
        let sub = person.map(|p| p.sub.as_str());
        let (summary, data) = match op {
            "create" => {
                let new: NewSchedule = serde_json::from_value(entry.clone()).map_err(|_| {
                    BackendError::InvalidParams(
                        "a schedule takes `cron`, `at` or `after`, `timezone` and `prompt`, all text".into(),
                    )
                })?;
                let made = self
                    .owned
                    .create(
                        &caller.subject,
                        person.map(|person| person.clone().for_later().facts()),
                        &new,
                    )
                    .await
                    .map_err(refuse)?;
                ("Schedule created.".to_owned(), json!({ "schedule": made }))
            }
            "list" => {
                let all = self
                    .owned
                    .list(&caller.subject, sub)
                    .await
                    .map_err(refuse)?;
                (
                    format!("{} schedule(s).", all.len()),
                    json!({ "schedules": all }),
                )
            }
            "delete" => {
                let id = schedule_id(entry)?;
                self.owned
                    .delete(&caller.subject, sub, id)
                    .await
                    .map_err(refuse)?;
                ("Schedule deleted.".to_owned(), json!({ "deleted": id }))
            }
            "pause" => {
                let id = schedule_id(entry)?;
                self.owned
                    .pause(&caller.subject, sub, id)
                    .await
                    .map_err(refuse)?;
                ("Schedule paused.".to_owned(), json!({ "paused": id }))
            }
            "resume" => {
                let id = schedule_id(entry)?;
                self.owned
                    .resume(&caller.subject, sub, id)
                    .await
                    .map_err(refuse)?;
                ("Schedule resumed.".to_owned(), json!({ "resumed": id }))
            }
            _ => {
                return Err(BackendError::InvalidParams(
                    "`op` is create, list, pause, resume or delete".into(),
                ));
            }
        };
        Ok(answer(
            context_id.unwrap_or(ANSWER_CONTEXT),
            ANSWER_CONTEXT,
            &summary,
            data,
        ))
    }
}

/// The `id` of a call that names a schedule.
fn schedule_id(entry: &Value) -> Result<&str, BackendError> {
    entry
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| BackendError::InvalidParams("`id` is the schedule's id, text".into()))
}

/// A refusal as the A2A error: a wrong request or a schedule that is not the caller's is
/// `invalid params`, the cap is `unsupported operation`, the runtime's failure as everywhere.
fn refuse(error: OwnedError) -> BackendError {
    match error {
        OwnedError::Invalid(_) | OwnedError::NotFound(_) => {
            BackendError::InvalidParams(error.to_string())
        }
        OwnedError::TooMany(_) => BackendError::UnsupportedOperation(error.to_string()),
        OwnedError::Runtime(e) => {
            tracing::debug!(class = ?e.class(), "a schedule call failed in the runtime");
            map_err(e)
        }
    }
}

/// The completed task that answers a call which started no run: `data` in one artifact, `name`.
pub(crate) fn answer(context: &str, name: &str, summary: &str, data: Value) -> Task {
    let id = Uuid::new_v4().to_string();
    let mut message = Message::new(Role::Agent, vec![Part::text(summary.to_owned())]);
    message.message_id = Uuid::new_v4().to_string();
    Task {
        id,
        context_id: context.to_owned(),
        status: TaskStatus {
            state: TaskState::Completed,
            message: Some(message),
            timestamp: Some(chrono::Utc::now()),
        },
        artifacts: Some(vec![Artifact {
            artifact_id: Uuid::new_v4().to_string(),
            name: Some(name.to_owned()),
            description: None,
            parts: vec![Part::data(data)],
            metadata: None::<HashMap<String, Value>>,
            extensions: None,
        }]),
        history: None,
        metadata: None,
    }
}
