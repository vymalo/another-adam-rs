//! A run that ends `failed` or is cancelled leaves one line in the log, with its id and the
//! error's class and never its content.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_cell::Cell;
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_runtime::{Agent, AgentError, Ctx, Inbound, RetryPolicy, RunView, Runtime, Transition};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct Captured(Arc<Cell<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Capture what the current thread logs (a `#[tokio::test]` runs on one) at `INFO` and above.
fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let sink = Captured::default();
    let guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .finish(),
    );
    (sink, guard)
}

fn lines(sink: &Captured, message: &str) -> Vec<String> {
    let text = String::from_utf8(sink.0.get()).expect("utf-8");
    text.lines()
        .filter(|line| line.contains(message))
        .map(str::to_owned)
        .collect()
}

const FAILED: &str = "a run ended failed";
const CANCELLED: &str = "a run was cancelled";

/// Ends as the start payload's `how` says.
struct Ends;

#[async_trait]
impl Agent for Ends {
    type State = Value;

    fn name(&self) -> &str {
        "ends"
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        Ok(input.payload)
    }

    async fn step(&self, _ctx: &mut Ctx, state: Value) -> Result<Transition<Value>, AgentError> {
        match state["how"].as_str() {
            Some("verdict") => Ok(Transition::Fail {
                state,
                error: "SECRET-VERDICT".into(),
            }),
            Some("permanent") => Err(AgentError::permanent("SECRET-ERROR")),
            Some("rejected") => Err(AgentError::rejected("SECRET-REFUSAL")),
            Some("transient") => Err(AgentError::transient("SECRET-BUSY")),
            Some("park") => Ok(Transition::Park {
                state,
                wake_at: None,
            }),
            _ => Ok(Transition::Done {
                state,
                output: json!("done"),
            }),
        }
    }
}

fn runtime() -> Runtime {
    let store: DynStore = Arc::new(MemoryStore::new());
    Runtime::builder(store)
        .agent(Ends)
        .worker_id("w")
        .retry(RetryPolicy::none())
        .poll_interval(Duration::from_millis(20))
        .build()
}

/// Run `how` under a worker until `until` holds.
async fn run(rt: &Runtime, how: &str, until: impl Fn(&RunView) -> bool) -> RunId {
    let run = rt
        .start(
            "ends",
            Inbound::new("start", json!({"how": how, "prompt": "SECRET-PROMPT"})),
            None,
        )
        .await
        .expect("start");
    let (stop, rx) = oneshot::channel::<()>();
    let worker = tokio::spawn({
        let rt = rt.clone();
        async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        }
    });
    // A bound for a bug, never a duration the test relies on.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !until(&rt.view(run).await.expect("view").expect("run")) {
        assert!(Instant::now() < deadline, "the run never got there");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Stop drains: what the transition logs after its commit is written by now.
    let _ = stop.send(());
    worker.await.expect("worker").expect("worker ran");
    run
}

#[tokio::test]
async fn a_run_that_fails_is_warned_once_with_its_class_and_no_content() {
    for (how, class) in [
        ("verdict", "verdict"),
        ("permanent", "Invalid"),
        ("rejected", "Rejected"),
        ("transient", "transient"),
    ] {
        let (sink, _guard) = capture();
        let rt = runtime();
        let id = run(&rt, how, |v| v.status == RunStatus::Failed).await;

        let failed = lines(&sink, FAILED);
        assert_eq!(failed.len(), 1, "{how}: {failed:?}");
        assert!(failed[0].contains(" WARN "), "{failed:?}");
        assert!(failed[0].contains(&id.to_string()), "{failed:?}");
        assert!(failed[0].contains("agent=ends"), "{failed:?}");
        assert!(
            failed[0].contains(&format!("class=\"{class}\"")),
            "{how}: {failed:?}"
        );
        assert!(!failed[0].contains("SECRET"), "{failed:?}");
    }
}

#[tokio::test]
async fn a_cancelled_run_is_logged_once_without_the_reason() {
    let (sink, _guard) = capture();
    let rt = runtime();
    let id = run(&rt, "park", |v| v.waiting).await;

    rt.cancel(id, "SECRET-REASON").await.expect("cancel");
    // A second cancel finds the run ended and says nothing.
    rt.cancel(id, "SECRET-REASON").await.expect("cancel again");

    let cancelled = lines(&sink, CANCELLED);
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert!(cancelled[0].contains(" INFO "), "{cancelled:?}");
    assert!(cancelled[0].contains(&id.to_string()), "{cancelled:?}");
    assert!(cancelled[0].contains("agent=ends"), "{cancelled:?}");
    assert!(!cancelled[0].contains("SECRET"), "{cancelled:?}");
    assert!(lines(&sink, FAILED).is_empty());
}

#[tokio::test]
async fn a_run_that_finishes_logs_neither() {
    let (sink, _guard) = capture();
    let rt = runtime();
    run(&rt, "done", |v| v.status == RunStatus::Done).await;

    assert!(lines(&sink, FAILED).is_empty());
    assert!(lines(&sink, CANCELLED).is_empty());
}
