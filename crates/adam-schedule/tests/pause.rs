//! Pause and resume of a caller's schedule (`schedules/v1`), on the memory store with a manual
//! clock: a paused schedule fires nothing and counts no slot as missed, a resume arms the first
//! slot after the call, a one-shot that passes while paused is spent without firing, a pause
//! survives a restart, and both are idempotent and the caller's own.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_core::{ConversationScope, DynStore, MemoryStore, RunId, RunQuery, RunRecord, RunStatus};
use adam_runtime::Classify;
use adam_runtime::{
    Agent, AgentError, Clock, Ctx, ErrorClass, Inbound, ManualClock, Runtime, RuntimeError,
    Transition,
};
use adam_schedule::{
    NewSchedule, OwnedLimits, OwnedSchedules, SchedulerAgent, SchedulerState, scheduler_agent_name,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::oneshot;

const ROOT: &str = "coder";

/// A root agent: it finishes at once with the message it was started with.
#[derive(Clone)]
struct Root;

#[async_trait]
impl Agent for Root {
    type State = Value;

    fn name(&self) -> &str {
        ROOT
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        Ok(json!({ "payload": input.payload }))
    }

    async fn step(&self, _ctx: &mut Ctx, state: Value) -> Result<Transition<Value>, AgentError> {
        Ok(Transition::Done {
            output: state.clone(),
            state,
        })
    }
}

/// A clock at half past the current hour, thirty minutes from any boundary a test crosses by less
/// than that (`ManualClock` follows the wall clock plus what a test advanced).
fn half_past_clock() -> ManualClock {
    let clock = ManualClock::new();
    let into_hour = clock.now().0.as_second().rem_euclid(3600);
    clock.advance(Duration::from_secs(
        u64::try_from((1800 - into_hour).rem_euclid(3600)).expect("non-negative"),
    ));
    clock
}

fn runtime(store: &DynStore, clock: &ManualClock, worker: &str) -> Runtime {
    Runtime::builder(store.clone())
        .agent(SchedulerAgent::new(ROOT))
        .agent(Root)
        .worker_id(worker)
        .clock(clock.clone())
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_secs(10))
        .build()
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<Result<(), RuntimeError>>,
}

fn spawn_worker(rt: &Runtime) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
    let rt = rt.clone();
    let handle = tokio::spawn(async move {
        rt.run_worker(async {
            let _ = rx.await;
        })
        .await
    });
    Worker { stop, handle }
}

impl Worker {
    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("worker stops in time")
            .expect("worker task")
            .expect("worker result");
    }
}

fn owned(rt: &Runtime) -> OwnedSchedules {
    OwnedSchedules::new(rt.clone(), ROOT, OwnedLimits::default())
}

fn hourly() -> NewSchedule {
    NewSchedule {
        cron: Some("0 * * * *".into()),
        prompt: "Go.".into(),
        ..NewSchedule::default()
    }
}

fn after(text: &str) -> NewSchedule {
    NewSchedule {
        after: Some(text.into()),
        prompt: "Go.".into(),
        ..NewSchedule::default()
    }
}

/// Wait until `check` holds, for at most ten seconds.
async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !check().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn scheduler(store: &DynStore, id: &str) -> RunRecord {
    store
        .load_run(RunId(uuid::Uuid::parse_str(id).unwrap()))
        .await
        .unwrap()
        .unwrap()
}

async fn state_of(rt: &Runtime, id: &str) -> SchedulerState {
    let run = RunId(uuid::Uuid::parse_str(id).unwrap());
    let view = rt.view(run).await.unwrap().unwrap();
    serde_json::from_value(view.state).unwrap()
}

/// Wait until the scheduler has stepped on its own and is parked with its inbox empty.
async fn settled(store: &DynStore, id: &str) {
    until("the scheduler to settle", || async {
        let rec = scheduler(store, id).await;
        rec.status == RunStatus::Parked && adam_runtime::pending_inbox_of(&rec).unwrap().is_empty()
    })
    .await;
}

async fn firings(store: &DynStore, id: &str) -> Vec<RunRecord> {
    store
        .list_runs(&RunQuery::new(
            ROOT,
            ConversationScope::Prefix(format!("alice:schedule/{id}@")),
            100,
        ))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_paused_schedule_fires_nothing_and_a_resume_arms_the_first_slot_after_the_call() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let rt = runtime(&store, &clock, "w1");
    let worker = spawn_worker(&rt);
    let schedules = owned(&rt);

    let made = schedules.create("alice", None, &hourly()).await.unwrap();
    assert!(!made.paused);
    settled(&store, &made.id).await;

    // The answer is the same before the scheduler has stepped: the pause is read from its inbox.
    schedules.pause("alice", None, &made.id).await.unwrap();
    let listed = schedules.list("alice", None).await.unwrap();
    assert!(listed[0].paused, "a pause is listed at once");
    assert_eq!(listed[0].next, None, "a paused schedule has no next slot");
    settled(&store, &made.id).await;
    assert!(state_of(&rt, &made.id).await.paused);

    // Three slots fall while paused: nothing fires, and nothing is counted as missed.
    clock.advance(Duration::from_secs(3 * 3600));
    assert!(firings(&store, &made.id).await.is_empty());

    // The pause survives a restart: a new process on the same store reads it.
    worker.stop().await;
    let rt = runtime(&store, &clock, "w2");
    let schedules = owned(&rt);
    assert!(schedules.list("alice", None).await.unwrap()[0].paused);
    let worker = spawn_worker(&rt);
    assert!(firings(&store, &made.id).await.is_empty());

    // The first slot after the resume is the next full hour.
    let called = rt.now();
    schedules.resume("alice", None, &made.id).await.unwrap();
    let listed = schedules.list("alice", None).await.unwrap();
    assert!(!listed[0].paused);
    let next = listed[0].next.clone().expect("a next slot");
    assert_eq!(next.parse::<adam_core::time::Timestamp>().unwrap(), {
        let hour = 3600;
        adam_core::time::Timestamp(
            jiff::Timestamp::from_second((called.0.as_second().div_euclid(hour) + 1) * hour)
                .unwrap(),
        )
    });
    settled(&store, &made.id).await;
    assert!(firings(&store, &made.id).await.is_empty(), "no late firing");

    clock.advance(Duration::from_secs(3600));
    until("the first slot after the resume to fire", || async {
        firings(&store, &made.id).await.len() == 1
    })
    .await;
    settled(&store, &made.id).await;
    let state = state_of(&rt, &made.id).await;
    assert_eq!(state.fired.len(), 1);
    assert_eq!(state.fired[0].missed, 0, "the paused slots are not counted");
    assert_eq!(state.fired[0].due.0.to_string(), next);
    worker.stop().await;
}

#[tokio::test]
async fn a_one_shot_that_passes_while_paused_is_spent_without_firing() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let rt = runtime(&store, &clock, "w1");
    let worker = spawn_worker(&rt);
    let schedules = owned(&rt);

    let made = schedules.create("alice", None, &after("1h")).await.unwrap();
    settled(&store, &made.id).await;
    schedules.pause("alice", None, &made.id).await.unwrap();
    settled(&store, &made.id).await;
    assert_eq!(
        scheduler(&store, &made.id).await.status,
        RunStatus::Parked,
        "still open before its time"
    );

    clock.advance(Duration::from_secs(2 * 3600));
    until("the one-shot to be spent", || async {
        scheduler(&store, &made.id).await.status == RunStatus::Done
    })
    .await;
    assert!(firings(&store, &made.id).await.is_empty());
    assert!(schedules.list("alice", None).await.unwrap().is_empty());
    let gone = schedules.resume("alice", None, &made.id).await.unwrap_err();
    assert_eq!(gone.class(), ErrorClass::NotFound);
    worker.stop().await;
}

#[tokio::test]
async fn a_one_shot_resumed_after_its_time_is_spent_and_one_resumed_before_it_fires() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let rt = runtime(&store, &clock, "w1");
    let schedules = owned(&rt);

    // No worker is stepping: the two schedules are paused, time passes for one of them only.
    let late = schedules.create("alice", None, &after("1h")).await.unwrap();
    let early = schedules.create("alice", None, &after("3h")).await.unwrap();
    schedules.pause("alice", None, &late.id).await.unwrap();
    schedules.pause("alice", None, &early.id).await.unwrap();
    clock.advance(Duration::from_secs(2 * 3600));
    schedules.resume("alice", None, &late.id).await.unwrap();
    schedules.resume("alice", None, &early.id).await.unwrap();

    let worker = spawn_worker(&rt);
    until("the late one to be spent", || async {
        scheduler(&store, &late.id).await.status == RunStatus::Done
    })
    .await;
    assert!(firings(&store, &late.id).await.is_empty());
    settled(&store, &early.id).await;
    clock.advance(Duration::from_secs(3600));
    until("the early one to fire", || async {
        firings(&store, &early.id).await.len() == 1
    })
    .await;
    worker.stop().await;
}

#[tokio::test]
async fn pause_and_resume_are_idempotent_and_the_callers_own() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let rt = runtime(&store, &clock, "w1");
    let schedules = owned(&rt);
    let made = schedules.create("alice", None, &hourly()).await.unwrap();

    // Resuming a schedule that is not paused changes nothing, and nothing is delivered.
    schedules.resume("alice", None, &made.id).await.unwrap();
    assert_eq!(scheduler(&store, &made.id).await.version, 1);
    // Pausing twice delivers once.
    schedules.pause("alice", None, &made.id).await.unwrap();
    let rec = scheduler(&store, &made.id).await;
    schedules.pause("alice", None, &made.id).await.unwrap();
    assert_eq!(scheduler(&store, &made.id).await.version, rec.version);
    assert_eq!(adam_runtime::pending_inbox_of(&rec).unwrap().len(), 1);
    // Pause then resume before the scheduler steps leaves it not paused, with the resume stamped.
    schedules.resume("alice", None, &made.id).await.unwrap();
    assert!(!schedules.list("alice", None).await.unwrap()[0].paused);

    // Another caller's id, a made-up one and a bad one are all "no such schedule".
    for id in [
        made.id.as_str(),
        "nope",
        "00000000-0000-0000-0000-000000000000",
    ] {
        let who = if id == made.id { "bob" } else { "alice" };
        for result in [
            schedules.pause(who, None, id).await,
            schedules.resume(who, None, id).await,
        ] {
            assert_eq!(result.unwrap_err().class(), ErrorClass::NotFound, "{id}");
        }
    }
    // A schedule made for a person is not paused as another person.
    let ada = Some(json!({"sub": "ada"}));
    let hers = schedules.create("orch", ada, &hourly()).await.unwrap();
    assert_eq!(
        schedules
            .pause("orch", Some("bob"), &hers.id)
            .await
            .unwrap_err()
            .class(),
        ErrorClass::NotFound
    );
    schedules
        .pause("orch", Some("ada"), &hers.id)
        .await
        .unwrap();
    assert!(
        !state_of(&rt, &made.id).await.paused,
        "alice's is untouched"
    );
    // The scheduler's own name is what the runs are under.
    assert_eq!(
        scheduler(&store, &hers.id).await.agent,
        scheduler_agent_name(ROOT)
    );
}
