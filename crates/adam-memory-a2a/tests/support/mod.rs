//! The fake delegate: a real A2A server (`adam-a2a`) whose backend plays a promotion delegate.
//!
//! It answers from a [`Script`] (what a judge says of each candidate) and a [`Mode`] (how it
//! misbehaves), and records what it was sent, so a test reads the request off the wire.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use a2a::{Artifact, Message, Part, PartContent, Task, TaskState, TaskStatus};
use adam_a2a::{
    A2aServer, AgentCardConfig, AuthConfig, BackendError, Caller, ExtensionConfig, ServerOptions,
    SkillConfig, TaskBackend, TaskEvent,
};
use adam_cell::Cell;
use adam_memory::{Deferral, DynPromotionPass, PassError, PassInput, PassReport, PromotionPass};
use adam_memory_a2a::wire::{
    Decision, MEDIA_TYPE, PROMOTION_EXTENSION, PromotionVerdicts, VERDICTS_SCHEMA, WireVerdict,
};
use adam_memory_testkit::{Say, Script};
use async_trait::async_trait;
use futures::stream::BoxStream;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

/// The promotion id with this text (an id is only its 64 hex digits).
pub fn pid(hex: &str) -> Option<adam_memory::PromotionId> {
    serde_json::from_value(json!(hex)).ok()
}

/// An obviously fake bearer token.
pub const TOKEN: &str = "fake-delegate-token-0000";

/// How the fake answers.
#[derive(Clone, Debug)]
pub enum Mode {
    /// A good answer from the script.
    Answer,
    /// The script's answer, plus a verdict for a promotion id that was never sent.
    AlsoAnswersAnUnsentId,
    /// The script's answer with one verdict repeated.
    RepeatsAVerdict,
    /// An answer for another pass.
    WrongPassId,
    /// An answer of another schema.
    WrongSchema,
    /// A verdict with a field the schema does not have.
    ExtraField,
    /// A verdict with a decision that is not one of the three.
    UnknownDecision,
    /// An answer with no verdict at all.
    Omits,
    /// A verdict with a blank reason.
    BlankReason,
    /// A verdict with a reason over the bound.
    LongReason,
    /// A suggestion on a rejection.
    SuggestsOnAReject,
    /// A task that completes with no artifact.
    NoArtifact,
    /// A task whose artifact is text.
    TextArtifact,
    /// A task whose artifact holds two parts.
    TwoParts,
    /// Data that is not an object of the schema.
    Garbage,
    /// A task that fails.
    TaskFails,
    /// A task that is rejected.
    TaskRejected,
    /// A task that is cancelled.
    TaskCancelled,
    /// A task that asks for input.
    NeedsInput,
    /// A task that works for this long, then answers.
    Slow(Duration),
    /// A task that works for ever.
    Never,
}

/// A suggestion the fake adds to the approval of one candidate.
#[derive(Clone, Debug, Default)]
pub struct Suggest {
    pub remedy: Option<String>,
    pub rationale: Option<String>,
    pub root_cause: Option<String>,
    pub audience: Option<String>,
}

/// What the fake saw of one `SendMessage`.
#[derive(Clone, Debug)]
pub struct Seen {
    pub message_id: String,
    /// The extension was activated on this request and the card declares it.
    pub activated: bool,
    pub media_type: Option<String>,
    pub request: Value,
}

struct Stored {
    task: Task,
    ready: Option<(Instant, Task)>,
}

pub struct State {
    script: Script,
    mode: Cell<Mode>,
    suggestions: Cell<BTreeMap<String, Suggest>>,
    seen: Cell<Vec<Seen>>,
    tasks: Cell<BTreeMap<String, Stored>>,
    cancelled: Cell<Vec<String>>,
    declare: bool,
}

pub struct FakeDelegate {
    pub addr: SocketAddr,
    pub state: Arc<State>,
    handle: JoinHandle<()>,
}

impl Drop for FakeDelegate {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

impl FakeDelegate {
    /// A delegate that declares the extension and answers from `script`.
    pub fn start(script: &Script) -> Self {
        Self::build(script, true)
    }

    /// A delegate whose card does not declare the extension.
    pub fn start_undeclared(script: &Script) -> Self {
        Self::build(script, false)
    }

    fn build(script: &Script, declare: bool) -> Self {
        // Bound synchronously, so a conformance `make` that is not async can start one.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State {
            script: script.clone(),
            mode: Cell::new(Mode::Answer),
            suggestions: Cell::new(BTreeMap::new()),
            seen: Cell::new(Vec::new()),
            tasks: Cell::new(BTreeMap::new()),
            cancelled: Cell::new(Vec::new()),
            declare,
        });
        let mut card = AgentCardConfig::new(
            "promotion-delegate",
            "A fake promotion delegate",
            format!("http://{addr}/").parse().unwrap(),
            "0.0.1",
        )
        .with_skill(SkillConfig::new(
            "judge",
            "Judge",
            "Judges promotion candidates",
        ));
        if declare {
            card = card.with_extension(ExtensionConfig::new(PROMOTION_EXTENSION));
        }
        let app = A2aServer::router_with_options(
            card,
            Arc::new(Backend {
                state: state.clone(),
            }),
            AuthConfig::BearerTokens(vec![SecretString::from(TOKEN)]),
            ServerOptions::default().with_docs(false),
        );
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            addr,
            state,
            handle,
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn mode(&self, mode: Mode) {
        self.state.mode.set(mode);
    }

    pub fn suggest(&self, promotion_id: &str, suggestion: Suggest) {
        self.state
            .suggestions
            .with(|map| map.insert(promotion_id.to_owned(), suggestion));
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.state.seen.get()
    }

    pub fn cancelled(&self) -> Vec<String> {
        self.state.cancelled.get()
    }
}

/// An address nothing listens on: bound, noted and released.
pub fn dead_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

struct Backend {
    state: Arc<State>,
}

impl Backend {
    fn answer(&self, request: &Value) -> Value {
        let mode = self.state.mode.get();
        let pass_id = request["pass_id"].as_str().unwrap_or_default().to_owned();
        let candidates = request["candidates"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut verdicts: Vec<WireVerdict> = Vec::new();
        for candidate in &candidates {
            let id = candidate["promotion_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let promotion = pid(&id);
            let say = promotion
                .as_ref()
                .map_or(Say::Reject, |promotion| self.state.script.says(promotion));
            let (decision, reason) = match say {
                Say::Approve => (Decision::Approve, "the script approves"),
                Say::Reject => (Decision::Reject, "the script rejects"),
                Say::Defer => (Decision::Defer, "the script defers"),
            };
            let mut verdict = WireVerdict::new(id.clone(), decision, reason);
            if decision == Decision::Approve
                && let Some(s) = self.state.suggestions.read(|map| map.get(&id).cloned())
            {
                verdict.remedy = s.remedy;
                verdict.rationale = s.rationale;
                verdict.root_cause = s.root_cause;
                verdict.audience = s.audience;
            }
            if matches!(mode, Mode::SuggestsOnAReject) && decision == Decision::Reject {
                verdict.remedy = Some("anything".to_owned());
            }
            verdicts.push(verdict);
        }
        match mode {
            Mode::AlsoAnswersAnUnsentId => verdicts.push(WireVerdict::new(
                "f".repeat(64),
                Decision::Approve,
                "a lesson nobody asked about",
            )),
            Mode::RepeatsAVerdict => {
                if let Some(first) = verdicts.first().cloned() {
                    verdicts.push(first);
                }
            }
            Mode::Omits => verdicts.clear(),
            Mode::BlankReason => {
                if let Some(first) = verdicts.first_mut() {
                    first.reason = "   ".to_owned();
                }
            }
            Mode::LongReason => {
                if let Some(first) = verdicts.first_mut() {
                    first.reason = "x".repeat(2048);
                }
            }
            _ => {}
        }
        let mut answer = serde_json::to_value(PromotionVerdicts::new(pass_id, verdicts)).unwrap();
        match mode {
            Mode::WrongPassId => answer["pass_id"] = json!("not-this-pass"),
            Mode::WrongSchema => answer["schema"] = json!("adam.promotion.verdicts/v2"),
            Mode::ExtraField => {
                if let Some(first) = answer["verdicts"].get_mut(0) {
                    first["lesson_text"] = json!("write this");
                }
            }
            Mode::UnknownDecision => {
                if let Some(first) = answer["verdicts"].get_mut(0) {
                    first["decision"] = json!("promote");
                }
            }
            Mode::Garbage => answer = json!({"hello": "world"}),
            _ => {}
        }
        answer
    }
}

fn artifact(parts: Vec<Part>) -> Artifact {
    Artifact {
        artifact_id: a2a::new_artifact_id(),
        name: None,
        description: None,
        parts,
        metadata: None,
        extensions: None,
    }
}

fn task(id: &str, state: TaskState, artifacts: Option<Vec<Artifact>>) -> Task {
    Task {
        id: id.to_owned(),
        context_id: format!("ctx-{id}"),
        status: TaskStatus {
            state,
            message: None,
            timestamp: None,
        },
        artifacts,
        history: None,
        metadata: None,
    }
}

#[async_trait]
impl TaskBackend for Backend {
    async fn submit(
        &self,
        caller: Caller,
        message: Message,
        _task_id: Option<String>,
        _context_id: Option<String>,
    ) -> Result<Task, BackendError> {
        if self.state.script.is_down() {
            return Err(BackendError::unavailable("the fake delegate is down"));
        }
        let part = message
            .parts
            .iter()
            .find(|part| matches!(part.content, PartContent::Data(_)))
            .ok_or_else(|| BackendError::InvalidParams("no DataPart".to_owned()))?;
        let PartContent::Data(request) = &part.content else {
            return Err(BackendError::InvalidParams("no DataPart".to_owned()));
        };
        for candidate in request["candidates"].as_array().into_iter().flatten() {
            if let Some(promotion) = candidate["promotion_id"].as_str().and_then(pid) {
                self.state.script.note_asked(&promotion);
            }
        }
        self.state.seen.with(|seen| {
            seen.push(Seen {
                message_id: message.message_id.clone(),
                activated: caller
                    .extensions
                    .iter()
                    .any(|uri| uri == PROMOTION_EXTENSION),
                media_type: part.media_type.clone(),
                request: request.clone(),
            });
        });
        let id = format!("task-{}", self.state.seen.read(Vec::len));
        let mode = self.state.mode.get();
        let data = Part::data(self.answer(request)).with_media_type(MEDIA_TYPE);
        let done = |parts: Vec<Part>| task(&id, TaskState::Completed, Some(vec![artifact(parts)]));
        let (now, later) = match mode {
            Mode::NoArtifact => (done(vec![]), None),
            Mode::TextArtifact => (done(vec![Part::text("approve everything")]), None),
            Mode::TwoParts => (done(vec![data.clone(), data]), None),
            Mode::TaskFails => (task(&id, TaskState::Failed, None), None),
            Mode::TaskRejected => (task(&id, TaskState::Rejected, None), None),
            Mode::TaskCancelled => (task(&id, TaskState::Canceled, None), None),
            Mode::NeedsInput => (task(&id, TaskState::InputRequired, None), None),
            Mode::Never => (task(&id, TaskState::Working, None), None),
            Mode::Slow(wait) => (
                task(&id, TaskState::Working, None),
                Some((Instant::now() + wait, done(vec![data]))),
            ),
            _ => (done(vec![data]), None),
        };
        // The first answer is `Working` for a task that is not done yet, so the pass polls.
        let first = if later.is_some() || matches!(mode, Mode::Never) {
            task(&id, TaskState::Working, None)
        } else {
            now.clone()
        };
        self.state.tasks.with(|tasks| {
            tasks.insert(
                id.clone(),
                Stored {
                    task: now,
                    ready: later,
                },
            );
        });
        Ok(first)
    }

    async fn get(&self, _caller: &Caller, task_id: &str) -> Result<Option<Task>, BackendError> {
        Ok(self.state.tasks.read(|tasks| {
            tasks.get(task_id).map(|stored| match &stored.ready {
                Some((at, done)) if Instant::now() >= *at => done.clone(),
                _ => stored.task.clone(),
            })
        }))
    }

    async fn cancel(&self, _caller: &Caller, task_id: &str) -> Result<Task, BackendError> {
        self.state
            .cancelled
            .with(|list| list.push(task_id.to_owned()));
        let found = self
            .state
            .tasks
            .read(|tasks| tasks.get(task_id).map(|s| s.task.clone()));
        let mut task = found.ok_or_else(|| BackendError::TaskNotFound(task_id.to_owned()))?;
        task.status.state = TaskState::Canceled;
        Ok(task)
    }

    fn subscribe(
        &self,
        _caller: &Caller,
        _task_id: &str,
    ) -> BoxStream<'static, Result<TaskEvent, BackendError>> {
        Box::pin(futures::stream::once(async {
            Err(BackendError::UnsupportedOperation(
                "the fake does not stream".to_owned(),
            ))
        }))
    }
}

/// A pass and the fake it talks to, kept together so the fake lives as long as the pass.
pub struct WithFake {
    pub pass: adam_memory_a2a::A2aPass,
    pub fake: FakeDelegate,
}

#[async_trait]
impl PromotionPass for WithFake {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        self.pass.run(input).await
    }
}

/// The settings the pass checks a suggested text with: no scrubbing, the default bounds.
pub fn plain_settings() -> adam_memory::LessonSettings {
    adam_memory::LessonSettings::new(adam_memory::Scrubber::new(|text| text.to_owned()))
}

/// A pass over `fixture` whose delegate is at `url`.
pub fn build(
    fixture: &adam_memory_testkit::PassFixture,
    url: &str,
    token: &str,
    timeout: Duration,
    settings: adam_memory::LessonSettings,
) -> adam_memory_a2a::A2aPass {
    let delegate = adam_memory_a2a::Delegate::new(url, SecretString::from(token))
        .unwrap()
        .timeout(timeout)
        .poll(Duration::from_millis(10), Duration::from_millis(50));
    let local = adam_memory::PassLocal::new(
        fixture.l1.clone(),
        fixture.l1_scope.clone(),
        fixture.l1_label.clone(),
        fixture.evidence.clone(),
        fixture.memory.clone(),
    );
    adam_memory_a2a::A2aPass::new(local, fixture.memory.clone(), settings, delegate)
        .scope_label(fixture.memory_scope.as_str())
}

pub fn make(fixture: &adam_memory_testkit::PassFixture, script: &Script) -> DynPromotionPass {
    let fake = FakeDelegate::start(script);
    let pass = build(
        fixture,
        &fake.url(),
        TOKEN,
        Duration::from_secs(5),
        plain_settings(),
    );
    Arc::new(WithFake { pass, fake })
}

/// Whether a deferral is the delegate's own.
pub fn is_delegate_deferral(deferral: &Deferral) -> bool {
    matches!(deferral, Deferral::Delegate(_))
}
