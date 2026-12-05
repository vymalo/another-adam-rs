//! `schedules/v1` on the A2A backend: a caller creates, lists and deletes schedules of their own; a
//! firing is a task of that caller's (`ListTasks`, `GetTask`); another caller sees and deletes
//! nothing of it; with the extension off the calls are refused.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, Task, TaskState};
use adam_a2a::{BackendError, Caller, SCHEDULES_EXTENSION, TaskBackend, TaskQuery};
use adam_a2a_runtime::{RuntimeTaskBackend, Schedules};
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::LlmAgent;
use adam_model::{DynModel, MockModel};
use adam_runtime::{BroadcastSink, Runtime};
use adam_schedule::{OwnedLimits, SchedulerAgent};
use serde_json::{Value, json};
use tokio::sync::oneshot;

struct Rig {
    runtime: Runtime,
    backend: RuntimeTaskBackend,
}

impl Rig {
    fn new(on: bool) -> Self {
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
        let mut m = Message::new(Role::User, vec![Part::text("schedule")]);
        m.message_id = format!("m-{}", RunId::new());
        m.metadata = Some([(SCHEDULES_EXTENSION.to_owned(), entry)].into());
        let task = self.backend.submit(who.clone(), m, None, None).await?;
        assert_eq!(task.status.state, TaskState::Completed);
        let part = &task.artifacts.unwrap()[0].parts[0];
        Ok(serde_json::to_value(part).unwrap()["data"].clone())
    }
}

fn alice() -> Caller {
    Caller::new("token-alice").with_extensions([SCHEDULES_EXTENSION])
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
