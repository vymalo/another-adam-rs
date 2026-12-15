//! Schedules a **caller** made (`schedules/v1`), beside the ones a folder holds.
//!
//! A caller's schedule is a scheduler run like a folder's, stepped by the same [`SchedulerAgent`](crate::SchedulerAgent),
//! with two differences:
//!
//! * its conversation is `adam.schedule:~<subject>/<id>` (the subject escaped), which is under no
//!   agent's `adam.schedule:<agent>/` prefix, so [`reconcile`](crate::reconcile) neither lists nor
//!   cancels it; the `id` is the scheduler run's id, which the caller names to delete it;
//! * its [`SchedulerState`] carries an [`Owner`], and each firing is a run in the conversation
//!   `<subject>:schedule/<id>@<due>` ([`owned_firing_conversation_id`]), the form an A2A backend
//!   gives the tasks of that caller: their `ListTasks` and `GetTask` serve it.
//!
//! [`OwnedSchedules`] validates a request ([`NewSchedule`], [`OwnedLimits`]) and creates, lists,
//! pauses, resumes and deletes a caller's schedules on a [`Runtime`] that has [`SchedulerAgent::new`](crate::SchedulerAgent::new)
//! of the agent registered (or a starter of that name). It needs no store method of its own: a pause or a resume is a message to the
//! scheduler run ([`PAUSE_KIND`], [`RESUME_KIND`]), and a listing reads the messages it has not yet
//! applied, so the answer is the same before and after the scheduler steps.

use std::time::Duration;

use adam_core::time::Timestamp;
use adam_core::{ConversationScope, RunId, RunQuery, RunRecord};
use adam_runtime::{
    Classify, ErrorClass, Inbound, OWNED_FIRING_CONTEXT_PREFIX, Runtime, RuntimeError,
    SCHEDULE_CONVERSATION_PREFIX, pending_inbox_of, view_from_record,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::{
    Owner, PAUSE_KIND, RESUME_KIND, SCHEDULER_START_KIND, SchedulerState, scheduler_agent_name,
};
use crate::{ScheduleError, ScheduleSpec, When};

/// The reason a scheduler run is cancelled with when its owner deletes the schedule.
pub const DELETED_REASON: &str = "schedule deleted by its owner";

/// How many due times of a `cron` are walked to find the shortest gap between two firings.
const GAP_WALK: usize = 64;

const PAGE: usize = 100;

/// The `adam.schedule:~<subject>/` prefix of the conversations of one caller's schedulers.
pub fn owned_schedule_prefix(subject: &str) -> String {
    format!(
        "{SCHEDULE_CONVERSATION_PREFIX}~{}/",
        escape_subject(subject)
    )
}

/// The conversation of the scheduler run of a caller's schedule: `adam.schedule:~<subject>/<id>`.
pub fn owned_schedule_conversation_id(subject: &str, id: &str) -> String {
    format!("{}{id}", owned_schedule_prefix(subject))
}

/// The conversation of the run a caller's schedule fires at `due`: `<subject>:schedule/<id>@<due>`,
/// the subject escaped as `adam-a2a-runtime` does for every task's conversation (`%` and `:`), so
/// the caller owns the run. A test in `adam-a2a-runtime` keeps the two the same.
pub fn owned_firing_conversation_id(subject: &str, id: &str, due: Timestamp) -> String {
    let subject = subject.replace('%', "%25").replace(':', "%3A");
    format!("{subject}:{OWNED_FIRING_CONTEXT_PREFIX}{id}@{}", due.0)
}

fn escape_subject(subject: &str) -> String {
    subject
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('@', "%40")
}

/// What a deployment lets a caller do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnedLimits {
    /// The most open schedules one caller may have.
    pub max_per_caller: usize,
    /// The shortest gap between two firings of a `cron`, and the shortest `after`.
    pub min_interval: Duration,
    /// The most bytes of a prompt.
    pub max_prompt_bytes: usize,
}

impl Default for OwnedLimits {
    fn default() -> Self {
        Self {
            max_per_caller: 20,
            min_interval: Duration::from_secs(60),
            max_prompt_bytes: 16 * 1024,
        }
    }
}

/// A schedule a caller asks for: exactly one of `cron`, `at` and `after`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSchedule {
    /// A five-field cron expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// A time such as `2026-12-24T18:00` (read in `timezone`) or with an offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// A duration such as `30m` or `1h30m`, counted from when the schedule is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// An IANA time zone; `UTC` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// What each firing tells the agent.
    pub prompt: String,
}

/// A caller's schedule as listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedSchedule {
    /// The schedule's id, to delete it.
    pub id: String,
    /// `cron`, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// `at`, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// `after`, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// The zone.
    pub timezone: String,
    /// The prompt.
    pub prompt: String,
    /// The next time it fires, RFC 3339 UTC; absent when none is left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// The last due time it fired for, RFC 3339 UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fired: Option<String>,
    /// `true` while the schedule is paused; absent when it is not. A paused schedule has no `next`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

/// Why a request on a caller's schedules failed.
#[derive(Debug, thiserror::Error)]
pub enum OwnedError {
    /// The request is wrong: what the sentence says. Asking again changes nothing.
    #[error("{0}")]
    Invalid(String),
    /// The caller has as many open schedules as the deployment allows.
    #[error("the caller already has {0} schedules, the most allowed: delete one first")]
    TooMany(usize),
    /// No such schedule, or it is another caller's (deliberately the same answer).
    #[error("no such schedule: {0}")]
    NotFound(String),
    /// The runtime or its store failed.
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
}

impl Classify for OwnedError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Invalid(_) => ErrorClass::Invalid,
            Self::TooMany(_) => ErrorClass::Rejected,
            Self::NotFound(_) => ErrorClass::NotFound,
            Self::Runtime(e) => e.class(),
        }
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Runtime(e) => e.retry_after(),
            _ => None,
        }
    }
}

impl From<ScheduleError> for OwnedError {
    fn from(e: ScheduleError) -> Self {
        Self::Invalid(format!("the schedule {}", e.why))
    }
}

/// Check `new` against `limits` at `now`, and make the schedule it asks for: `agent`'s, named `id`.
///
/// # Errors
///
/// [`OwnedError::Invalid`] for none or more than one of `cron`, `at` and `after`, a value that does
/// not parse, an unknown zone, an `at` that is not after `now`, a `cron` that fires closer than
/// `min_interval` (the next 64 due times are walked), an `after` shorter than it, and a
/// prompt that is empty, holds a NUL or is longer than `max_prompt_bytes`.
pub fn validate(
    agent: &str,
    id: &str,
    new: &NewSchedule,
    limits: &OwnedLimits,
    now: Timestamp,
) -> Result<(adam_agent_fs::Schedule, ScheduleSpec), OwnedError> {
    let prompt = new.prompt.trim();
    if prompt.is_empty() {
        return Err(OwnedError::Invalid("the prompt is empty".into()));
    }
    if prompt.len() > limits.max_prompt_bytes {
        return Err(OwnedError::Invalid(format!(
            "the prompt is {} bytes, the most allowed is {}",
            prompt.len(),
            limits.max_prompt_bytes
        )));
    }
    if prompt.contains('\0') {
        return Err(OwnedError::Invalid(
            "the prompt holds a NUL character".into(),
        ));
    }
    let schedule = adam_agent_fs::Schedule {
        name: id.to_owned(),
        cron: new.cron.clone().unwrap_or_default(),
        at: new.at.clone(),
        after: new.after.clone(),
        timezone: new.timezone.clone().unwrap_or_else(|| "UTC".to_owned()),
        agent: agent.to_owned(),
        prompt: prompt.to_owned(),
        path: std::path::PathBuf::new(),
    };
    let spec = ScheduleSpec::from_schedule(&schedule)?;
    match spec.when() {
        When::At(_) => {
            if spec.due_after(now, now).is_none() {
                return Err(OwnedError::Invalid(
                    "the schedule's `at` is not in the future".into(),
                ));
            }
        }
        When::After(after) => {
            if after < limits.min_interval {
                return Err(OwnedError::Invalid(format!(
                    "the schedule's `after` is shorter than the {}s the deployment allows",
                    limits.min_interval.as_secs()
                )));
            }
        }
        When::Cron(_) => {
            let mut previous = spec.due_after(now, now);
            let first = previous;
            let mut steps = 0;
            while let (Some(from), true) = (previous, steps < GAP_WALK) {
                let next = spec.due_after(from, now);
                if let Some(next) = next {
                    let gap = next.0.duration_since(from.0).unsigned_abs();
                    if gap < limits.min_interval {
                        return Err(OwnedError::Invalid(format!(
                            "the schedule fires every {}s, the deployment allows no less than {}s",
                            gap.as_secs(),
                            limits.min_interval.as_secs()
                        )));
                    }
                }
                previous = next;
                steps += 1;
            }
            if first.is_none() {
                return Err(OwnedError::Invalid(
                    "the schedule's `cron` never fires".into(),
                ));
            }
        }
    }
    Ok((schedule, spec))
}

/// A caller's schedules on a runtime.
#[derive(Clone)]
pub struct OwnedSchedules {
    runtime: Runtime,
    agent: String,
    limits: OwnedLimits,
}

impl std::fmt::Debug for OwnedSchedules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnedSchedules")
            .field("agent", &self.agent)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl OwnedSchedules {
    /// The caller-made schedules of `agent` on `runtime`, which must have the scheduler of `agent`
    /// registered (`SchedulerAgent::new(agent)`) or a starter of its name.
    pub fn new(runtime: Runtime, agent: impl Into<String>, limits: OwnedLimits) -> Self {
        Self {
            runtime,
            agent: agent.into(),
            limits,
        }
    }

    /// The limits.
    pub fn limits(&self) -> &OwnedLimits {
        &self.limits
    }

    /// Make a schedule for `subject`, on behalf of `person`: the facts of the person the agent
    /// verified at this call (`{"sub", "links"?}`), or `None` when it verified none. Every firing
    /// carries them (see [`Owner::person`]).
    ///
    /// # Errors
    ///
    /// [`validate`]'s, [`OwnedError::TooMany`] at the cap, and the runtime's. The cap is checked
    /// before the start, so two creates at the same instant may leave a caller one or two over it.
    pub async fn create(
        &self,
        subject: &str,
        person: Option<Value>,
        new: &NewSchedule,
    ) -> Result<OwnedSchedule, OwnedError> {
        let id = RunId::new();
        let id_text = id.to_string();
        let now = self.runtime.now();
        let (schedule, spec) = validate(&self.agent, &id_text, new, &self.limits, now)?;
        let open = self.open_runs(subject).await?.len();
        if open >= self.limits.max_per_caller {
            return Err(OwnedError::TooMany(self.limits.max_per_caller));
        }
        let state = SchedulerState::new(&schedule, &spec, now).owned_by(Owner {
            subject: subject.to_owned(),
            id: id_text.clone(),
            person,
        });
        let payload = serde_json::to_value(&state).map_err(|e| {
            RuntimeError::Agent(adam_runtime::AgentError::permanent(format!(
                "a scheduler's state does not serialize: {e}"
            )))
        })?;
        self.runtime
            .start_with_id(
                id,
                &scheduler_agent_name(&self.agent),
                Inbound::new(SCHEDULER_START_KIND, payload),
                Some(&owned_schedule_conversation_id(subject, &id_text)),
            )
            .await?;
        Ok(listed(id_text, &state, &spec))
    }

    /// The open schedules of `subject`, oldest first. With `person` (the pseudonym the agent
    /// verified at this call), the schedules made for another person are left out: a caller such as
    /// an orchestrator speaks for many people under one subject.
    ///
    /// # Errors
    ///
    /// The runtime's.
    pub async fn list(
        &self,
        subject: &str,
        person: Option<&str>,
    ) -> Result<Vec<OwnedSchedule>, OwnedError> {
        let mut out = Vec::new();
        for rec in self.open_runs(subject).await? {
            let Some((state, spec)) = effective(&rec) else {
                continue;
            };
            if is_another_person(&state, person) {
                continue;
            }
            out.push(listed(rec.id.to_string(), &state, &spec));
        }
        Ok(out)
    }

    /// Delete `subject`'s schedule `id`: its scheduler is cancelled, so nothing fires again. Runs it
    /// already fired are the caller's tasks and stay.
    ///
    /// # Errors
    ///
    /// [`OwnedError::NotFound`] for an id that is not an open schedule of `subject`, or was made
    /// for another person than `person` (the same answer, as for another caller's); the runtime's.
    pub async fn delete(
        &self,
        subject: &str,
        person: Option<&str>,
        id: &str,
    ) -> Result<(), OwnedError> {
        let (run, _) = self.locate(subject, person, id).await?;
        self.runtime.cancel(run, DELETED_REASON).await?;
        Ok(())
    }

    /// Pause `subject`'s schedule `id`: it fires nothing until it is resumed, and the slots that
    /// fall meanwhile never fire. It keeps its timetable. Pausing a paused schedule changes nothing.
    /// A run it already fired goes on.
    ///
    /// # Errors
    ///
    /// As [`delete`](Self::delete): [`OwnedError::NotFound`] for an id that is not an open schedule
    /// of `subject` (a one-shot that fired, or whose time passed while paused, is spent and gone).
    pub async fn pause(
        &self,
        subject: &str,
        person: Option<&str>,
        id: &str,
    ) -> Result<(), OwnedError> {
        self.set_paused(subject, person, id, true).await
    }

    /// Resume `subject`'s schedule `id`: the first slot **after this call** is the first to fire; a
    /// slot that fell while it was paused never does, and a one-shot whose time passed is spent
    /// without firing. Resuming a schedule that is not paused changes nothing.
    ///
    /// # Errors
    ///
    /// As [`pause`](Self::pause).
    pub async fn resume(
        &self,
        subject: &str,
        person: Option<&str>,
        id: &str,
    ) -> Result<(), OwnedError> {
        self.set_paused(subject, person, id, false).await
    }

    async fn set_paused(
        &self,
        subject: &str,
        person: Option<&str>,
        id: &str,
        paused: bool,
    ) -> Result<(), OwnedError> {
        let (run, rec) = self.locate(subject, person, id).await?;
        // What the schedule is, counting the messages the scheduler has not applied yet. Asking for
        // what it already is delivers nothing, so the inbox does not grow with every repeat.
        let now = effective(&rec).map(|(state, _)| state.paused);
        if now == Some(paused) {
            return Ok(());
        }
        let kind = if paused { PAUSE_KIND } else { RESUME_KIND };
        let inbound = Inbound::new(kind, json!({ "at": self.runtime.now() }));
        match self.runtime.deliver(run, inbound).await {
            Ok(()) => Ok(()),
            // The scheduler ended between the read and the delivery: no such open schedule.
            Err(RuntimeError::Finished { .. } | RuntimeError::NotFound(_)) => {
                Err(OwnedError::NotFound(id.to_owned()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The open scheduler run of `subject`'s schedule `id`, as a record.
    async fn locate(
        &self,
        subject: &str,
        person: Option<&str>,
        id: &str,
    ) -> Result<(RunId, RunRecord), OwnedError> {
        let gone = || OwnedError::NotFound(id.to_owned());
        let run = RunId(uuid::Uuid::parse_str(id).map_err(|_| gone())?);
        let rec = self
            .runtime
            .store()
            .load_run(run)
            .await
            .map_err(RuntimeError::from)?
            .ok_or_else(gone)?;
        let owned = rec.agent == scheduler_agent_name(&self.agent)
            && rec.conversation_id.as_deref()
                == Some(owned_schedule_conversation_id(subject, &run.to_string()).as_str());
        if !owned || !rec.status.is_open() {
            return Err(gone());
        }
        if let Some((state, _)) = effective(&rec)
            && is_another_person(&state, person)
        {
            return Err(gone());
        }
        Ok((run, rec))
    }

    /// The open scheduler runs of `subject`, oldest first.
    async fn open_runs(&self, subject: &str) -> Result<Vec<RunRecord>, RuntimeError> {
        let mut query = RunQuery::new(
            scheduler_agent_name(&self.agent),
            ConversationScope::Prefix(owned_schedule_prefix(subject)),
            PAGE,
        );
        let mut out = Vec::new();
        loop {
            let page = self.runtime.store().list_runs(&query).await?;
            let last = page.last().map(|r| (r.updated_at, r.id));
            let full = page.len() == PAGE;
            out.extend(page.into_iter().filter(|r| r.status.is_open()));
            match (full, last) {
                (true, Some(last)) => query.after = Some(last),
                _ => break,
            }
        }
        out.sort_by_key(|r| (r.created_at, r.id));
        Ok(out)
    }
}

/// Whether the schedule was made for a person other than `person`: both name one, and they differ.
/// A schedule made for no person, or a call that names none, is not in conflict.
fn is_another_person(state: &SchedulerState, person: Option<&str>) -> bool {
    let held = state.owner.as_ref().and_then(Owner::person_sub);
    matches!((held, person), (Some(held), Some(new)) if held != new)
}

/// The scheduler's state as it will be once it has applied the messages in its inbox: a pause or a
/// resume delivered a moment ago is already in it. `None` for a record that is not a readable
/// scheduler.
fn effective(rec: &RunRecord) -> Option<(SchedulerState, ScheduleSpec)> {
    let view = view_from_record(rec.clone(), false).ok()?;
    let mut state: SchedulerState = serde_json::from_value(view.state).ok()?;
    for message in pending_inbox_of(rec).ok()? {
        state.apply(&message.kind, &message.payload);
    }
    let spec = ScheduleSpec::from_schedule(&state.schedule.to_schedule()).ok()?;
    Some((state, spec))
}

fn listed(id: String, state: &SchedulerState, spec: &ScheduleSpec) -> OwnedSchedule {
    let record = &state.schedule;
    OwnedSchedule {
        id,
        cron: (!record.cron.is_empty()).then(|| record.cron.clone()),
        at: record.at.clone(),
        after: record.after.clone(),
        timezone: record.timezone.clone(),
        prompt: record.prompt.clone(),
        next: (!state.paused)
            .then(|| spec.due_after(state.since(spec), state.anchor))
            .flatten()
            .map(|t| t.0.to_string()),
        last_fired: state.last_due.map(|t| t.0.to_string()),
        paused: state.paused,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::Arc;

    use adam_core::{DynStore, MemoryStore};

    use super::*;
    use crate::SchedulerAgent;

    fn at(text: &str) -> Timestamp {
        Timestamp(text.parse().unwrap())
    }

    fn cron(expr: &str) -> NewSchedule {
        NewSchedule {
            cron: Some(expr.into()),
            prompt: "Go.".into(),
            ..NewSchedule::default()
        }
    }

    fn check(new: &NewSchedule) -> Result<(), String> {
        validate(
            "coder",
            "x",
            new,
            &OwnedLimits::default(),
            at("2026-12-05T10:00:00Z"),
        )
        .map(|_| ())
        .map_err(|e| {
            assert_eq!(e.class(), ErrorClass::Invalid, "{e}");
            e.to_string()
        })
    }

    #[test]
    fn a_schedule_names_exactly_one_timetable_that_parses() {
        assert!(check(&cron("0 9 * * *")).is_ok());
        let both = NewSchedule {
            at: Some("2999-01-01T00:00".into()),
            ..cron("0 9 * * *")
        };
        assert!(check(&both).unwrap_err().contains("exactly one"));
        let none = NewSchedule {
            prompt: "Go.".into(),
            ..NewSchedule::default()
        };
        assert!(check(&none).unwrap_err().contains("exactly one"));
        assert!(check(&cron("not cron")).is_err());
        let zone = NewSchedule {
            timezone: Some("Mars/Base".into()),
            ..cron("0 9 * * *")
        };
        assert!(check(&zone).unwrap_err().contains("timezone"));
        let zone_ok = NewSchedule {
            timezone: Some("Europe/Paris".into()),
            ..cron("0 9 * * *")
        };
        assert!(check(&zone_ok).is_ok());
    }

    #[test]
    fn an_at_must_be_in_the_future_and_an_after_not_too_short() {
        let past = NewSchedule {
            at: Some("2026-12-05T09:00:00Z".into()),
            prompt: "Go.".into(),
            ..NewSchedule::default()
        };
        assert!(check(&past).unwrap_err().contains("not in the future"));
        let future = NewSchedule {
            at: Some("2026-12-05T11:00:00Z".into()),
            ..past
        };
        assert!(check(&future).is_ok());
        let quick = NewSchedule {
            after: Some("30s".into()),
            prompt: "Go.".into(),
            ..NewSchedule::default()
        };
        assert!(check(&quick).unwrap_err().contains("shorter"));
        let slow = NewSchedule {
            after: Some("1h".into()),
            ..quick
        };
        assert!(check(&slow).is_ok());
    }

    #[test]
    fn a_cron_that_fires_too_often_is_refused_even_when_only_some_gaps_are_short() {
        let limits = OwnedLimits {
            min_interval: Duration::from_secs(600),
            ..OwnedLimits::default()
        };
        let run = |expr: &str| {
            validate(
                "coder",
                "x",
                &cron(expr),
                &limits,
                at("2026-12-05T10:00:00Z"),
            )
            .map(|_| ())
        };
        assert!(run("*/5 * * * *").is_err());
        assert!(
            run("0,5 9 * * *").is_err(),
            "a daily pair five minutes apart"
        );
        assert!(run("0 9 * * *").is_ok());
        assert!(run("*/15 * * * *").is_ok());
    }

    #[test]
    fn a_prompt_is_not_empty_and_within_the_limit() {
        let blank = NewSchedule {
            prompt: "  \n".into(),
            ..cron("0 9 * * *")
        };
        assert!(check(&blank).unwrap_err().contains("empty"));
        let long = NewSchedule {
            prompt: "x".repeat(OwnedLimits::default().max_prompt_bytes + 1),
            ..cron("0 9 * * *")
        };
        assert!(check(&long).unwrap_err().contains("bytes"));
    }

    #[test]
    fn a_callers_conversations_are_under_no_agents_prefix() {
        let id = "0192";
        let conv = owned_schedule_conversation_id("tok/en@x:1", id);
        assert_eq!(conv, "adam.schedule:~tok%2Fen%40x:1/0192");
        assert!(!conv.starts_with("adam.schedule:coder/"));
        assert!(conv.starts_with(&owned_schedule_prefix("tok/en@x:1")));
        assert_eq!(
            owned_firing_conversation_id("a:b%", id, at("2026-12-05T10:00:00Z")),
            "a%3Ab%25:schedule/0192@2026-12-05T10:00:00Z"
        );
    }

    fn schedules(limits: OwnedLimits) -> OwnedSchedules {
        let store: DynStore = Arc::new(MemoryStore::new());
        let runtime = Runtime::builder(store)
            .agent(SchedulerAgent::new("coder"))
            .build();
        OwnedSchedules::new(runtime, "coder", limits)
    }

    #[tokio::test]
    async fn create_list_and_delete_are_one_callers_own() {
        let s = schedules(OwnedLimits {
            max_per_caller: 2,
            ..OwnedLimits::default()
        });
        let made = s.create("alice", None, &cron("0 9 * * *")).await.unwrap();
        assert!(made.next.is_some() && made.cron.as_deref() == Some("0 9 * * *"));
        s.create("alice", None, &cron("30 9 * * *")).await.unwrap();
        let third = s
            .create("alice", None, &cron("0 10 * * *"))
            .await
            .unwrap_err();
        assert_eq!(third.class(), ErrorClass::Rejected);
        // The cap is per caller.
        s.create("bob", None, &cron("0 9 * * *")).await.unwrap();
        assert_eq!(s.list("alice", None).await.unwrap().len(), 2);
        assert_eq!(s.list("bob", None).await.unwrap().len(), 1);
        assert!(s.list("carol", None).await.unwrap().is_empty());
        // Another caller's id is not found, and nothing is cancelled.
        let other = s.delete("bob", None, &made.id).await.unwrap_err();
        assert_eq!(other.class(), ErrorClass::NotFound);
        assert_eq!(s.list("alice", None).await.unwrap().len(), 2);
        s.delete("alice", None, &made.id).await.unwrap();
        assert_eq!(s.list("alice", None).await.unwrap().len(), 1);
        // Deleted twice, or never made.
        assert_eq!(
            s.delete("alice", None, &made.id).await.unwrap_err().class(),
            ErrorClass::NotFound
        );
        assert_eq!(
            s.delete("alice", None, "nope").await.unwrap_err().class(),
            ErrorClass::NotFound
        );
        // Room again after a delete.
        s.create("alice", None, &cron("0 10 * * *")).await.unwrap();
    }

    #[tokio::test]
    async fn a_schedule_made_for_a_person_is_not_listed_or_deleted_as_another_person() {
        let s = schedules(OwnedLimits::default());
        let ada = Some(serde_json::json!({"sub": "ada"}));
        let made = s
            .create("orch", ada.clone(), &cron("0 9 * * *"))
            .await
            .unwrap();
        let none = s.create("orch", None, &cron("30 9 * * *")).await.unwrap();
        // Ada and a call that names no person see hers; Bob sees only the one made for no person.
        assert_eq!(s.list("orch", Some("ada")).await.unwrap().len(), 2);
        assert_eq!(s.list("orch", None).await.unwrap().len(), 2);
        let bobs = s.list("orch", Some("bob")).await.unwrap();
        assert_eq!(bobs.len(), 1);
        assert_eq!(bobs[0].id, none.id);
        let refused = s.delete("orch", Some("bob"), &made.id).await.unwrap_err();
        assert_eq!(refused.class(), ErrorClass::NotFound);
        s.delete("orch", Some("ada"), &made.id).await.unwrap();
    }

    #[tokio::test]
    async fn a_reconcile_of_the_folder_leaves_a_callers_schedule_alone() {
        let s = schedules(OwnedLimits::default());
        s.create("alice", None, &cron("0 9 * * *")).await.unwrap();
        let done = crate::reconcile(&s.runtime, "coder", &[]).await.unwrap();
        assert_eq!(done, crate::Reconciled::default());
        assert_eq!(s.list("alice", None).await.unwrap().len(), 1);
    }
}
