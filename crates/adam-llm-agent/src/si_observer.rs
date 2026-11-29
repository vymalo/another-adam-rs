//! The outcome observer of the self-improvement memory (ADR 0081 decision 7).
//!
//! Outcomes are **observed, not written by the model**: `si_record` writes an attempt and its
//! prediction, and this plugin stamps what happened to it from evidence the system saw. The only
//! signal that stamps is a check the deployment's tool reports with [`emit_check_outcome`]: the
//! coder's `run_checks` says, after it ran, whether the commands passed. Nothing the model says
//! counts, and neither does the end of a run (see below).
//!
//! # What is stamped
//!
//! * An attempt is **armed** once its `si_record` call has *completed* (the `tool.completed` event
//!   the observer reads), so a check that finished before the attempt was recorded never stamps it.
//! * The next [`SI_CHECK_EVENT`] of **the same run** stamps every armed attempt of that run: a
//!   passing check a [`Outcome::Success`], a failing one a [`Outcome::Failure`]. The attempts are
//!   then forgotten, so a later check does not move them (the store keeps the first observation
//!   anyway).
//! * A check that failed **on the base commit too** (`preexisting`) stamps nothing: the attempt
//!   did not cause it, and calling it a failure would teach the wrong lesson.
//! * A model that says "it works" and runs no check stamps nothing. A run that ends (`run.ended`,
//!   `run.cancelled`) stamps nothing and only drops what it still tracked: a run that ended is not
//!   evidence about an attempt (it may have failed for a reason of the platform's).
//!
//! # What it never does
//!
//! It is an observer (ADR 0050 decision 1): outside the journal, and it never changes a run. The
//! write to L1 is spawned, a failure of it is logged and dropped, and a missing Tokio runtime is a
//! warning. The attempts it tracks live in memory, bounded; after a restart of the process an
//! attempt recorded before it is **not** stamped (nothing is, rather than something guessed).
//! Replay is safe twice over: an event the loop delivers again finds the attempt already
//! forgotten, and [`SiMemory::observe`] keeps the first observation.
//!
//! The text of an observation is fixed here and holds nothing the run or the model wrote, so a
//! secret cannot reach it; the store scrubs it like every other text all the same.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use adam_memory::{AttemptId, Observation, Outcome, Scope, SiMemory};
use adam_plugin::{EventKind, EventSpec, HookError, HookEvent, Plugin, Subscriptions, Visibility};
use serde_json::{Value, json};

use crate::SI_RECORD;
use crate::tool::ToolCtx;

/// The custom event a check tool emits when it has run (declared by [`SiOutcomeObserver`]).
pub const SI_CHECK_EVENT: &str = "si.check";

/// The name the observer reports under.
const NAME: &str = "si-outcome-observer";

/// Most runs the tracker follows at once; the oldest is dropped past it.
const MAX_RUNS: usize = 256;

/// Most attempts the tracker holds for one run; a further one is never stamped.
const MAX_PER_RUN: usize = 64;

/// Say, from inside a check tool, that a check ran: `passed` when every command passed, and
/// `preexisting` when it failed and fails on the base commit too (so it is the repository's, not
/// the attempt's). Only the machine's own result goes here, never anything the model wrote.
///
/// A deployment that has no outcome observer has not declared the event, and the emit is refused;
/// that is fine and is not an error of the check, so it is ignored here.
pub fn emit_check_outcome(ctx: &ToolCtx, passed: bool, preexisting: bool) {
    let data = json!({
        "passed": passed,
        "preexisting": preexisting,
        "call_id": ctx.call_id(),
    });
    if let Err(error) = ctx.emit_event(SI_CHECK_EVENT, data) {
        tracing::debug!(%error, "the check outcome was not offered to an observer");
    }
}

/// The declaration of [`SI_CHECK_EVENT`]: for hooks only, never for clients.
///
/// A tool may emit only what it or the **agent** declares, so the assembly declares it on the
/// agent whenever it adds the observer; the observer declares it too, so its subscription is known.
#[must_use]
pub fn si_check_event() -> EventSpec {
    EventSpec::new(SI_CHECK_EVENT)
        .with_visibility(Visibility::Hooks)
        .with_schema(json!({
            "type": "object",
            "properties": {
                "passed": {"type": "boolean"},
                "preexisting": {"type": "boolean"},
                "call_id": {"type": "string"},
            },
            "required": ["passed"],
        }))
}

/// One attempt a run recorded.
struct Entry {
    call_id: String,
    attempt: AttemptId,
    scope: Scope,
}

#[derive(Default)]
struct RunPending {
    run: String,
    recorded: Vec<Entry>,
    armed: Vec<Entry>,
}

/// The attempts the runs of this process have recorded and the observer has not stamped.
#[derive(Default)]
pub(crate) struct Tracker {
    runs: Mutex<VecDeque<RunPending>>,
}

impl Tracker {
    fn lock(&self) -> MutexGuard<'_, VecDeque<RunPending>> {
        // A poisoned lock only means a panic elsewhere; the list is still a list.
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `si_record` wrote `attempt` for `run`: remember it, in `scope`, until its call completes.
    pub(crate) fn recorded(&self, run: &str, call_id: &str, attempt: AttemptId, scope: Scope) {
        let mut runs = self.lock();
        let index = match runs.iter().position(|r| r.run == run) {
            Some(index) => index,
            None => {
                if runs.len() >= MAX_RUNS {
                    runs.pop_front();
                }
                runs.push_back(RunPending {
                    run: run.to_owned(),
                    ..RunPending::default()
                });
                runs.len() - 1
            }
        };
        let pending = &mut runs[index];
        let known = |e: &Entry| e.call_id == call_id;
        if pending.recorded.iter().any(known) || pending.armed.iter().any(known) {
            return;
        }
        if pending.recorded.len() + pending.armed.len() >= MAX_PER_RUN {
            return;
        }
        pending.recorded.push(Entry {
            call_id: call_id.to_owned(),
            attempt,
            scope,
        });
    }

    /// The `si_record` call `call_id` of `run` completed: a check from now on may stamp it.
    fn arm(&self, run: &str, call_id: &str) {
        let mut runs = self.lock();
        if let Some(pending) = runs.iter_mut().find(|r| r.run == run)
            && let Some(at) = pending.recorded.iter().position(|e| e.call_id == call_id)
        {
            let entry = pending.recorded.remove(at);
            pending.armed.push(entry);
        }
    }

    /// Every armed attempt of `run`, forgotten as they are taken.
    fn take_armed(&self, run: &str) -> Vec<Entry> {
        let mut runs = self.lock();
        runs.iter_mut()
            .find(|r| r.run == run)
            .map(|pending| std::mem::take(&mut pending.armed))
            .unwrap_or_default()
    }

    /// The run ended: forget what is left of it.
    fn forget(&self, run: &str) {
        self.lock().retain(|r| r.run != run);
    }

    /// How many attempts the tracker holds, for a test.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock()
            .iter()
            .map(|r| r.recorded.len() + r.armed.len())
            .sum()
    }
}

/// One observation to write.
#[derive(Debug, PartialEq)]
pub(crate) struct Stamp {
    pub(crate) scope: Scope,
    pub(crate) attempt: AttemptId,
    pub(crate) observation: Observation,
}

/// The plugin that stamps an attempt's outcome from a check's result. See the module.
pub struct SiOutcomeObserver {
    memory: Arc<dyn SiMemory>,
    tracker: Arc<Tracker>,
}

impl std::fmt::Debug for SiOutcomeObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiOutcomeObserver").finish_non_exhaustive()
    }
}

impl SiOutcomeObserver {
    pub(crate) fn new(memory: Arc<dyn SiMemory>, tracker: Arc<Tracker>) -> Self {
        Self { memory, tracker }
    }

    /// What `event` says to write, after updating what the tracker follows. Pure but for the
    /// tracker, so the rules are tested without a runtime.
    pub(crate) fn plan(&self, event: &HookEvent) -> Vec<Stamp> {
        let run = event.header.run.as_str();
        match event.kind {
            EventKind::ToolCompleted => {
                let tool = event.fields.get("tool").and_then(Value::as_str);
                let call = event.fields.get("call_id").and_then(Value::as_str);
                if let (Some(SI_RECORD), Some(call)) = (tool, call) {
                    self.tracker.arm(run, call);
                }
                Vec::new()
            }
            EventKind::RunEnded | EventKind::RunCancelled => {
                self.tracker.forget(run);
                Vec::new()
            }
            EventKind::Custom if event.custom.as_deref() == Some(SI_CHECK_EVENT) => {
                let data = event.fields.get("data");
                let passed = data.and_then(|d| d.get("passed")).and_then(Value::as_bool);
                let preexisting = data
                    .and_then(|d| d.get("preexisting"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let Some(passed) = passed else {
                    // An event that does not say is no evidence.
                    return Vec::new();
                };
                if !passed && preexisting {
                    return Vec::new();
                }
                let (outcome, said) = if passed {
                    (Outcome::Success, "passed")
                } else {
                    (Outcome::Failure, "failed")
                };
                self.tracker
                    .take_armed(run)
                    .into_iter()
                    .map(|entry| Stamp {
                        scope: entry.scope,
                        attempt: entry.attempt,
                        observation: Observation::new(
                            outcome,
                            format!("the run's check {said} after this attempt"),
                        ),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

impl Plugin for SiOutcomeObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn events(&self) -> Vec<EventSpec> {
        vec![si_check_event()]
    }

    fn subscriptions(&self) -> Subscriptions {
        Subscriptions::of([
            "tool.completed",
            "run.ended",
            "run.cancelled",
            SI_CHECK_EVENT,
        ])
        .unwrap_or_else(|_| Subscriptions::none())
    }

    fn observe(&self, event: &HookEvent) -> Result<(), HookError> {
        let stamps = self.plan(event);
        if stamps.is_empty() {
            return Ok(());
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("no async runtime: the outcome of an attempt is not stamped");
            return Ok(());
        };
        let memory = Arc::clone(&self.memory);
        runtime.spawn(async move {
            for stamp in stamps {
                if let Err(error) = memory
                    .observe(&stamp.scope, &stamp.attempt, stamp.observation)
                    .await
                {
                    tracing::warn!(%error, attempt = %stamp.attempt, "an attempt's outcome was not stamped");
                }
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
