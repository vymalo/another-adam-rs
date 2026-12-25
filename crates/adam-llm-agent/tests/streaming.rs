//! The model's words as they are written: a model turn that streams sends them as `TextDelta` events,
//! says which stream they were in `agent_text` and in the output, fails exactly as a call that does
//! not stream, and replays from the journal without calling the model or sending a piece. A real
//! `Runtime` on the in-memory store, a scripted model.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::{DynStore, JournalEntry, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    LlmAgent, LlmAgentBuilder, Preview, ReadArguments, Tool, ToolCtx, ToolError, ToolOutput,
    user_message,
};
use adam_model::{
    ContentPart, DynModel, FinishReason, Message, MockModel, ModelClient, ModelDelta, ModelError,
    ModelRequest, ModelResponse, ToolCall, ToolSpec, Usage,
};
use adam_runtime::{
    AGENT_TEXT_KIND, CollectingSink, MAX_STREAM_ID_BYTES, MAX_TEXT_DELTA_BYTES, RetryPolicy,
    RunEvent, RunView, Runtime, RuntimeBuilder,
};
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde_json::{Value, json};
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// A model whose every call is the next scripted stream (`stream` pops one; `complete` answers with
/// the assembled response of it, which is what a model that does not stream would give).
struct ScriptedStreams {
    script: Cell<VecDeque<Vec<Result<ModelDelta, ModelError>>>>,
    calls: Cell<Vec<bool>>,
}

impl ScriptedStreams {
    fn new(script: Vec<Vec<Result<ModelDelta, ModelError>>>) -> Arc<Self> {
        Arc::new(Self {
            script: Cell::new(script.into()),
            calls: Cell::new(Vec::new()),
        })
    }

    fn pop(&self, streaming: bool) -> Vec<Result<ModelDelta, ModelError>> {
        self.calls.with(|state| state.push(streaming));
        self.script
            .with(|state| state.pop_front().expect("a script"))
    }
}

#[async_trait]
impl ModelClient for ScriptedStreams {
    async fn complete(&self, _: ModelRequest) -> Result<ModelResponse, ModelError> {
        let mut items = self.pop(false);
        // What it would have answered, or why it failed.
        match items.pop().expect("a non-empty script") {
            Ok(ModelDelta::Finished(response)) => Ok(response),
            Err(error) => Err(error),
            Ok(other) => panic!("a script ends with Finished or an error, not {other:?}"),
        }
    }

    async fn stream(
        &self,
        _: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        Ok(stream::iter(self.pop(true)).boxed())
    }
}

fn texts(pieces: &[&str]) -> Vec<Result<ModelDelta, ModelError>> {
    let whole: String = pieces.concat();
    pieces
        .iter()
        .map(|p| Ok(ModelDelta::Text((*p).to_owned())))
        .chain([Ok(ModelDelta::Finished(ModelResponse::text(whole)))])
        .collect()
}

struct Harness {
    store: DynStore,
    sink: CollectingSink,
}

impl Harness {
    fn new() -> Self {
        Self {
            store: Arc::new(MemoryStore::new()),
            sink: CollectingSink::new(),
        }
    }

    fn agent(model: DynModel) -> LlmAgentBuilder {
        LlmAgent::builder("llm", model, "test-model")
    }

    fn runtime(
        &self,
        agent: LlmAgent,
        f: impl FnOnce(RuntimeBuilder) -> RuntimeBuilder,
    ) -> Runtime {
        f(Runtime::builder(self.store.clone())
            .agent(agent)
            .event_sink(self.sink.clone())
            .poll_interval(Duration::from_millis(20))
            .lease_ttl(Duration::from_secs(10)))
        .build()
    }

    /// The events of the run, the runtime's own status events left out.
    fn events(&self, run: RunId) -> Vec<RunEvent> {
        self.sink
            .events_for(run)
            .into_iter()
            .filter(|e| !matches!(e, RunEvent::Status { .. }))
            .collect()
    }

    /// Runs `agent` on one message to the end of the run, whichever it is.
    async fn run(&self, agent: LlmAgent, retry: bool, message: &str) -> (RunId, RunView) {
        let rt = self.runtime(agent, |b| {
            if retry {
                b.retry(
                    RetryPolicy::new(3)
                        .with_backoff(Duration::from_millis(10), Duration::from_millis(10))
                        .with_multiplier(1.0),
                )
            } else {
                b
            }
        });
        let run = rt
            .start("llm", user_message(message), None)
            .await
            .expect("start");
        let (stop, rx) = oneshot::channel::<()>();
        let worker = {
            let rt = rt.clone();
            tokio::spawn(async move {
                rt.run_worker(async {
                    let _ = rx.await;
                })
                .await
            })
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        let view = loop {
            let view = rt.view(run).await.expect("view").expect("the run exists");
            if matches!(view.status, RunStatus::Done | RunStatus::Failed) {
                break view;
            }
            assert!(Instant::now() < deadline, "timed out; last view: {view:#?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        let _ = stop.send(());
        worker.await.expect("worker task").expect("worker result");
        (run, view)
    }
}

/// One piece of streamed text: `(stream, offset, text, last, abandoned)`.
type Piece = (String, u64, String, bool, bool);

fn pieces(events: &[RunEvent]) -> Vec<Piece> {
    events
        .iter()
        .filter_map(|e| match e {
            RunEvent::TextDelta {
                stream,
                offset,
                text,
                last,
                abandoned,
            } => Some((stream.clone(), *offset, text.clone(), *last, *abandoned)),
            _ => None,
        })
        .collect()
}

/// The `agent_text` events: `(text, turn, stream)`.
fn words(events: &[RunEvent]) -> Vec<(String, u64, Option<String>)> {
    events
        .iter()
        .filter_map(|e| match e {
            RunEvent::Custom { kind, payload } if kind == AGENT_TEXT_KIND => Some((
                payload["text"].as_str().expect("text").to_owned(),
                payload["turn"].as_u64().expect("turn"),
                payload
                    .get("stream")
                    .map(|s| s.as_str().expect("a string").to_owned()),
            )),
            _ => None,
        })
        .collect()
}

/// What the pieces of one stream add up to, checking that they follow each other: each begins where
/// the one before ended, in bytes, and only the last says it is.
fn joined(pieces: &[Piece]) -> String {
    let mut text = String::new();
    for (n, (_, offset, piece, last, _)) in pieces.iter().enumerate() {
        assert_eq!(
            *offset,
            text.len() as u64,
            "piece {n} begins where the one before ended"
        );
        assert!(piece.len() <= MAX_TEXT_DELTA_BYTES);
        assert_eq!(
            *last,
            n + 1 == pieces.len(),
            "only the last piece says it is"
        );
        text.push_str(piece);
    }
    text
}

fn well_formed_id(stream: &str, run: RunId, turn: u32) {
    assert!(
        !stream.is_empty() && stream.len() <= MAX_STREAM_ID_BYTES,
        "{stream}"
    );
    assert!(!stream.chars().any(char::is_control), "{stream}");
    let prefix = format!("{run}-m{turn}-");
    let suffix = stream
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("{stream} is {prefix}<hex>"));
    assert_eq!(suffix.len(), 8, "{stream}");
    assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()), "{stream}");
}

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: json!({}),
        ..Default::default()
    }
}

struct Look;

#[async_trait]
impl Tool for Look {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "look".into(),
            description: "look".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("a file"))
    }
}

// ---------------------------------------------------------------------------
// What is sent
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_answer_is_sent_in_pieces_that_add_up_to_it_and_its_stream_is_in_the_output() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![texts(&["Fib", "onacci ", "in ", "Rust."])]);
    let (run, view) = h
        .run(Harness::agent(model.clone()).build(), false, "fibonacci?")
        .await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(model.calls.get(), [true], "one call, a stream");

    let events = h.events(run);
    let sent = pieces(&events);
    assert!(sent.len() >= 2, "more than one piece: {sent:?}");
    assert_eq!(joined(&sent), "Fibonacci in Rust.");
    let stream = sent[0].0.clone();
    assert!(
        sent.iter().all(|p| p.0 == stream && !p.4),
        "one stream, not abandoned"
    );
    well_formed_id(&stream, run, 0);

    // The answer that ends the run is said by the run: its output names the stream. The words of the
    // turn are an event too, with no stream: nothing more is to be said of them.
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": [], "stream": stream}))
    );
    // The pieces came first: a client that read them has the text before it is said whole.
    let position = |f: &dyn Fn(&RunEvent) -> bool| events.iter().position(f).expect("an event");
    assert!(
        position(&|e| matches!(e, RunEvent::TextDelta { last: true, .. }))
            < position(&|e| matches!(e, RunEvent::Custom { .. }))
    );
}

#[tokio::test]
async fn offsets_are_utf8_bytes_and_a_long_answer_is_cut_into_pieces_of_a_bounded_size() {
    let h = Harness::new();
    // One delta of 3000 bytes of two-byte characters (a model that sends all at once), then more.
    let long = "é".repeat(1500);
    let model = ScriptedStreams::new(vec![texts(&[&long, " 🙂 done"])]);
    let (run, view) = h
        .run(Harness::agent(model).build(), false, "write a lot")
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let sent = pieces(&h.events(run));
    assert!(sent.len() >= 4, "{} pieces", sent.len());
    assert_eq!(joined(&sent), format!("{long} 🙂 done"));
    // Every piece is whole characters: `String` guarantees it, and the sum of their lengths is the end.
    let total: usize = sent.iter().map(|p| p.2.len()).sum();
    assert_eq!(total, 3000 + " 🙂 done".len());
}

#[tokio::test]
async fn the_words_before_a_tool_call_are_a_stream_of_their_own_and_the_answer_another() {
    let h = Harness::new();
    let first = ModelResponse {
        message: Message::Assistant {
            extra_content: None,
            content: vec![ContentPart::text("Let me look.")],
            tool_calls: vec![call("c1", "look")],
            reasoning: None,
            provider: None,
        },
        finish: FinishReason::ToolCalls,
        usage: Usage::default(),
        reasoning: None,
    };
    let model = ScriptedStreams::new(vec![
        vec![
            Ok(ModelDelta::Text("Let me ".into())),
            Ok(ModelDelta::Text("look.".into())),
            Ok(ModelDelta::ToolCallStarted {
                id: "c1".into(),
                name: "look".into(),
            }),
            Ok(ModelDelta::Finished(first)),
        ],
        texts(&["It is ", "a file."]),
    ]);
    let (run, view) = h
        .run(
            Harness::agent(model).tool(Look).build(),
            false,
            "what is here?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);

    let events = h.events(run);
    let sent = pieces(&events);
    let of = |n: usize| -> Vec<Piece> {
        sent.iter()
            .filter(|p| p.0.contains(&format!("-m{n}-")))
            .cloned()
            .collect()
    };
    let (before, after) = (of(0), of(1));
    assert_eq!(joined(&before), "Let me look.");
    assert_eq!(joined(&after), "It is a file.");
    assert_eq!(before.len() + after.len(), sent.len());
    let (s0, s1) = (before[0].0.clone(), after[0].0.clone());
    assert_ne!(s0, s1);
    well_formed_id(&s0, run, 0);
    well_formed_id(&s1, run, 1);
    assert_eq!(
        words(&events),
        [
            ("Let me look.".to_owned(), 0, Some(s0)),
            ("It is a file.".to_owned(), 1, None),
        ]
    );
    // The words before the call are said under their stream; the answer that ends the run is the run's
    // stream, in its output.
    assert_eq!(view.output.expect("output")["stream"], s1);
}

#[tokio::test]
async fn a_turn_with_no_words_opens_no_stream() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![
        vec![Ok(ModelDelta::Finished(ModelResponse::tool_calls(vec![
            call("c1", "look"),
        ])))],
        texts(&["Done."]),
    ]);
    let (run, view) = h
        .run(Harness::agent(model).tool(Look).build(), false, "go")
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let events = h.events(run);
    assert!(
        pieces(&events).iter().all(|p| p.0.contains("-m1-")),
        "only turn 1 wrote"
    );
    assert_eq!(words(&events).len(), 1);
}

#[tokio::test]
async fn a_run_that_does_not_stream_says_nothing_of_streams() {
    let h = Harness::new();
    let mock = Arc::new(MockModel::new());
    mock.push_text("Fibonacci in Rust.");
    let (run, view) = h
        .run(
            Harness::agent(mock.clone()).stream_text(false).build(),
            false,
            "fibonacci?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);
    assert!(
        mock.calls().iter().all(|c| !c.streaming),
        "complete, not stream"
    );
    let events = h.events(run);
    assert!(pieces(&events).is_empty());
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": []}))
    );
}

// ---------------------------------------------------------------------------
// When the model fails
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_model_that_fails_in_the_middle_fails_the_run_as_a_call_that_does_not_stream_does() {
    let broken = || {
        vec![vec![
            Ok(ModelDelta::Text("Fib".into())),
            Ok(ModelDelta::Text("onacci".into())),
            Err(ModelError::invalid_request("the provider said no")),
        ]]
    };
    let streamed = Harness::new();
    let (run, view) = streamed
        .run(
            Harness::agent(ScriptedStreams::new(broken())).build(),
            false,
            "fibonacci?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Failed);

    // The same failure, from a model that is not asked to stream.
    let plain = Harness::new();
    let (plain_run, plain_view) = plain
        .run(
            Harness::agent(ScriptedStreams::new(broken()))
                .stream_text(false)
                .build(),
            false,
            "fibonacci?",
        )
        .await;
    assert_eq!(plain_view.status, RunStatus::Failed);
    assert_eq!(view.error, plain_view.error, "the same failure");
    assert_eq!(
        view.error.as_deref(),
        Some("model call failed: invalid request: the provider said no")
    );

    // What was written is on the screen, and the stream ends abandoned; no words are said whole.
    let events = streamed.events(run);
    let sent = pieces(&events);
    assert_eq!(joined(&sent), "Fibonacci");
    let last = sent.last().expect("a piece");
    assert!(last.3 && last.4, "the last piece is abandoned: {last:?}");
    assert!(sent[..sent.len() - 1].iter().all(|p| !p.4));
    assert!(words(&events).is_empty());
    assert!(plain.events(plain_run).is_empty());
}

#[tokio::test]
async fn a_transient_failure_is_retried_as_another_stream_and_the_first_ends_abandoned() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![
        vec![
            Ok(ModelDelta::Text("Fib".into())),
            Err(ModelError::transient("connection reset")),
        ],
        texts(&["Fibonacci ", "in Rust."]),
    ]);
    let (run, view) = h
        .run(Harness::agent(model).build(), true, "fibonacci?")
        .await;
    assert_eq!(view.status, RunStatus::Done);

    let events = h.events(run);
    let sent = pieces(&events);
    let streams: Vec<&str> = {
        let mut ids: Vec<&str> = Vec::new();
        for p in &sent {
            if !ids.contains(&p.0.as_str()) {
                ids.push(&p.0);
            }
        }
        ids
    };
    assert_eq!(streams.len(), 2, "the retry is another stream: {streams:?}");
    let first: Vec<Piece> = sent.iter().filter(|p| p.0 == streams[0]).cloned().collect();
    let second: Vec<Piece> = sent.iter().filter(|p| p.0 == streams[1]).cloned().collect();
    assert_eq!(joined(&second), "Fibonacci in Rust.");
    assert!(
        first.last().expect("a piece").4,
        "the first one is abandoned"
    );
    assert!(second.iter().all(|p| !p.4));
    // Both are of turn 0 (the failed try is abandoned, and the turn runs again), and the answer is the
    // second's.
    well_formed_id(streams[0], run, 0);
    well_formed_id(streams[1], run, 0);
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    assert_eq!(view.output.expect("output")["stream"], streams[1]);
}

// ---------------------------------------------------------------------------
// Replay
// ---------------------------------------------------------------------------

/// The journal of a model step recorded `payload`: the run replays it, calling no model.
async fn replay(payload: Value) -> (Arc<MockModel>, Harness, RunId, RunView) {
    let h = Harness::new();
    let mock = Arc::new(MockModel::new());
    let agent = Harness::agent(mock.clone()).build();
    let rt = h.runtime(agent, |b| b);
    let run = rt
        .start("llm", user_message("hi"), None)
        .await
        .expect("start");
    h.store
        .journal_put(run, JournalEntry::ok(0, "model:0", payload))
        .await
        .expect("seed the journal");
    let (stop, rx) = oneshot::channel::<()>();
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        })
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    let view = loop {
        let view = rt.view(run).await.expect("view").expect("the run exists");
        if view.status == RunStatus::Done || view.status == RunStatus::Failed {
            break view;
        }
        assert!(Instant::now() < deadline, "timed out; last view: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let _ = stop.send(());
    worker.await.expect("worker task").expect("worker result");
    (mock, h, run, view)
}

#[tokio::test]
async fn a_replayed_model_step_calls_no_model_sends_no_piece_and_says_the_same_words() {
    // What a journal written by this version holds: the response, and the stream its words were.
    let recorded = json!({
        "message": {"role": "assistant", "content": [{"type": "text", "text": "Fibonacci in Rust."}]},
        "finish": "stop",
        "usage": {"input_tokens": 3, "output_tokens": 5},
        "stream": "run-m0-a1b2c3d4"
    });
    let (mock, h, run, view) = replay(recorded).await;
    assert_eq!(view.status, RunStatus::Done);
    assert!(mock.requests().is_empty(), "no model call: it was recorded");
    let events = h.events(run);
    assert!(
        pieces(&events).is_empty(),
        "the pieces were not recorded, and are not sent again"
    );
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": [], "stream": "run-m0-a1b2c3d4"}))
    );
}

/// A journal written before words could be streamed holds the bare response, which still reads, as
/// one with no stream.
#[tokio::test]
async fn a_journal_written_before_streaming_is_replayed_with_no_stream() {
    let old = json!({
        "message": {"role": "assistant", "content": [{"type": "text", "text": "Fibonacci in Rust."}]},
        "finish": "stop",
        "usage": {"input_tokens": 3, "output_tokens": 5}
    });
    let (mock, h, run, view) = replay(old).await;
    assert_eq!(view.status, RunStatus::Done);
    assert!(mock.requests().is_empty());
    let events = h.events(run);
    assert!(pieces(&events).is_empty());
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": []}))
    );
}

// ---------------------------------------------------------------------------
// Reasoning
// ---------------------------------------------------------------------------

/// The `ReasoningDelta` events: `(stream, offset, text, last, abandoned)`.
fn thoughts(events: &[RunEvent]) -> Vec<Piece> {
    events
        .iter()
        .filter_map(|e| match e {
            RunEvent::ReasoningDelta {
                stream,
                offset,
                text,
                last,
                abandoned,
            } => Some((stream.clone(), *offset, text.clone(), *last, *abandoned)),
            _ => None,
        })
        .collect()
}

/// A response that reasoned: `reasoning` beside the text, which it is not part of.
fn reasoned(text: &str, reasoning: &str) -> ModelResponse {
    ModelResponse {
        reasoning: Some(reasoning.to_owned()),
        ..ModelResponse::text(text)
    }
}

const THOUGHT: &str = "The user wants Fibonacci, so I should write it in Rust.";

/// Everything a run keeps: its view and its journal, as one string to search.
async fn kept(h: &Harness, run: RunId, view: &RunView) -> String {
    let journal = h.store.journal_list(run).await.expect("journal");
    format!("{} {journal:?}", serde_json::to_string(view).expect("view"))
}

#[tokio::test]
async fn reasoning_is_a_stream_of_its_own_that_ends_before_the_words_and_is_kept_nowhere() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![vec![
        Ok(ModelDelta::Reasoning("The user wants Fibonacci, ".into())),
        Ok(ModelDelta::Reasoning(
            "so I should write it in Rust.".into(),
        )),
        Ok(ModelDelta::Text("Fib".into())),
        Ok(ModelDelta::Text("onacci in Rust.".into())),
        Ok(ModelDelta::Finished(reasoned(
            "Fibonacci in Rust.",
            THOUGHT,
        ))),
    ]]);
    let (run, view) = h
        .run(Harness::agent(model).build(), false, "fibonacci?")
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let events = h.events(run);

    // The reasoning is its own stream, whole and in order, and its id is not the words'.
    let thought = thoughts(&events);
    assert_eq!(joined(&thought), THOUGHT);
    let words_stream = pieces(&events)[0].0.clone();
    assert_ne!(thought[0].0, words_stream);
    assert!(thought.iter().all(|p| p.0 == thought[0].0 && !p.4));
    assert!(
        thought[0].0.starts_with(&format!("{run}-r0-")),
        "{}",
        thought[0].0
    );
    assert!(thought[0].0.len() <= MAX_STREAM_ID_BYTES);

    // It is over before the first word is sent.
    let position = |f: &dyn Fn(&RunEvent) -> bool| events.iter().position(f).expect("an event");
    assert!(
        position(&|e| matches!(e, RunEvent::ReasoningDelta { last: true, .. }))
            < position(&|e| matches!(e, RunEvent::TextDelta { .. }))
    );

    // It is not the answer: not in the words, not in the output, not in the journal, not in the state.
    assert_eq!(joined(&pieces(&events)), "Fibonacci in Rust.");
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": [], "stream": words_stream}))
    );
    assert_eq!(words(&events), [("Fibonacci in Rust.".to_owned(), 0, None)]);
    let everything = kept(&h, run, &view).await;
    assert!(!everything.contains("Fibonacci,"), "{everything}");
    assert!(!everything.contains("reasoning"), "{everything}");
}

#[tokio::test]
async fn a_turn_that_reasons_and_calls_a_tool_ends_its_reasoning_when_the_call_begins() {
    let h = Harness::new();
    let first = ModelResponse {
        reasoning: Some("I need to look first.".into()),
        ..ModelResponse::tool_calls(vec![call("c1", "look")])
    };
    let model = ScriptedStreams::new(vec![
        vec![
            Ok(ModelDelta::Reasoning("I need to look first.".into())),
            Ok(ModelDelta::ToolCallStarted {
                id: "c1".into(),
                name: "look".into(),
            }),
            Ok(ModelDelta::Finished(first)),
        ],
        vec![
            Ok(ModelDelta::Reasoning("A file. Done.".into())),
            Ok(ModelDelta::Text("It is a file.".into())),
            Ok(ModelDelta::Finished(reasoned(
                "It is a file.",
                "A file. Done.",
            ))),
        ],
    ]);
    let (run, view) = h
        .run(
            Harness::agent(model).tool(Look).build(),
            false,
            "what is here?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let events = h.events(run);
    let thought = thoughts(&events);
    let of = |n: u32| -> Vec<Piece> {
        thought
            .iter()
            .filter(|p| p.0.contains(&format!("-r{n}-")))
            .cloned()
            .collect()
    };
    assert_eq!(joined(&of(0)), "I need to look first.");
    assert_eq!(joined(&of(1)), "A file. Done.");
    // The first turn wrote no words, and so opened no stream of words.
    assert!(pieces(&events).iter().all(|p| p.0.contains("-m1-")));
    assert_eq!(view.output.expect("output")["text"], "It is a file.");
}

#[tokio::test]
async fn blank_reasoning_opens_no_stream() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![vec![
        Ok(ModelDelta::Reasoning("\n\n".into())),
        Ok(ModelDelta::Text("Hi.".into())),
        Ok(ModelDelta::Finished(reasoned("Hi.", "\n\n"))),
    ]]);
    let (run, _view) = h.run(Harness::agent(model).build(), false, "hi").await;
    assert!(thoughts(&h.events(run)).is_empty());
}

#[tokio::test]
async fn a_model_that_does_not_stream_still_has_its_reasoning_said_before_the_words() {
    let h = Harness::new();
    let mock = Arc::new(MockModel::new());
    mock.push_response(reasoned("Fibonacci in Rust.", THOUGHT));
    let (run, view) = h
        .run(
            Harness::agent(mock).stream_text(false).build(),
            false,
            "fibonacci?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let events = h.events(run);
    assert_eq!(joined(&thoughts(&events)), THOUGHT);
    assert!(pieces(&events).is_empty(), "the words are not streamed");
    assert_eq!(
        view.output,
        Some(json!({"text": "Fibonacci in Rust.", "artifacts": []}))
    );
    let everything = kept(&h, run, &view).await;
    assert!(!everything.contains("Fibonacci,"), "{everything}");
}

/// The history of a run never holds the reasoning, so no later request carries it: the model is not
/// sent what it thought before (a client that must echo it is the model client's choice).
#[tokio::test]
async fn reasoning_is_never_in_a_later_request() {
    let h = Harness::new();
    let mock = Arc::new(MockModel::new());
    mock.push_response(ModelResponse {
        reasoning: Some("SECRET-THOUGHT-1".into()),
        ..ModelResponse::tool_calls(vec![call("c1", "look")])
    });
    mock.push_response(reasoned("It is a file.", "SECRET-THOUGHT-2"));
    let (_run, view) = h
        .run(
            Harness::agent(mock.clone()).tool(Look).build(),
            false,
            "what is here?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);
    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    let second = serde_json::to_string(&requests[1]).expect("request");
    assert!(!second.contains("SECRET-THOUGHT"), "{second}");
    assert!(
        second.contains("a file"),
        "the tool result is there: {second}"
    );
}

#[tokio::test]
async fn a_failure_after_the_reasoning_began_ends_its_stream_abandoned() {
    let h = Harness::new();
    let model = ScriptedStreams::new(vec![vec![
        Ok(ModelDelta::Reasoning("Let me think".into())),
        Err(ModelError::invalid_request("boom")),
    ]]);
    let (run, view) = h.run(Harness::agent(model).build(), false, "hi").await;
    assert_eq!(view.status, RunStatus::Failed);
    let thought = thoughts(&h.events(run));
    assert_eq!(joined(&thought), "Let me think");
    assert!(thought.last().is_some_and(|p| p.3 && p.4), "{thought:?}");
}

// ---------------------------------------------------------------------------
// What is measured (ANR-1462)
// ---------------------------------------------------------------------------

/// A streamed turn is the **default** turn, and it is measured like one that does not stream: its
/// tokens by direction and its latency, under the alias the call was made to.
///
/// The alias is one only this test uses. The meter provider is process-wide, so a shared alias would
/// also count the runs the other tests of this binary make.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_streamed_turn_records_its_tokens_and_latency_under_its_alias() {
    use opentelemetry_sdk::metrics::periodic_reader_with_async_runtime::PeriodicReader;
    use opentelemetry_sdk::metrics::{InMemoryMetricExporter, SdkMeterProvider, data};

    const ALIAS: &str = "anr-1462-streamed";
    const INPUT: u64 = 120;
    const OUTPUT: u64 = 40;

    let exporter = InMemoryMetricExporter::default();
    let reader =
        PeriodicReader::builder(exporter.clone(), opentelemetry_sdk::runtime::Tokio).build();
    let provider = SdkMeterProvider::builder().with_reader(reader).build();
    opentelemetry::global::set_meter_provider(provider.clone());

    let answer = ModelResponse {
        usage: Usage::new(INPUT, OUTPUT),
        ..ModelResponse::text("Fib.")
    };
    let model = ScriptedStreams::new(vec![vec![
        Ok(ModelDelta::Text("Fib.".into())),
        Ok(ModelDelta::Finished(answer)),
    ]]);
    let h = Harness::new();
    let (_, view) = h
        .run(
            LlmAgent::builder("llm", model.clone(), ALIAS).build(),
            false,
            "fibonacci?",
        )
        .await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(model.calls.get(), [true], "one call, a stream");
    provider.force_flush().expect("flush");

    let mut tokens: Vec<(Vec<(String, String)>, u64)> = Vec::new();
    let mut latencies: Vec<Vec<(String, String)>> = Vec::new();
    for resource in exporter.get_finished_metrics().expect("metrics") {
        for scope in resource.scope_metrics() {
            for metric in scope.metrics() {
                match (metric.name(), metric.data()) {
                    (
                        "adam.llm.tokens",
                        data::AggregatedMetrics::U64(data::MetricData::Sum(sum)),
                    ) => {
                        for point in sum.data_points() {
                            let mut attributes: Vec<(String, String)> = point
                                .attributes()
                                .map(|kv| (kv.key.to_string(), kv.value.as_str().into_owned()))
                                .collect();
                            if attributes
                                .iter()
                                .any(|(key, value)| key == "model" && value == ALIAS)
                            {
                                attributes.sort();
                                tokens.push((attributes, point.value()));
                            }
                        }
                    }
                    (
                        "adam.llm.duration",
                        data::AggregatedMetrics::F64(data::MetricData::Histogram(histogram)),
                    ) => {
                        for point in histogram.data_points() {
                            let mut attributes: Vec<(String, String)> = point
                                .attributes()
                                .map(|kv| (kv.key.to_string(), kv.value.as_str().into_owned()))
                                .collect();
                            if attributes
                                .iter()
                                .any(|(key, value)| key == "model" && value == ALIAS)
                            {
                                attributes.sort();
                                latencies.push(attributes);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    tokens.sort();
    assert_eq!(
        tokens,
        vec![
            (
                vec![
                    ("direction".to_owned(), "input".to_owned()),
                    ("model".to_owned(), ALIAS.to_owned()),
                ],
                INPUT
            ),
            (
                vec![
                    ("direction".to_owned(), "output".to_owned()),
                    ("model".to_owned(), ALIAS.to_owned()),
                ],
                OUTPUT
            ),
        ],
        "the streamed call's tokens, by direction, under its alias"
    );
    assert_eq!(
        latencies,
        vec![vec![("model".to_owned(), ALIAS.to_owned())]],
        "one latency point, labelled by the alias and nothing else"
    );
}

// ---------------------------------------------------------------------------
// Drawings
// ---------------------------------------------------------------------------

/// Draws one message per `;` of its argument text, and refuses a call that says `bad`.
struct Draws;

struct ReadsDraws(usize);

impl ReadArguments for ReadsDraws {
    fn read(&mut self, arguments: &str) -> Vec<Value> {
        let have = arguments.matches(';').count();
        let new = (self.0..have).map(|n| json!({"n": n})).collect();
        self.0 = have;
        new
    }

    fn end(&mut self, arguments: &Value) -> Option<Vec<Value>> {
        (arguments["t"] != "bad;").then(|| vec![json!({"end": true})])
    }
}

#[async_trait]
impl Tool for Draws {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "draws".into(),
            description: "Draws".into(),
            parameters: json!({"type": "object"}),
        }
    }

    async fn call(&self, _: &ToolCtx, _: Value) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("drawn"))
    }

    fn preview(&self, call_id: &str, _: &serde_json::Map<String, Value>) -> Option<Preview> {
        assert_eq!(call_id, "c1");
        Some(Preview::new(ReadsDraws(0)))
    }
}

fn drawn(events: &[RunEvent]) -> Vec<Piece> {
    events
        .iter()
        .filter_map(|e| match e {
            RunEvent::SurfaceDelta {
                stream,
                offset,
                text,
                last,
                abandoned,
            } => Some((stream.clone(), *offset, text.clone(), *last, *abandoned)),
            _ => None,
        })
        .collect()
}

/// A turn that calls `draws` with `text`, whose arguments arrive in two pieces.
async fn draw(
    text: &str,
    end: impl FnOnce(ToolCall) -> Vec<Result<ModelDelta, ModelError>>,
) -> Vec<RunEvent> {
    let h = Harness::new();
    let call = ToolCall::new("c1", "draws", json!({"t": text}));
    let whole = call.arguments.to_string();
    let (first, rest) = whole.split_at(whole.len() - 2);
    let mut script = vec![Ok(ModelDelta::ToolCallStarted {
        id: "c1".into(),
        name: "draws".into(),
    })];
    script.extend([first, rest].map(|text| {
        Ok(ModelDelta::ToolCallArguments {
            id: "c1".into(),
            text: text.to_owned(),
        })
    }));
    script.extend(end(call));
    let model = ScriptedStreams::new(vec![script, texts(&["Done."])]);
    let (run, _) = h
        .run(Harness::agent(model).tool(Draws).build(), false, "draw")
        .await;
    h.events(run)
}

fn finished(call: ToolCall) -> Result<ModelDelta, ModelError> {
    Ok(ModelDelta::Finished(ModelResponse::tool_calls(vec![call])))
}

#[tokio::test]
async fn a_call_is_drawn_while_it_is_written_and_its_stream_ends_before_the_call_runs() {
    let events = draw("ok;", |call| {
        vec![
            Ok(ModelDelta::ToolCallComplete(call.clone())),
            finished(call),
        ]
    })
    .await;
    let drawn = drawn(&events);
    assert_eq!(joined(&drawn), "{\"n\":0}\n{\"end\":true}\n");
    assert!(drawn.iter().all(|p| p.0 == drawn[0].0 && !p.4));
    assert!(drawn.last().unwrap().3);
    let position = |f: &dyn Fn(&RunEvent) -> bool| events.iter().position(f).expect("an event");
    assert!(
        position(&|e| matches!(e, RunEvent::SurfaceDelta { last: true, .. }))
            < position(&|e| matches!(e, RunEvent::Step(_)))
    );
}

#[tokio::test]
async fn a_client_that_only_says_the_end_still_ends_the_drawing() {
    let drawn = drawn(&draw("ok;", |call| vec![finished(call)]).await);
    assert_eq!(joined(&drawn), "{\"n\":0}\n{\"end\":true}\n");
    assert!(drawn.last().unwrap().3 && !drawn.last().unwrap().4);
}

#[tokio::test]
async fn a_drawing_the_tool_refuses_or_the_model_never_finishes_is_given_up() {
    let refused = drawn(&draw("bad;", |call| vec![finished(call)]).await);
    let failed = drawn(&draw("ok;", |_| vec![Err(ModelError::Auth("gone".into()))]).await);
    for drawn in [refused, failed] {
        assert_eq!(joined(&drawn), "{\"n\":0}\n");
        assert!(drawn.last().unwrap().3 && drawn.last().unwrap().4);
    }
}
