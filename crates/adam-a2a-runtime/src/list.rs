//! `ListTasks` over the run store: a caller's tasks, newest update first, by keyset cursor.
//!
//! The store does the scoping, the status narrowing it can express and the paging
//! ([`Store::list_runs`](adam_core::Store::list_runs): one indexed read per page). What it cannot
//! express is the A2A state, which is derived from a run's status **and** its error text, its
//! lease and its version (see [`task_state`](crate::task_state)): `failed` and `canceled` are both
//! a failed run, `submitted` and `working` both a runnable one. So the store narrows by the run
//! statuses the state can come from, and each candidate is read as a task from the record the
//! listing returned ([`view_from_record`]): its state is already there, and the lease is read only
//! for the one record whose state can still turn from `submitted` to `working` (a runnable run at
//! version 1, before a worker's first commit). A page is then one count, one list and one lease
//! read per runnable run at version 1 (submitted, or claimed and still at version 1), not two more
//! queries per record.
//!
//! `total_size` comes from [`Store::count_runs`](adam_core::Store::count_runs) over those statuses,
//! so it is **exact** with no `status` filter, for `completed` (one status, one state) and for the
//! states this backend never produces (`0`), and an **upper bound** for `failed`, `canceled`,
//! `input-required`, `auth-required`, `working` and `submitted`, whose statuses also hold runs in another state.
//! An exact count would read every run. The tasks of a page are always exactly the ones asked for.
//!
//! The scan is bounded ([`MAX_SCAN`]): a page that cannot be filled within it is returned short
//! with a token that continues from where the scan stopped.

use a2a::{Task, TaskState};
use adam_a2a::{BackendError, Caller, PageToken, TaskPage, TaskQuery};
use adam_core::time::Timestamp;
use adam_core::{ConversationScope, RunId, RunQuery, RunRecord, RunStatus};
use adam_runtime::{RunView, RuntimeError, view_from_record};
use uuid::Uuid;

use crate::backend::{RuntimeTaskBackend, map_err};
use crate::child_sessions::{ContextKind, kind_of};
use crate::convert::{chrono_of, decode_conversation, encode_conversation, timestamp_of};

/// The most runs one page reads while looking for matches that need their state read. A filter
/// that matches rarely returns a short page and a token instead of reading a whole history.
pub const MAX_SCAN: usize = 500;

/// The run statuses a task in `state` can come from, and whether that is exact (every run in
/// those statuses is in that state). `None` statuses: the state is never produced here.
fn narrowing(state: Option<&TaskState>) -> (Option<Vec<RunStatus>>, bool) {
    match state {
        None => (None, true),
        Some(TaskState::Completed) => (Some(vec![RunStatus::Done]), true),
        Some(TaskState::Failed | TaskState::Canceled) => (Some(vec![RunStatus::Failed]), false),
        Some(TaskState::InputRequired | TaskState::AuthRequired) => {
            (Some(vec![RunStatus::Parked]), false)
        }
        Some(TaskState::Working) => (Some(vec![RunStatus::Runnable, RunStatus::Parked]), false),
        Some(TaskState::Submitted) => (Some(vec![RunStatus::Runnable]), false),
        // Never produced by this backend (`rejected`) or no state at all.
        Some(TaskState::Rejected | TaskState::Unspecified) => (Some(Vec::new()), true),
    }
}

impl RuntimeTaskBackend {
    /// The record as a task: of its root context, or a round of the session being listed.
    async fn shaped(
        &self,
        rec: &RunRecord,
        view: RunView,
        session: Option<&(adam_runtime::SessionView, String)>,
    ) -> Option<Task> {
        match session {
            Some((session, parent)) => {
                let context = adam_runtime::session_conversation_id(parent, session.id);
                Some(
                    self.listed_round(session, &context, parent, rec, view)
                        .await,
                )
            }
            None => {
                let (_, context) = decode_conversation(rec.conversation_id.as_deref()?)?;
                Some(self.listed_task(&view, &context).await)
            }
        }
    }

    pub(crate) async fn list_tasks(
        &self,
        caller: &Caller,
        query: &TaskQuery,
    ) -> Result<TaskPage, BackendError> {
        let kind = query.context_id.as_deref().map(kind_of);
        let Some(ContextKind::Child(parent, session)) = kind else {
            if matches!(kind, Some(ContextKind::TooDeep)) && self.sessions_activated(caller) {
                return Ok(TaskPage::default());
            }
            let mut page = self.scan(caller, query, &self.agent, None).await?;
            // The tasks of one parent context all say the same sessions.
            if let Some(context) = query.context_id.as_deref()
                && self.sessions_activated(caller)
                && let Some(entry) = self.sessions_object(caller, context).await
            {
                for task in &mut page.tasks {
                    task.metadata
                        .get_or_insert_with(Default::default)
                        .insert(adam_a2a::CHILD_SESSIONS_EXTENSION.to_owned(), entry.clone());
                }
            }
            return Ok(page);
        };
        if !self.sessions_activated(caller) {
            return Err(BackendError::InvalidParams(
                "a child context is listed with child-sessions/v1 activated".to_owned(),
            ));
        }
        // An unknown session, or another caller's, is an empty page.
        let Some(view) = self.session_of(caller, &parent, session).await? else {
            return Ok(TaskPage::default());
        };
        let agent = view.agent.clone();
        self.scan(caller, query, &agent, Some((view, parent))).await
    }

    /// The scan of one agent's runs in the scope the query names. `session` is the session a child
    /// context lists (its runs are shaped as rounds); `None` lists root tasks.
    async fn scan(
        &self,
        caller: &Caller,
        query: &TaskQuery,
        agent: &str,
        session: Option<(adam_runtime::SessionView, String)>,
    ) -> Result<TaskPage, BackendError> {
        let after = query
            .page_token
            .as_deref()
            .map(|token| PageToken::decode(token, caller, query))
            .transpose()?
            .map(|t| {
                Uuid::parse_str(&t.id)
                    .map(|id| (timestamp_of(t.updated_at), RunId(id)))
                    .map_err(|_| BackendError::InvalidParams("invalid page token".to_owned()))
            })
            .transpose()?;

        // Only the caller's conversations, before anything else: `<subject>:` is a prefix no other
        // subject's conversations share (a `:` in a subject is escaped). The agent stays in the
        // query: a session's conversation id also starts with `<subject>:`, and only its helper
        // agent's runs may be listed from there.
        let scope = match (&session, &query.context_id) {
            (Some((view, _)), _) => ConversationScope::Exact(view.conversation_id.clone()),
            (None, Some(context)) => {
                ConversationScope::Exact(encode_conversation(&caller.subject, context))
            }
            (None, None) => ConversationScope::Prefix(encode_conversation(&caller.subject, "")),
        };
        let (statuses, exact) = narrowing(query.status.as_ref());
        let mut runs = RunQuery::new(agent, scope, 0);
        runs.statuses = statuses;
        runs.updated_since = query.status_timestamp_after.map(timestamp_of);
        if runs.statuses.as_ref().is_some_and(Vec::is_empty) {
            return Ok(TaskPage::default());
        }
        let store = self.runtime.store();
        let total = store
            .count_runs(&runs)
            .await
            .map_err(|e| map_err(e.into()))?;

        let want = query.page_size + 1;
        let batch = want.clamp(50, 200);
        let mut found: Vec<(Task, Timestamp, RunId)> = Vec::new();
        let mut cursor = after;
        let mut scanned = 0usize;
        let mut exhausted = false;
        'scan: loop {
            runs.after = cursor;
            runs.limit = batch;
            let page = store
                .list_runs(&runs)
                .await
                .map_err(|e| map_err(e.into()))?;
            let n = page.len();
            for rec in page {
                cursor = Some((rec.updated_at, rec.id));
                scanned += 1;
                // `task_state` needs the lease only where it can still say `submitted` or
                // `working`: a runnable run at version 1, the record as created, before any worker
                // has committed. Every other row is not claimed, whatever lease it carries, so its
                // lease is not read. The record was read before the lease, so a run that commits in
                // between reads as it was listed; the next listing has it.
                let lease = if rec.status == RunStatus::Runnable && rec.version <= 1 {
                    match store.lease_until(rec.id).await {
                        Ok(until) => until,
                        Err(e) => return Err(map_err(e.into())),
                    }
                } else {
                    None
                };
                let claimed = adam_core::claimed(rec.status, lease, self.runtime.now());
                // The record already holds the state a view is built from: decode it here instead
                // of reading the run again (two more queries and a second state read per task).
                // The state moves into the view; the rest of the record (a few strings) is what
                // `shaped` reads, so it is cloned after the state is taken, not with it.
                let mut rec = rec;
                let state = std::mem::take(&mut rec.state);
                let view = match view_from_record(
                    RunRecord {
                        state,
                        ..rec.clone()
                    },
                    claimed,
                ) {
                    Ok(view) => view,
                    Err(RuntimeError::Corrupt { .. }) => {
                        tracing::warn!(run = %rec.id, "a task of the caller has an unreadable state; it is not listed");
                        continue;
                    }
                    Err(e) => return Err(map_err(e)),
                };
                let Some(task) = self.shaped(&rec, view, session.as_ref()).await else {
                    continue;
                };
                if !exact
                    && query
                        .status
                        .as_ref()
                        .is_some_and(|s| &task.status.state != s)
                {
                    if scanned >= MAX_SCAN {
                        break 'scan;
                    }
                    continue;
                }
                found.push((task, rec.updated_at, rec.id));
                if found.len() == want || scanned >= MAX_SCAN {
                    break 'scan;
                }
            }
            if n < batch {
                exhausted = true;
                break;
            }
        }

        let more = found.len() > query.page_size || (!exhausted && found.len() < want);
        found.truncate(query.page_size);
        // The next page starts after the last task returned; a page cut short by the scan bound
        // continues after the last run looked at.
        let position = if found.len() == query.page_size && more {
            found.last().map(|(_, at, id)| (*at, *id))
        } else {
            cursor
        };
        let next = more
            .then_some(position)
            .flatten()
            .map(|(at, id)| PageToken::encode(caller, query, chrono_of(at), &id.to_string()));
        Ok(TaskPage::new(
            found.into_iter().map(|(task, _, _)| task).collect(),
            next,
            usize::try_from(total).unwrap_or(usize::MAX),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_statuses_a_state_can_come_from() {
        assert_eq!(narrowing(None), (None, true));
        assert_eq!(
            narrowing(Some(&TaskState::Completed)),
            (Some(vec![RunStatus::Done]), true)
        );
        for state in [TaskState::Failed, TaskState::Canceled] {
            assert_eq!(
                narrowing(Some(&state)),
                (Some(vec![RunStatus::Failed]), false)
            );
        }
        assert_eq!(
            narrowing(Some(&TaskState::Submitted)),
            (Some(vec![RunStatus::Runnable]), false)
        );
        assert_eq!(
            narrowing(Some(&TaskState::Working)),
            (Some(vec![RunStatus::Runnable, RunStatus::Parked]), false)
        );
        // `auth-required` is a run parked on the model after a 401 or 403 (ADR 0067).
        for state in [TaskState::InputRequired, TaskState::AuthRequired] {
            assert_eq!(
                narrowing(Some(&state)),
                (Some(vec![RunStatus::Parked]), false)
            );
        }
        for state in [TaskState::Rejected, TaskState::Unspecified] {
            assert_eq!(
                narrowing(Some(&state)),
                (Some(Vec::new()), true),
                "never produced"
            );
        }
    }
}
