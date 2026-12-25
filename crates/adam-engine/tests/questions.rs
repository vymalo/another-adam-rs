//! `questions/v1` in the embedded engine, typed: a run the `questions` tool parks shows its set
//! ([`RunInfo::questions`], [`EngineEvent::QuestionsAsked`]), and the host answers it with
//! [`Engine::answer_questions`], with no A2A part in its code.
//!
//! The proofs: the set reads back as the tool wrote it; a good answer resumes the run and the model
//! reads the summary; a broken one is refused with its closed code before anything is delivered and
//! the run keeps waiting; Not now resumes it; and the typed answer leaves the same journal as the
//! data part the A2A answer is. Every wait is bounded, so a hang fails.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::{DynStore, JournalEntry, MemoryStore, RunId};
use adam_engine::adam_error::{Classify, ErrorClass};
use adam_engine::adam_model::{DynModel, MockModel, ToolCall};
use adam_engine::adam_questions::{ANSWER_MEDIA_TYPE, Answer, AnswerCode, Answers, QuestionSet};
use adam_engine::{Engine, EngineError, EngineEvent, RunInfo, RunState, Say, SayPart};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(20);

const CHAT: &str = "---\nname: chat\ndescription: Talks with the person.\n---\nYou chat.\n";

fn agent() -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent")).unwrap();
    std::fs::write(dir.path().join("agent/instructions.md"), CHAT).unwrap();
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

/// A set of two questions: which database (required), and a note (optional).
fn ask() -> ToolCall {
    ToolCall {
        id: "q1".into(),
        name: "questions".into(),
        arguments: json!({
            "title": "Before I start",
            "questions": [
                {"id": "db", "kind": "single", "prompt": "Which database?",
                 "options": [{"id": "pg", "label": "Postgres"}, {"id": "sqlite", "label": "SQLite"}]},
                {"id": "why", "kind": "text", "prompt": "Anything else?", "required": false}
            ]
        }),
        ..Default::default()
    }
}

const ASK_ID: &str = "ask-q1";

struct Rig {
    store: DynStore,
    mock: Arc<MockModel>,
    engine: Engine,
}

impl Rig {
    /// An engine whose model asks the set, then says `then` once it has the answer.
    async fn new(then: &str) -> Self {
        let store: DynStore = Arc::new(MemoryStore::new());
        let mock = Arc::new(MockModel::new());
        mock.push_tool_calls(vec![ask()]).push_text(then);
        let model: DynModel = mock.clone();
        let engine = Engine::builder(store.clone(), agent(), model, "m")
            .start()
            .await
            .expect("the agent starts");
        Self {
            store,
            mock,
            engine,
        }
    }

    /// A run parked on the set.
    async fn parked(&self) -> RunInfo {
        let turn = self
            .engine
            .send(None, Say::new("set up the project"))
            .await
            .unwrap();
        self.wait(turn.run, RunState::Waiting).await
    }

    async fn wait(&self, run: RunId, state: RunState) -> RunInfo {
        timeout(WAIT, async {
            loop {
                let info = self.engine.get(run).await.unwrap().expect("the run exists");
                if info.state == state {
                    return info;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("run {run} never reached {state:?}"))
    }

    /// The run's journal as (step, ok, payload), without the ids a model call derives from the
    /// run's own id (`call`, `stream`), which differ between two runs.
    async fn journal(&self, run: RunId) -> Vec<(String, bool, Value)> {
        let entries: Vec<JournalEntry> = self.store.journal_list(run).await.unwrap();
        entries
            .into_iter()
            .map(|e| {
                let mut payload = e.payload;
                if let Some(object) = payload.as_object_mut() {
                    object.remove("call");
                    object.remove("stream");
                }
                (e.name, e.ok, payload)
            })
            .collect()
    }

    async fn stop(self) {
        timeout(WAIT, self.engine.shutdown())
            .await
            .expect("the worker stops in time")
            .expect("the worker ends cleanly");
    }
}

fn postgres() -> Answers {
    Answers {
        ask_id: ASK_ID.into(),
        answers: vec![Answer {
            id: "db".into(),
            choices: Some(vec!["pg".into()]),
            ..Answer::default()
        }],
        ..Answers::default()
    }
}

/// The paused run carries the set the tool wrote, typed, beside the text of the question; `get`,
/// `list` and the event stream all say it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_run_shows_its_set_typed() {
    let rig = Rig::new("done").await;
    let waiting = rig.parked().await;

    let set: &QuestionSet = waiting.questions.as_ref().expect("the run's set");
    assert_eq!(set.ask_id, ASK_ID);
    assert_eq!(set.title.as_deref(), Some("Before I start"));
    assert_eq!(set.questions.len(), 2);
    assert_eq!(set.questions[0].id, "db");
    assert!(
        waiting
            .question
            .as_deref()
            .is_some_and(|q| q.contains("Which database?")),
        "the text is still there: {:?}",
        waiting.question
    );
    // The same set, read again from the store.
    let again = rig.engine.get(waiting.run).await.unwrap().unwrap();
    assert_eq!(again.questions, waiting.questions);

    // A stream opened on the waiting run starts with it.
    let mut events = rig.engine.events(waiting.run).await.unwrap();
    let first = timeout(WAIT, events.next())
        .await
        .expect("an event")
        .expect("the stream is open")
        .unwrap();
    assert_eq!(first, EngineEvent::QuestionsAsked(set.clone()));

    // A run that works, and a run that is done, carry no set.
    rig.engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap();
    let done = rig.wait(waiting.run, RunState::Done).await;
    assert_eq!(done.questions, None);
    rig.stop().await;
}

/// The set of a helper the run waits for is shown on the run, typed, and the host answers it there:
/// a broken answer is refused before it is sent, and a good one is the helper's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_set_of_a_waited_helper_is_answered_on_the_run() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent/subagents")).unwrap();
    std::fs::write(dir.path().join("agent/instructions.md"), CHAT).unwrap();
    std::fs::write(
        dir.path().join("agent/subagents/planner.md"),
        "---\ndescription: Plans the work.\ntools: [questions]\n---\nYou plan.\n",
    )
    .unwrap();
    let def = AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0);
    let store: DynStore = Arc::new(MemoryStore::new());
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![ToolCall {
        id: "s1".into(),
        name: "subagent_start".into(),
        arguments: json!({"agent": "planner", "description": "plan it", "prompt": "Plan.",
                          "wait": true}),
        ..Default::default()
    }])
    .push_tool_calls(vec![ask()])
    .push_text("planned on Postgres")
    .push_text("done");
    let model: DynModel = mock.clone();
    let engine = Engine::builder(store.clone(), def, model, "m")
        .start()
        .await
        .expect("the agent starts");
    let rig = Rig {
        store,
        mock,
        engine,
    };
    let waiting = rig.parked().await;
    let set = waiting.questions.as_ref().expect("the helper's set");
    assert_eq!(set.ask_id, ASK_ID);
    let question = waiting.question.as_deref().unwrap_or_default();
    assert!(question.contains("Which database?"), "{question}");

    let mut broken = postgres();
    broken.answers[0].choices = Some(vec!["oracle".into()]);
    let refused = rig
        .engine
        .answer_questions(waiting.run, ASK_ID, broken)
        .await;
    assert!(
        matches!(refused, Err(EngineError::Questions(_))),
        "{refused:?}"
    );

    rig.engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap();
    rig.wait(waiting.run, RunState::Done).await;
    let requests = rig.mock.requests();
    let helper = format!("{:?}", requests[2].messages);
    assert!(helper.contains("Postgres"), "the helper reads it: {helper}");
    let parent = format!("{:?}", requests[3].messages);
    assert!(parent.contains("planned on Postgres"), "{parent}");
    rig.stop().await;
}

/// A stream opened before the run parks says the set once, as it is stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_stream_says_the_set_when_the_run_parks() {
    let rig = Rig::new("done").await;
    let turn = rig.engine.send(None, Say::new("go")).await.unwrap();
    let mut events = rig.engine.events(turn.run).await.unwrap();
    let asked = timeout(WAIT, async {
        while let Some(event) = events.next().await {
            if let EngineEvent::QuestionsAsked(set) = event.unwrap() {
                return set;
            }
        }
        panic!("the stream ended without the set");
    })
    .await
    .expect("the set is said");
    assert_eq!(asked.ask_id, ASK_ID);
    rig.stop().await;
}

/// A good answer resumes the run, and the model reads what the tool's summary says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_valid_answer_resumes_the_run() {
    let rig = Rig::new("Going with Postgres.").await;
    let waiting = rig.parked().await;

    let answered = rig
        .engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap();
    assert_eq!(answered.run, waiting.run);

    let done = rig.wait(waiting.run, RunState::Done).await;
    assert_eq!(done.output.as_deref(), Some("Going with Postgres."));
    let requests = rig.mock.requests();
    assert_eq!(requests.len(), 2);
    let result = requests[1].messages.last().unwrap().text();
    assert!(result.contains("Postgres"), "the tool's result: {result}");

    // The run has ended: a second answer is refused as one to a finished run.
    let late = rig
        .engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap_err();
    assert!(matches!(late, EngineError::Finished { .. }), "{late:?}");
    rig.stop().await;
}

/// An answer that breaks a rule is refused with its closed code and delivers nothing: the run keeps
/// waiting for the same set, and a good answer then resumes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_answer_names_its_code_and_the_run_keeps_waiting() {
    let rig = Rig::new("ok").await;
    let waiting = rig.parked().await;

    let refuse = |answers: Answers, ask_id: &'static str| {
        let engine = rig.engine.clone();
        let run = waiting.run;
        async move {
            engine
                .answer_questions(run, ask_id, answers)
                .await
                .unwrap_err()
        }
    };

    // An option the question does not offer.
    let mut wrong = postgres();
    wrong.answers[0].choices = Some(vec!["oracle".into()]);
    let refused = refuse(wrong, ASK_ID).await;
    assert_eq!(refused.answer_code(), Some(AnswerCode::NotOffered));
    assert_eq!(refused.class(), ErrorClass::Invalid, "{refused}");

    // A required question left out.
    let mut missing = postgres();
    missing.answers.clear();
    let refused = refuse(missing, ASK_ID).await;
    assert_eq!(refused.answer_code(), Some(AnswerCode::MissingRequired));

    // Another set, and an answer that names another set than the argument does.
    let refused = refuse(postgres(), "ask-other").await;
    assert_eq!(refused.answer_code(), Some(AnswerCode::NotPending));
    assert_eq!(refused.class(), ErrorClass::Rejected, "{refused}");
    let mut stray = postgres();
    stray.ask_id = "ask-other".into();
    let refused = refuse(stray, ASK_ID).await;
    assert_eq!(refused.answer_code(), Some(AnswerCode::NotPending));

    // Nothing reached the run: it waits on the same set, and the model was not asked again.
    let still = rig.engine.get(waiting.run).await.unwrap().unwrap();
    assert_eq!(still.state, RunState::Waiting);
    assert_eq!(still.questions, waiting.questions);
    assert_eq!(rig.mock.requests().len(), 1);

    rig.engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap();
    rig.wait(waiting.run, RunState::Done).await;
    rig.stop().await;
}

/// An answer to a run that waits on a plain question or on no one is refused with the run's state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_that_waits_on_no_set_takes_no_typed_answer() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![ToolCall {
        id: "p1".into(),
        name: "questions".into(),
        arguments: json!({"questions": [{"kind": "text", "prompt": "Which colour?"}]}),
        ..Default::default()
    }])
    .push_text("blue");
    let model: DynModel = mock.clone();
    let engine = Engine::builder(store, agent(), model, "m")
        .start()
        .await
        .unwrap();
    let turn = engine.send(None, Say::new("pick")).await.unwrap();
    // A single text question is still a set: it carries one.
    let waiting = timeout(WAIT, async {
        loop {
            let info = engine.get(turn.run).await.unwrap().unwrap();
            if info.state == RunState::Waiting {
                return info;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(waiting.questions.is_some());
    let unknown = engine
        .answer_questions(RunId::new(), ASK_ID, postgres())
        .await
        .unwrap_err();
    assert_eq!(unknown.class(), ErrorClass::NotFound, "{unknown}");
    engine.cancel(turn.run).await.unwrap();
    let ended = engine
        .answer_questions(turn.run, "ask-p1", postgres())
        .await
        .unwrap_err();
    assert_eq!(ended.class(), ErrorClass::Rejected, "{ended}");
    engine.shutdown().await.unwrap();
}

/// Not now resumes the run as the A2A answer's `skipped` does: no answers, and the model is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn not_now_resumes_the_run() {
    let rig = Rig::new("Carrying on without.").await;
    let waiting = rig.parked().await;

    let skipped = Answers {
        ask_id: ASK_ID.into(),
        skipped: Some(true),
        ..Answers::default()
    };
    rig.engine
        .answer_questions(waiting.run, ASK_ID, skipped)
        .await
        .unwrap();
    let done = rig.wait(waiting.run, RunState::Done).await;
    assert_eq!(done.output.as_deref(), Some("Carrying on without."));
    let result = rig.mock.requests()[1].messages.last().unwrap().text();
    assert!(!result.contains("Postgres"), "{result}");
    assert!(!result.is_empty(), "the model is told something");
    rig.stop().await;
}

/// The typed answer and the A2A answer (the data part of `questions-answer+json` that
/// [`Engine::answer`] carries as the server would) leave the same journal and reach the model as the
/// same tool result: one code path.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_typed_answer_and_the_a2a_answer_leave_the_same_journal() {
    let typed = Rig::new("Going with Postgres.").await;
    let waiting = typed.parked().await;
    typed
        .engine
        .answer_questions(waiting.run, ASK_ID, postgres())
        .await
        .unwrap();
    typed.wait(waiting.run, RunState::Done).await;
    let typed_journal = typed.journal(waiting.run).await;
    let typed_result = typed.mock.requests()[1].messages.last().unwrap().text();

    let a2a = Rig::new("Going with Postgres.").await;
    let waiting = a2a.parked().await;
    let part = SayPart::Data {
        media_type: ANSWER_MEDIA_TYPE.to_owned(),
        value: serde_json::to_value(postgres()).unwrap(),
    };
    a2a.engine
        .answer(waiting.run, Say::new("").with_parts(vec![part]))
        .await
        .unwrap();
    a2a.wait(waiting.run, RunState::Done).await;
    let a2a_journal = a2a.journal(waiting.run).await;
    let a2a_result = a2a.mock.requests()[1].messages.last().unwrap().text();

    let steps: Vec<&str> = typed_journal.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(steps, ["model:0", "tool:q1", "model:1"]);
    assert_eq!(typed_journal, a2a_journal);
    assert_eq!(typed_result, a2a_result);
    typed.stop().await;
    a2a.stop().await;
}
