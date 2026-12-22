//! A run on a person's own model never falls back to a platform model (ADR 0137): no answer of the gateway for an own model
//! starts a switch, with the confirmation on or off, and the gateway's refusal of a key or a cap is final, never retried or
//! parked. The run ends with the gateway's sentence. A scripted `MockModel`, a real `Runtime` with a worker.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    Conversation, LlmAgent, LlmAgentBuilder, MODEL_CONTEXT_KEY, ModelBinding, user_message,
};
use adam_model::{
    DynModel, MockModel, ModelError, ModelRequest, Park, ReasoningEffort, SwitchConfirm,
};
use adam_runtime::{CollectingSink, Inbound, ManualClock, RetryPolicy, RunEvent, RunView, Runtime};
use serde_json::{Value, json};
use tokio::sync::oneshot;

const BASE: &str = "big-model";
const OWN: &str = "own.openai.gpt-4.1";
const LITE: &str = "lite-model";

struct Rig {
    mock: Arc<MockModel>,
    sink: CollectingSink,
    store: DynStore,
    rt: Runtime,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl Rig {
    fn new(configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder) -> Self {
        Self::over(Arc::new(MemoryStore::new()), configure)
    }

    fn over(store: DynStore, configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder) -> Self {
        Self::with(MockModel::new(), store, configure)
    }

    fn with(
        mock: MockModel,
        store: DynStore,
        configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder,
    ) -> Self {
        let mock = Arc::new(mock);
        let model: DynModel = mock.clone();
        let agent: LlmAgent = configure(LlmAgent::builder("llm", model, BASE)).build();
        let sink = CollectingSink::new();
        let rt = Runtime::builder(store.clone())
            .clock(ManualClock::new())
            .event_sink(sink.clone())
            .worker_id("w")
            .poll_interval(Duration::from_millis(10))
            .lease_ttl(Duration::from_secs(10))
            .retry(RetryPolicy::new(3).with_backoff(Duration::ZERO, Duration::ZERO))
            .agent(agent)
            .build();
        let (stop, rx) = oneshot::channel::<()>();
        let worker_rt = rt.clone();
        let worker = tokio::spawn(async move {
            worker_rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
                .expect("worker result");
        });
        Self {
            mock,
            sink,
            store,
            rt,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    async fn start(&self) -> RunId {
        self.rt
            .start("llm", user_message("go"), None)
            .await
            .expect("start")
    }

    async fn start_with(&self, payload: Value) -> RunId {
        self.rt
            .start("llm", Inbound::new("message", payload), None)
            .await
            .expect("start")
    }

    async fn until(&self, run: RunId, status: RunStatus) -> RunView {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let view = self.rt.view(run).await.expect("view").expect("run exists");
            if view.status == status {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {status:?}; last view: {view:#?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn state(&self, run: RunId) -> Conversation {
        let state = self.rt.state(run).await.expect("state").expect("the run");
        serde_json::from_value(state).expect("a Conversation")
    }

    async fn journal(&self, run: RunId) -> String {
        let entries = self.store.journal_list(run).await.expect("journal");
        serde_json::to_string(
            &entries
                .iter()
                .map(|e| json!({"name": e.name, "ok": e.ok, "payload": e.payload}))
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            tokio::time::timeout(Duration::from_secs(10), worker)
                .await
                .expect("worker stops in time")
                .expect("worker task");
        }
    }
}

fn locked(model: &str) -> ModelError {
    ModelError::ModelLocked {
        model: model.into(),
    }
}

fn lite() -> ModelBinding {
    ModelBinding::new(LITE, 2048).reasoning_effort(Some(ReasoningEffort::Low))
}

fn models(requests: &[ModelRequest]) -> Vec<&str> {
    requests.iter().map(|r| r.model.as_str()).collect()
}

fn own_key(status: u16, code: &str, message: &str) -> ModelError {
    ModelError::OwnKey {
        status,
        code: code.into(),
        message: message.into(),
    }
}

/// A run whose first message picks the person's own model.
fn picking_own() -> Value {
    json!({"text": "go", "context": {MODEL_CONTEXT_KEY: {"model": OWN}}})
}

type Configure = fn(LlmAgentBuilder) -> LlmAgentBuilder;

/// Every setting that could start a switch: a fallback, and the confirmation on and off.
fn settings() -> [(&'static str, Configure); 2] {
    [
        ("confirm on", |b| {
            b.model_fallback(lite())
                .model_switch_confirm(SwitchConfirm::On)
        }),
        ("confirm off", |b| {
            b.model_fallback(lite())
                .model_switch_confirm(SwitchConfirm::Off)
        }),
    ]
}

async fn assert_no_switch(rig: &Rig, run: RunId, label: &str) {
    assert!(rig.state(run).await.model_switch.is_none(), "{label}");
    let steps = rig
        .sink
        .events_for(run)
        .into_iter()
        .filter(|e| matches!(e, RunEvent::Step(s) if s.id.starts_with("model-switch") || s.id.starts_with("switch:")))
        .count();
    assert_eq!(steps, 0, "{label}: no step of a switch");
}

/// A refusal the loop reads as final: the run fails with the gateway's sentence, after one call, on the own model only.
async fn ends_on_the_own_model(error: impl Fn() -> ModelError, said: &str) {
    for (label, configure) in settings() {
        let rig = Rig::new(configure);
        rig.mock.push_error(error());
        // What a fallback would answer, were it asked: the test fails if it is.
        rig.mock.push_text("ANSWERED BY A PLATFORM MODEL");
        let run = rig.start_with(picking_own()).await;
        let view = rig.until(run, RunStatus::Failed).await;
        let message = view.error.unwrap();
        assert!(
            message.starts_with("model call failed: "),
            "{label}: {message}"
        );
        assert!(message.contains(said), "{label}: {message}");
        assert_eq!(
            models(&rig.mock.requests()),
            [OWN],
            "{label}: one call, never a platform model"
        );
        assert_no_switch(&rig, run, label).await;
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_cap_reached_ends_the_run_with_the_gateways_sentence() {
    let said = "Your daily cap on your OpenAI key is reached. It resets at 00:00 UTC.";
    ends_on_the_own_model(|| own_key(429, "own_key_cap_reached", said), said).await;
}

#[tokio::test]
async fn a_refused_key_ends_the_run_with_the_gateways_sentence() {
    let said = "Your OpenAI key was refused by OpenAI.";
    ends_on_the_own_model(|| own_key(403, "own_key_refused", said), said).await;
}

#[tokio::test]
async fn a_model_not_found_ends_the_run() {
    let said = "does not exist or you do not have access to it";
    ends_on_the_own_model(
        || ModelError::invalid_request(format!("HTTP 404: The model `{OWN}` {said}.")),
        said,
    )
    .await;
}

#[tokio::test]
async fn a_locked_own_model_is_not_handed_to_the_fallback() {
    ends_on_the_own_model(|| locked(OWN), "does not allow the model").await;
}

#[tokio::test]
async fn an_own_model_over_a_usage_limit_is_not_parked_nor_handed_to_the_fallback() {
    ends_on_the_own_model(
        || ModelError::Refused {
            status: 402,
            slug: Some("over_limit".into()),
            retry_after: None,
            park: Park::UntilWoken,
        },
        "402",
    )
    .await;
}

/// A failure that waiting may cure is asked again of the same model: after a transient answer, and after a busy provider.
#[tokio::test]
async fn a_transient_answer_is_asked_again_of_the_own_model_only() {
    for (label, configure) in settings() {
        let rig = Rig::new(configure);
        for _ in 0..3 {
            rig.mock
                .push_error(ModelError::transient("HTTP 503: own_key_unavailable"));
        }
        rig.mock.push_text("ANSWERED BY A PLATFORM MODEL");
        let run = rig.start_with(picking_own()).await;
        let view = rig.until(run, RunStatus::Failed).await;
        assert!(
            view.error.unwrap().contains("own_key_unavailable"),
            "{label}"
        );
        let asked = rig.mock.requests();
        assert!(asked.len() >= 2, "{label}: it was asked again");
        assert!(
            models(&asked).iter().all(|m| *m == OWN),
            "{label}: {:?}",
            models(&asked)
        );
        assert_no_switch(&rig, run, label).await;
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_busy_provider_parks_the_own_model_run_and_never_switches() {
    for (label, configure) in settings() {
        let rig = Rig::new(configure);
        rig.mock.push_error(ModelError::ModelBusy {
            retry_after: Some(Duration::from_secs(60)),
        });
        rig.mock.push_text("ANSWERED BY A PLATFORM MODEL");
        let run = rig.start_with(picking_own()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(models(&rig.mock.requests()), [OWN], "{label}");
        assert_no_switch(&rig, run, label).await;
        rig.stop().await;
    }
}
