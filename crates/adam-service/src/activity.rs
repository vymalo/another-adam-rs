//! `GET /internal/activity`: what the run store says about the work of this service's agents.
//!
//! The body is `{"busy": <runs a worker holds a live lease on>, "nextDueAt": <RFC 3339, omitted
//! when no open run is waiting>, "replayEpoch": <newest journal epoch the agents replay>,
//! "minReplayEpoch": <oldest they still replay>, "openRuns": {"<epoch>": <count>}}`. It carries no
//! run content and no secret. The route sits behind the same bearer authentication as every route
//! but `/healthz`.
//!
//! `replayEpoch` and `minReplayEpoch` are **declarations** of the registered agents
//! ([`Runtime::epoch_range`](adam_runtime::Runtime::epoch_range)), read per request; they are
//! omitted when nothing is registered or the registrations do not intersect. `openRuns` is a
//! **fact** of the store, counted by the epoch each open run started on (ADR 0076), and it is
//! **omitted** — not empty — when the store cannot project a run's epoch yet: a drain reads a
//! missing count as "keep the old workload", and an empty map as "nothing left to finish".
//!
//! `GET /internal/activity/revision` is the same listener, the same bearer and the same store read,
//! answered for **this workload's revision** (`revision-activity/v1`, [`REVISION_ACTIVITY_EXTENSION`]):
//! `{"extension": <the URI>, "replayEpoch", "minReplayEpoch", "openRuns": <number>}`. `openRuns` is
//! the open runs that started on an epoch in `minReplayEpoch..=replayEpoch`, the only runs this
//! revision's code can step; a run of an epoch outside the range belongs to another revision and is
//! not counted. It is **omitted** when the store cannot project epochs or no agent is registered,
//! and a reader keeps the revision then. It carries counts and epochs, never a run id, an owner or
//! a conversation.

use adam_a2a::REVISION_ACTIVITY_EXTENSION;
use adam_core::{DynStore, PoolStats, store::now};
use adam_otel::labels::StorePool;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::Arc;

/// The route for `agents`, over `store`, with the journal epochs its agents replay
/// ([`Runtime::epoch_range`](adam_runtime::Runtime::epoch_range)).
///
/// The range is a **function read per request**, not a value captured when the router is built: the
/// answer must describe the registration as it is when the request is served, so a test can register
/// a second agent between two calls and see the answer follow (ANR-1574).
pub(crate) fn router(
    store: DynStore,
    agents: Vec<String>,
    epochs: impl Fn() -> Option<(u32, u32)> + Send + Sync + 'static,
    pool: PoolSource,
) -> Router {
    Router::new()
        .route("/internal/activity", get(activity))
        .route("/internal/activity/revision", get(revision_activity))
        .with_state((store, agents, Arc::new(epochs), pool))
}

type EpochSource = Arc<dyn Fn() -> Option<(u32, u32)> + Send + Sync>;

/// The store's pool, when it has one that can answer: the adapter's name and its numbers.
type PoolSource = Option<(StorePool, Arc<dyn PoolStats>)>;

/// What the route's state carries: the store, the agents' names, the epoch range and the pool.
type ActivityState = (DynStore, Vec<String>, EpochSource, PoolSource);

async fn activity(
    State((store, agents, epochs, pool)): State<ActivityState>,
) -> Result<Json<Value>, StatusCode> {
    if let Some((kind, stats)) = &pool {
        match stats.pool_numbers().await {
            Ok(numbers) => crate::store_pool::record_pool(
                &opentelemetry::global::meter(crate::store_pool::SCOPE),
                *kind,
                &numbers,
            ),
            Err(error) => tracing::warn!(
                error = %adam_error::report(&error),
                "reading the store's pool numbers failed"
            ),
        }
    }
    match store.activity(&agents, now()).await {
        Ok(activity) => {
            crate::store_busy::record_store_busy(
                &opentelemetry::global::meter(crate::store_busy::SCOPE),
                activity.busy,
            );
            let mut body = json!({ "busy": activity.busy });
            if let Some(at) = activity.next_due_at {
                let meter = opentelemetry::global::meter(crate::store_busy::SCOPE);
                crate::store_busy::record_store_next_due(
                    &meter,
                    u64::try_from(at.0.duration_since(now().0).as_secs().max(0)).unwrap_or(0),
                );
                body["nextDueAt"] = Value::String(at.to_string());
            }
            // The range and the per-epoch counts are what a rolling deploy's drain reads
            // (ADR 0076): an absent `openRuns` means the store cannot project epochs, never "no
            // open runs".
            if let Some((replay, min)) = epochs() {
                body["replayEpoch"] = json!(replay);
                body["minReplayEpoch"] = json!(min);
            }
            if let Some(open) = &activity.open_runs {
                body["openRuns"] = json!(open);
            }
            Ok(Json(body))
        }
        Err(error) => {
            tracing::warn!(error = %adam_error::report(&error), "reading the store's activity failed");
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

/// The open runs a revision that replays `min..=replay` can step: every open run of the store whose
/// start epoch is in the range, and no other.
fn open_runs_in(open: &std::collections::BTreeMap<u32, u64>, min: u32, replay: u32) -> u64 {
    if min > replay {
        return 0;
    }
    open.range(min..=replay)
        .fold(0_u64, |sum, (_, count)| sum.saturating_add(*count))
}

/// `GET /internal/activity/revision`: the answer of [`REVISION_ACTIVITY_EXTENSION`].
///
/// Fail safe: with no epoch range or a store that cannot project epochs the answer has no
/// `openRuns`, which a drain reads as "no answer", never as "drained". A store error is a 503.
async fn revision_activity(
    State((store, agents, epochs, _pool)): State<ActivityState>,
) -> Result<Json<Value>, StatusCode> {
    let activity = store.activity(&agents, now()).await.map_err(|error| {
        tracing::warn!(error = %adam_error::report(&error), "reading the store's activity failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    let mut body = json!({ "extension": REVISION_ACTIVITY_EXTENSION });
    if let Some((replay, min)) = epochs() {
        body["replayEpoch"] = json!(replay);
        body["minReplayEpoch"] = json!(min);
        if let Some(open) = &activity.open_runs {
            body["openRuns"] = json!(open_runs_in(open, min, replay));
        }
    }
    Ok(Json(body))
}

#[cfg(test)]
mod tests {
    use super::{open_runs_in, router};
    use adam_core::store::{NewRun, RunStatus};
    use adam_core::{DynStore, MemoryStore};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const AGENT: &str = "revision-agent";

    /// Serve the route over `store` with the epoch range `range`, and read `path`.
    async fn ask(store: &DynStore, range: Option<(u32, u32)>, path: &str) -> (u16, Value) {
        let app = router(store.clone(), vec![AGENT.to_owned()], move || range, None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap();
        let status = response.status().as_u16();
        let body = response.text().await.unwrap();
        server.abort();
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    async fn open_run(store: &DynStore, agent: &str, epoch: u32, status: RunStatus) {
        let mut run = NewRun::new(agent, json!({ "epoch": epoch }));
        run.status = status;
        store.create_run(run).await.unwrap();
    }

    fn memory() -> DynStore {
        Arc::new(MemoryStore::new())
    }

    const PATH: &str = "/internal/activity/revision";

    #[tokio::test]
    async fn an_open_run_of_the_revisions_epochs_counts_and_a_finished_one_does_not() {
        let store = memory();
        open_run(&store, AGENT, 2, RunStatus::Runnable).await;
        open_run(&store, AGENT, 3, RunStatus::Parked).await;
        open_run(&store, AGENT, 3, RunStatus::Done).await;
        open_run(&store, AGENT, 3, RunStatus::Failed).await;
        let (status, body) = ask(&store, Some((3, 2)), PATH).await;
        assert_eq!(status, 200);
        assert_eq!(
            body,
            json!({
                "extension": "https://agents.vymalo.com/a2a/extensions/revision-activity/v1",
                "replayEpoch": 3, "minReplayEpoch": 2, "openRuns": 2
            })
        );
    }

    #[tokio::test]
    async fn another_revisions_runs_and_another_agents_are_not_counted() {
        let store = memory();
        // Older and newer than this revision's epochs 2..=3, and another agent's run inside them.
        open_run(&store, AGENT, 1, RunStatus::Runnable).await;
        open_run(&store, AGENT, 4, RunStatus::Runnable).await;
        open_run(&store, "someone-else", 2, RunStatus::Runnable).await;
        let (_, body) = ask(&store, Some((3, 2)), PATH).await;
        assert_eq!(body["openRuns"], json!(0), "{body}");
        // The same store answers another revision for its own range.
        let (_, older) = ask(&store, Some((1, 1)), PATH).await;
        assert_eq!(older["openRuns"], json!(1), "{older}");
    }

    #[tokio::test]
    async fn no_epoch_range_means_no_count() {
        let store = memory();
        open_run(&store, AGENT, 0, RunStatus::Runnable).await;
        let (status, body) = ask(&store, None, PATH).await;
        assert_eq!(status, 200);
        assert_eq!(
            body,
            json!({ "extension": "https://agents.vymalo.com/a2a/extensions/revision-activity/v1" }),
            "a revision that cannot name its epochs gives no number a drain could read as zero"
        );
    }

    #[tokio::test]
    async fn the_answer_has_no_run_content_and_the_old_route_is_unchanged() {
        let store = memory();
        open_run(&store, AGENT, 0, RunStatus::Runnable).await;
        let (_, body) = ask(&store, Some((0, 0)), PATH).await;
        let mut keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["extension", "minReplayEpoch", "openRuns", "replayEpoch"]
        );
        let (_, old) = ask(&store, Some((0, 0)), "/internal/activity").await;
        let mut keys: Vec<_> = old.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "busy",
                "minReplayEpoch",
                "nextDueAt",
                "openRuns",
                "replayEpoch"
            ]
        );
    }

    #[test]
    fn only_the_epochs_of_the_range_count() {
        let open = BTreeMap::from([(1, 5), (2, 3), (3, 1), (4, 7)]);
        assert_eq!(open_runs_in(&open, 2, 3), 4);
        assert_eq!(open_runs_in(&open, 3, 3), 1);
        assert_eq!(open_runs_in(&open, 5, 9), 0);
        assert_eq!(open_runs_in(&BTreeMap::new(), 0, 9), 0);
    }

    #[test]
    fn an_empty_range_counts_nothing_and_a_sum_saturates() {
        let open = BTreeMap::from([(1, u64::MAX), (2, 1)]);
        assert_eq!(open_runs_in(&open, 3, 1), 0);
        assert_eq!(open_runs_in(&open, 1, 2), u64::MAX);
    }
}
