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
