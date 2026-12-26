//! `schedules/v1` on the A2A backend: a caller creates, lists and deletes schedules of their own; a
//! firing is a task of that caller's (`ListTasks`, `GetTask`); another caller sees and deletes
//! nothing of it; with the extension off the calls are refused. With the person gate on
//! (`identity/v1`, ADR 0072), a call is verified as a message is, and a firing carries the person
//! recorded when the schedule was made.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, Task, TaskState};
use adam_a2a::{
    BackendError, Caller, IDENTITY_EXTENSION, SCHEDULES_EXTENSION, TaskBackend, TaskQuery,
};
use adam_a2a_runtime::{CONTEXT_VERIFIED_PERSON, RuntimeTaskBackend, Schedules};
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::LlmAgent;
use adam_model::{DynModel, MockModel};
use adam_person::testkit::{ManualClock, Minter, StaticKeys, claims};
use adam_person::{PersonGate, PersonMode};
use adam_runtime::{BroadcastSink, Runtime};
use adam_schedule::{OwnedLimits, SchedulerAgent};
use serde_json::{Value, json};
use tokio::sync::oneshot;

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://coder.example.test/.well-known/agent-card.json";
const THR: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const IAT: i64 = 1_800_000_000;
const ADA: &str = "ada-pseudonym";
const BOB: &str = "bob-pseudonym";

fn minter() -> Minter {
    Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()))
}

struct Rig {
    runtime: Runtime,
    backend: RuntimeTaskBackend,
}

impl Rig {
    fn new(on: bool) -> Self {
        Self::with_person(on, None)
    }

    fn with_person(on: bool, mode: Option<PersonMode>) -> Self {
        let name = format!("sched-{}", RunId::new());
        let store: DynStore = Arc::new(MemoryStore::new());
        let mock = Arc::new(MockModel::new());
        mock.push_text("fired and done");
        let model: DynModel = mock.clone();
        let agent = LlmAgent::builder(&name, model, "m").build();
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store)
            .agent(agent)
            .agent(SchedulerAgent::new(&name))
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let mut backend = RuntimeTaskBackend::new(runtime.clone(), events, name.clone())
            .with_poll_interval(Duration::from_millis(10));
        if let Some(mode) = mode {
            backend = backend.with_person_gate(Arc::new(PersonGate::with_clock(
                mode,
                ISS,
                AUD,
                Arc::new(StaticKeys::new(minter().key_set())),
                ManualClock::at(IAT + 10),
            )));
        }
        if on {
            backend = backend.with_schedules(Schedules::new(
                runtime.clone(),
                name,
                OwnedLimits {
                    max_per_caller: 3,
                    min_interval: Duration::from_secs(1),
                    max_prompt_bytes: 1024,
                },
            ));
        }
        Self { runtime, backend }
    }

    fn worker(&self) -> (oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
        let (stop, rx) = oneshot::channel::<()>();
        let rt = self.runtime.clone();
        let handle = tokio::spawn(async move {
            let _ = rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await;
        });
        (stop, handle)
    }

    async fn call(&self, who: &Caller, entry: Value) -> Result<Value, BackendError> {
        self.call_as(who, entry, None).await
    }

    /// A call that carries an assertion for `person` bound to the message, or none; `raw` replaces
    /// the assertion with the text given (a bad one).
    async fn call_as(
        &self,
        who: &Caller,
        entry: Value,
        person: Option<&str>,
    ) -> Result<Value, BackendError> {
        let id = format!("m-{}", RunId::new());
        let token = person.map(|sub| minter().mint(&claims(ISS, AUD, sub, THR, &id, IAT, 300)));
        self.call_token(who, entry, &id, token).await
    }

    async fn call_token(
        &self,
        who: &Caller,
        entry: Value,
        id: &str,
        token: Option<String>,
    ) -> Result<Value, BackendError> {
        let mut m = Message::new(Role::User, vec![Part::text("schedule")]);
        m.message_id = id.to_owned();
        let mut metadata: std::collections::HashMap<String, Value> =
            [(SCHEDULES_EXTENSION.to_owned(), entry)].into();
        if let Some(token) = token {
            metadata.insert(IDENTITY_EXTENSION.to_owned(), json!({ "assertion": token }));
        }
        m.metadata = Some(metadata);
        let task = self.backend.submit(who.clone(), m, None, None).await?;
        assert_eq!(task.status.state, TaskState::Completed);
        let part = &task.artifacts.unwrap()[0].parts[0];
        Ok(serde_json::to_value(part).unwrap()["data"].clone())
    }
}

fn alice() -> Caller {
    Caller::new("token-alice").with_extensions([SCHEDULES_EXTENSION])
}

/// A caller that activated `identity/v1` too: the orchestrator, who speaks for many people under
/// one subject.
fn orchestrator() -> Caller {
    Caller::new("token-orchestrator").with_extensions([SCHEDULES_EXTENSION, IDENTITY_EXTENSION])
}

fn bob() -> Caller {
    Caller::new("token-bob").with_extensions([SCHEDULES_EXTENSION])
}

async fn tasks_of(rig: &Rig, who: &Caller) -> Vec<Task> {
    rig.backend
        .list(who, &TaskQuery::default())
        .await
        .unwrap()
        .tasks
}

#[tokio::test]
async fn create_list_fire_get_and_delete_are_the_callers_own() {
    let rig = Rig::new(true);
    let (stop, handle) = rig.worker();

    let made = rig
        .call(
            &alice(),
            json!({"op": "create", "after": "1s", "prompt": "Say hello."}),
        )
        .await
        .unwrap();
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    assert_eq!(made["schedule"]["after"], "1s");
    let other = rig
        .call(
            &alice(),
            json!({"op": "create", "at": "2999-01-01T00:00", "prompt": "Later."}),
        )
        .await
        .unwrap();
    let later = other["schedule"]["id"].as_str().unwrap().to_owned();

    // Alice lists both, Bob none; Bob cannot delete Alice's.
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 2);
    let bobs = rig.call(&bob(), json!({"op": "list"})).await.unwrap();
    assert!(bobs["schedules"].as_array().unwrap().is_empty());
    let refused = rig
        .call(&bob(), json!({"op": "delete", "id": later}))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, BackendError::InvalidParams(_)),
        "{refused:?}"
    );

    // The `after` fires: an ordinary task of Alice's, which Bob does not see.
    let mut fired = Vec::new();
    for _ in 0..600 {
        fired = tasks_of(&rig, &alice()).await;
        if fired.iter().any(|t| t.status.state == TaskState::Completed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let task = fired
        .iter()
        .find(|t| t.status.state == TaskState::Completed)
        .expect("the schedule fired");
    assert!(
        task.context_id.starts_with("schedule/"),
        "{}",
        task.context_id
    );
    assert!(task.context_id.contains(&id));
    assert!(rig.backend.get(&alice(), &task.id).await.unwrap().is_some());
    assert!(rig.backend.get(&bob(), &task.id).await.unwrap().is_none());
    assert!(tasks_of(&rig, &bob()).await.is_empty());

    // The one-shot is spent and no longer listed; the future one is deleted by its owner.
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 1);
    let gone = rig
        .call(&alice(), json!({"op": "delete", "id": later}))
        .await
        .unwrap();
    assert_eq!(gone["deleted"], later);
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert!(listed["schedules"].as_array().unwrap().is_empty());
    // The task it fired stays.
    assert!(rig.backend.get(&alice(), &task.id).await.unwrap().is_some());

    let _ = stop.send(());
    let _ = handle.await;
}

#[tokio::test]
async fn a_bad_request_is_refused_by_its_class() {
    let rig = Rig::new(true);
    for entry in [
        json!({"op": "create", "prompt": "no timetable"}),
        json!({"op": "create", "cron": "0 9 * * *", "at": "2999-01-01T00:00", "prompt": "two"}),
        json!({"op": "create", "cron": "0 9 * * *", "timezone": "Mars/Base", "prompt": "zone"}),
        json!({"op": "create", "at": "2001-01-01T00:00", "prompt": "past"}),
        json!({"op": "create", "cron": "0 9 * * *", "prompt": "   "}),
        json!({"op": "create", "cron": "0 9 * * *", "prompt": "x".repeat(2000)}),
        json!({"op": "nope"}),
        json!({"op": "delete"}),
        json!({"op": "pause"}),
        json!({"op": "resume", "id": 7}),
    ] {
        let e = rig.call(&alice(), entry.clone()).await.unwrap_err();
        assert!(
            matches!(e, BackendError::InvalidParams(_)),
            "{entry}: {e:?}"
        );
    }
    // The cap.
    for n in 0..3 {
        rig.call(
            &alice(),
            json!({"op": "create", "cron": format!("{n} 9 * * *"), "prompt": "p"}),
        )
        .await
        .unwrap();
    }
    let e = rig
        .call(
            &alice(),
            json!({"op": "create", "cron": "9 9 * * *", "prompt": "p"}),
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BackendError::UnsupportedOperation(_)), "{e:?}");
    // The anonymous caller is every client.
    let anon = Caller::anonymous().with_extensions([SCHEDULES_EXTENSION]);
    assert!(rig.call(&anon, json!({"op": "list"})).await.is_err());
    // A request that did not activate the extension is refused, not read as a message.
    let plain = Caller::new("token-alice");
    assert!(rig.call(&plain, json!({"op": "list"})).await.is_err());
}

#[tokio::test]
async fn with_the_setting_off_the_calls_are_refused() {
    let rig = Rig::new(false);
    let e = rig.call(&alice(), json!({"op": "list"})).await.unwrap_err();
    assert!(matches!(e, BackendError::InvalidParams(_)), "{e:?}");
    assert!(
        tasks_of(&rig, &alice()).await.is_empty(),
        "no run was started"
    );
}

#[tokio::test]
async fn pause_and_resume_answer_by_id_and_a_record_says_paused_only_while_it_is() {
    let rig = Rig::new(true);
    let made = rig.call(&alice(), create()).await.unwrap();
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    assert!(
        made["schedule"].get("paused").is_none(),
        "absent, not false"
    );

    let paused = rig
        .call(&alice(), json!({"op": "pause", "id": id}))
        .await
        .unwrap();
    assert_eq!(paused, json!({"paused": id}));
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert_eq!(listed["schedules"][0]["paused"], true);
    assert!(listed["schedules"][0].get("next").is_none());
    // Idempotent: the same answer again.
    let again = rig
        .call(&alice(), json!({"op": "pause", "id": id}))
        .await
        .unwrap();
    assert_eq!(again, json!({"paused": id}));

    let resumed = rig
        .call(&alice(), json!({"op": "resume", "id": id}))
        .await
        .unwrap();
    assert_eq!(resumed, json!({"resumed": id}));
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert!(listed["schedules"][0].get("paused").is_none());
    assert!(listed["schedules"][0]["next"].is_string());
    let again = rig
        .call(&alice(), json!({"op": "resume", "id": id}))
        .await
        .unwrap();
    assert_eq!(again, json!({"resumed": id}));
}

#[tokio::test]
async fn pause_and_resume_of_an_unknown_or_anothers_id_are_invalid_params() {
    let rig = Rig::new(true);
    let made = rig.call(&alice(), create()).await.unwrap();
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    for (who, op, id) in [
        (alice(), "pause", "no-such-id".to_owned()),
        (alice(), "resume", RunId::new().to_string()),
        (bob(), "pause", id.clone()),
        (bob(), "resume", id.clone()),
    ] {
        let e = rig
            .call(&who, json!({"op": op, "id": id}))
            .await
            .unwrap_err();
        assert!(matches!(e, BackendError::InvalidParams(_)), "{op}: {e:?}");
    }
    // Another caller's attempt changed nothing.
    let listed = rig.call(&alice(), json!({"op": "list"})).await.unwrap();
    assert!(listed["schedules"][0].get("paused").is_none());
    // A deleted schedule is no longer one to pause.
    rig.call(&alice(), json!({"op": "delete", "id": id}))
        .await
        .unwrap();
    let e = rig
        .call(&alice(), json!({"op": "pause", "id": id}))
        .await
        .unwrap_err();
    assert!(matches!(e, BackendError::InvalidParams(_)), "{e:?}");
}

fn refused(error: &BackendError) -> bool {
    matches!(error, BackendError::InvalidParams(m) if m.contains("not verified")
        || m.contains("needs to know who you are"))
}

fn create() -> Value {
    json!({"op": "create", "cron": "0 9 * * *", "prompt": "p"})
}

async fn open_schedules(rig: &Rig) -> usize {
    let listed = rig
        .call_as(&orchestrator(), json!({"op": "list"}), Some(ADA))
        .await;
    // Ada's and the ones made for no person.
    listed.unwrap()["schedules"].as_array().unwrap().len()
}

#[tokio::test]
async fn required_refuses_a_call_with_no_valid_assertion_as_a_message_is_refused() {
    let rig = Rig::with_person(true, Some(PersonMode::Required));
    let made = rig
        .call_as(&orchestrator(), create(), Some(ADA))
        .await
        .unwrap();
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    let ops = [
        create(),
        json!({"op": "list"}),
        json!({"op": "delete", "id": id}),
    ];
    for entry in &ops {
        // No assertion.
        let e = rig
            .call_as(&orchestrator(), entry.clone(), None)
            .await
            .unwrap_err();
        assert!(refused(&e), "{entry}: {e:?}");
        // An assertion of another message, a forged one, and one the request did not activate.
        let other = minter().mint(&claims(ISS, AUD, ADA, THR, "m-other", IAT, 300));
        let e = rig
            .call_token(
                &orchestrator(),
                entry.clone(),
                "m-mine",
                Some(other.clone()),
            )
            .await
            .unwrap_err();
        assert!(refused(&e), "{entry}: {e:?}");
        let e = rig
            .call_token(
                &orchestrator(),
                entry.clone(),
                "m-mine",
                Some("x.y.z".into()),
            )
            .await
            .unwrap_err();
        assert!(refused(&e), "{entry}: {e:?}");
        let not_activated = alice();
        let own = minter().mint(&claims(ISS, AUD, ADA, THR, "m-mine", IAT, 300));
        let e = rig
            .call_token(&not_activated, entry.clone(), "m-mine", Some(own))
            .await
            .unwrap_err();
        assert!(refused(&e), "{entry}: {e:?}");
    }
    // Nothing was created or deleted by the refusals.
    assert_eq!(open_schedules(&rig).await, 1);
    // The refusal is the one a message gets: same error, same sentence.
    let mut message = Message::new(Role::User, vec![Part::text("hi")]);
    message.message_id = "m-plain".into();
    let for_message = rig
        .backend
        .submit(orchestrator(), message, None, None)
        .await
        .unwrap_err();
    let for_call = rig
        .call_as(&orchestrator(), create(), None)
        .await
        .unwrap_err();
    assert_eq!(format!("{for_message:?}"), format!("{for_call:?}"));
    // A valid assertion works for each op.
    let gone = rig
        .call_as(
            &orchestrator(),
            json!({"op": "delete", "id": id}),
            Some(ADA),
        )
        .await
        .unwrap();
    assert_eq!(gone["deleted"], id);
}

#[tokio::test]
async fn optional_verifies_a_present_assertion_and_serves_a_call_with_none() {
    let rig = Rig::with_person(true, Some(PersonMode::Optional));
    let with = rig
        .call_as(&orchestrator(), create(), Some(ADA))
        .await
        .unwrap();
    let without = rig.call_as(&orchestrator(), create(), None).await.unwrap();
    assert!(with["schedule"]["id"].is_string() && without["schedule"]["id"].is_string());
    // A bad assertion is refused even though none would have been served.
    let e = rig
        .call_token(&orchestrator(), create(), "m-mine", Some("x.y.z".into()))
        .await
        .unwrap_err();
    assert!(refused(&e), "{e:?}");
    let wrong = minter().mint(&claims(ISS, AUD, ADA, THR, "m-other", IAT, 300));
    let e = rig
        .call_token(
            &orchestrator(),
            json!({"op": "list"}),
            "m-mine",
            Some(wrong),
        )
        .await
        .unwrap_err();
    assert!(refused(&e), "{e:?}");
    let id = with["schedule"]["id"].as_str().unwrap();
    let gone = rig
        .call_as(&orchestrator(), json!({"op": "delete", "id": id}), None)
        .await
        .unwrap();
    assert_eq!(gone["deleted"], id);
}

#[tokio::test]
async fn off_reads_no_assertion_and_changes_nothing() {
    for rig in [
        Rig::with_person(true, None),
        Rig::with_person(true, Some(PersonMode::Off)),
    ] {
        // A bad assertion is not even looked at.
        let made = rig
            .call_token(&orchestrator(), create(), "m-1", Some("x.y.z".into()))
            .await
            .unwrap();
        let id = made["schedule"]["id"].as_str().unwrap().to_owned();
        let state = rig
            .runtime
            .view(RunId(id.parse().unwrap()))
            .await
            .unwrap()
            .unwrap()
            .state;
        assert!(state["owner"].get("person").is_none(), "{state}");
        rig.call_as(&orchestrator(), json!({"op": "list"}), Some(ADA))
            .await
            .unwrap();
        rig.call(&orchestrator(), json!({"op": "delete", "id": id}))
            .await
            .unwrap();
    }
}

/// The context of the first firing of the caller's, once it is done.
async fn fired_context(rig: &Rig, who: &Caller) -> Value {
    for _ in 0..600 {
        let tasks = tasks_of(rig, who).await;
        if let Some(task) = tasks
            .iter()
            .find(|t| t.status.state == TaskState::Completed)
        {
            let run = RunId(task.id.parse().unwrap());
            return rig.runtime.view(run).await.unwrap().unwrap().state["context"].clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the schedule did not fire");
}

#[tokio::test]
async fn a_fired_run_carries_the_person_recorded_at_schedule_time() {
    let rig = Rig::with_person(true, Some(PersonMode::Required));
    let (stop, handle) = rig.worker();
    rig.call_as(
        &orchestrator(),
        json!({"op": "create", "after": "1s", "prompt": "Say hello."}),
        Some(ADA),
    )
    .await
    .unwrap();
    // The firing makes no assertion: the person is the one verified at the call.
    let context = fired_context(&rig, &orchestrator()).await;
    assert_eq!(context[CONTEXT_VERIFIED_PERSON], json!({"sub": ADA}));
    assert_eq!(context["adam.unattended"], true);
    let _ = stop.send(());
    let _ = handle.await;
}

/// A firing in a project stays the project's, and has no memory: nobody checks then that the person is
/// still in it.
#[tokio::test]
async fn a_fired_run_of_a_project_keeps_the_project_and_no_memory() {
    let rig = Rig::with_person(true, Some(PersonMode::Required));
    let (stop, handle) = rig.worker();
    let mut claims = claims(ISS, AUD, ADA, THR, "m-1", IAT, 300);
    claims.project = Some(adam_person::Project {
        id: "p-1".to_owned(),
        role: adam_person::ProjectRole::Owner,
        memory: Some(adam_person::ProjectMemory::Write),
    });
    let entry = json!({"op": "create", "after": "1s", "prompt": "Say hello."});
    let token = Some(minter().mint(&claims));
    rig.call_token(&orchestrator(), entry, "m-1", token)
        .await
        .unwrap();
    let context = fired_context(&rig, &orchestrator()).await;
    assert_eq!(
        context[CONTEXT_VERIFIED_PERSON],
        json!({"sub": ADA, "project": {"id": "p-1", "role": "owner"}})
    );
    let _ = stop.send(());
    let _ = handle.await;
}

#[tokio::test]
async fn a_fired_run_of_a_call_with_no_person_acts_as_no_person() {
    let rig = Rig::with_person(true, Some(PersonMode::Optional));
    let (stop, handle) = rig.worker();
    rig.call_as(
        &orchestrator(),
        json!({"op": "create", "after": "1s", "prompt": "Say hello."}),
        None,
    )
    .await
    .unwrap();
    let context = fired_context(&rig, &orchestrator()).await;
    assert!(context.get(CONTEXT_VERIFIED_PERSON).is_none(), "{context}");
    let _ = stop.send(());
    let _ = handle.await;
}

#[tokio::test]
async fn a_person_lists_and_deletes_only_their_own_schedules_under_one_caller() {
    let rig = Rig::with_person(true, Some(PersonMode::Required));
    let made = rig
        .call_as(&orchestrator(), create(), Some(ADA))
        .await
        .unwrap();
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    let listed = rig
        .call_as(&orchestrator(), json!({"op": "list"}), Some(BOB))
        .await
        .unwrap();
    assert!(listed["schedules"].as_array().unwrap().is_empty());
    let e = rig
        .call_as(
            &orchestrator(),
            json!({"op": "delete", "id": id}),
            Some(BOB),
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BackendError::InvalidParams(_)), "{e:?}");
    assert_eq!(open_schedules(&rig).await, 1);
}
