//! ADR 0108, slice W1: every A2A call gives the same result over `/rpc` (the generated client) and over the HTTP+JSON
//! binding (the official client), and a refusal is the same refusal.
//!
//! The server is the real router over `InMemoryBackend`. The HTTP+JSON binding is reached with the bearer token; `/rpc` is
//! reached on the signed wire, by a leaf of kind `orchestrator` that stamps the person the bearer token stands for.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use a2a::{
    CancelTaskRequest, ListTasksRequest, Message, Part, Role, SendMessageResponse, StreamResponse,
    SubscribeToTaskRequest, Task, TaskState,
};
use adam_a2a::IdentityMode;
use adam_a2a::rpc::client::schema::{self, procedures};
use adam_a2a::rpc::convert;
use futures::StreamExt;
use serde_json::{Value, json};
use support::signed::{Idp, now, signing_client};
use support::{
    OTHER_TOKEN, Setup, TOKEN, TestServer, Webhook, local_push, send, stream_label, task_of,
    wait_for_state,
};

/// A server whose `/rpc` is on the signed wire (stamp mode), and the orchestrator's client for it.
async fn started(setup: Setup) -> (TestServer, schema::client::Client) {
    let idp = Idp::new();
    let server = TestServer::start(Setup {
        rpc: Some(idp.policy(IdentityMode::Stamp)),
        ..setup
    })
    .await;
    let holder = idp.leaf("orchestrator", "orchestrator", "chat").await;
    let client = signing_client(&server.base(), holder);
    (server, client)
}

/// A message the in-memory backend holds at `working` until it is released or cancelled (`InMemoryBackend` marker
/// `[hold]`). Without the brackets the text is an ordinary one: the task runs on to `completed` by itself, in
/// three steps of 15 ms, and what a stream or a snapshot of it shows depends on the clock.
const HOLD: &str = "[hold]";

/// The bearer subject of `TOKEN` and `OTHER_TOKEN`: the REST client's person, which the orchestrator stamps for `/rpc`.
const PERSON: &str = "token-0";
const OTHER_PERSON: &str = "token-1";

/// An input of the schema from the SDK's request and what every call carries, for the person `sub`.
fn input_as<S: serde::de::DeserializeOwned>(request: &impl serde::Serialize, sub: &str) -> S {
    let call = json!({
        "caller": {"sub": sub, "device": "d", "kind": "web"},
        "thread": "thread-1",
        "iat": now(),
    });
    convert::input(request, call.as_object().unwrap().clone()).unwrap()
}

/// What a schema result is, as the SDK's type.
fn sdk<R: serde::de::DeserializeOwned>(result: &impl serde::Serialize) -> R {
    convert::to_a2a(result).unwrap()
}

fn task_args<A: serde::de::DeserializeOwned>(request: &impl serde::Serialize) -> A {
    task_args_as(request, PERSON)
}

fn task_args_as<A: serde::de::DeserializeOwned>(request: &impl serde::Serialize, sub: &str) -> A {
    serde_json::from_value(
        json!({ "args": serde_json::to_value(input_as::<Value>(request, sub)).unwrap() }),
    )
    .unwrap()
}

/// A task with the members that differ between two tasks (ids, times) taken out.
fn shape(task: &Task) -> Value {
    let mut value = serde_json::to_value(task).unwrap();
    value["id"] = json!("-");
    value["contextId"] = json!("-");
    if let Some(ts) = value["status"].as_object_mut() {
        ts.remove("timestamp");
    }
    for message in value["history"].as_array_mut().into_iter().flatten() {
        message["messageId"] = json!("-");
    }
    value
}

async fn rpc_send(client: &schema::client::Client, text: &str, context: Option<&str>) -> Task {
    let request = send(text, context);
    let args: procedures::send_message::Args = task_args(&request);
    let result = client.procedures().send_message(&args).await.unwrap();
    match sdk::<SendMessageResponse>(&result) {
        SendMessageResponse::Task(task) => task,
        other => panic!("expected a task, got {other:?}"),
    }
}

#[tokio::test]
async fn send_get_list_and_cancel_give_the_same_result_on_both_bindings() {
    let (server, rpc_client) = started(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;

    // SendMessage: the same message, one task each; the tasks are the same but for their ids.
    let by_rest = task_of(rest.send_message(&send("hello", None)).await.unwrap());
    let by_rpc = rpc_send(&rpc_client, "hello", None).await;
    assert_eq!(shape(&by_rest), shape(&by_rpc));

    // GetTask: one task, read both ways, equal.
    let done = wait_for_state(&rest, &by_rest.id, TaskState::Completed).await;
    let request = a2a::GetTaskRequest {
        id: by_rest.id.clone(),
        history_length: None,
        tenant: None,
    };
    let args: procedures::get_task::Args = task_args(&request);
    let got: Task = sdk(&rpc_client.procedures().get_task(&args).await.unwrap());
    assert_eq!(got, done);

    // The history is trimmed the same way.
    let request = a2a::GetTaskRequest {
        history_length: Some(0),
        ..request
    };
    let args: procedures::get_task::Args = task_args(&request);
    let trimmed: Task = sdk(&rpc_client.procedures().get_task(&args).await.unwrap());
    assert_eq!(trimmed, rest.get_task(&request).await.unwrap());

    // ListTasks: the same page.
    wait_for_state(&rest, &by_rpc.id, TaskState::Completed).await;
    let request = ListTasksRequest {
        context_id: None,
        status: None,
        page_size: Some(1),
        page_token: None,
        history_length: None,
        status_timestamp_after: None,
        include_artifacts: Some(true),
        tenant: None,
    };
    let args: procedures::list_tasks::Args = task_args(&request);
    let listed = rpc_client.procedures().list_tasks(&args).await.unwrap();
    let listed: a2a::ListTasksResponse = sdk(&listed);
    assert_eq!(listed, rest.list_tasks(&request).await.unwrap());
    assert_eq!(listed.tasks.len(), 1);
    assert!(!listed.next_page_token.is_empty());

    // CancelTask: a task that is held is cancelled, and the answer is the task as the other binding reads it.
    let held = task_of(rest.send_message(&send(HOLD, None)).await.unwrap());
    let request = CancelTaskRequest {
        id: held.id.clone(),
        metadata: None,
        tenant: None,
    };
    let args: procedures::cancel_task::Args = task_args(&request);
    let cancelled: Task = sdk(&rpc_client.procedures().cancel_task(&args).await.unwrap());
    assert_eq!(cancelled.status.state, TaskState::Canceled);
    assert_eq!(
        cancelled,
        rest.get_task(&support::get(&held.id)).await.unwrap()
    );
}

#[tokio::test]
async fn the_streams_give_the_same_events_on_both_bindings() {
    let (server, rpc_client) = started(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;

    // SendStreamingMessage.
    let request = send("stream me", None);
    let mut events = rest.send_streaming_message(&request).await.unwrap();
    let mut by_rest = Vec::new();
    while let Some(event) = events.next().await {
        by_rest.push(stream_label(&event.unwrap()));
    }
    let args: procedures::send_streaming_message::Args = task_args(&request);
    let mut stream = rpc_client
        .procedures()
        .send_streaming_message(&args)
        .await
        .unwrap();
    let mut by_rpc = Vec::new();
    while let Some(event) = stream.recv().await {
        let event: StreamResponse = sdk(&event.unwrap());
        by_rpc.push(stream_label(&event));
    }
    assert!(by_rest.len() >= 3, "{by_rest:?}");
    assert_eq!(by_rest, by_rpc);
    assert_eq!(by_rpc.first().map(String::as_str), Some("task:Submitted"));

    // SubscribeToTask on a task that is held: the first event is the snapshot, the same in both.
    let held = task_of(rest.send_message(&send(HOLD, None)).await.unwrap());
    wait_for_state(&rest, &held.id, TaskState::Working).await;
    let request = SubscribeToTaskRequest {
        id: held.id.clone(),
        tenant: None,
    };
    let mut events = rest.subscribe_to_task(&request).await.unwrap();
    let first_by_rest = events.next().await.unwrap().unwrap();
    drop(events);
    let args: procedures::subscribe_to_task::Args = task_args(&request);
    let mut stream = rpc_client
        .procedures()
        .subscribe_to_task(&args)
        .await
        .unwrap();
    let first_by_rpc: StreamResponse = sdk(&stream.recv().await.unwrap().unwrap());
    assert_eq!(first_by_rpc, first_by_rest);
    // A2A 1.0 section 3.1.6: the first event is the task as it is at the time of subscription. The task is held, so
    // that is `working` with no artifact, at whatever time each binding subscribes.
    let StreamResponse::Task(snapshot) = &first_by_rest else {
        panic!("the first event is not a task: {first_by_rest:?}");
    };
    assert_eq!(snapshot.status.state, TaskState::Working);
    assert_eq!(snapshot.artifacts, None);
    // The task is the caller's to stop.
    rest.cancel_task(&CancelTaskRequest {
        id: held.id,
        metadata: None,
        tenant: None,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_push_configs_give_the_same_result_on_both_bindings() {
    let hook = Webhook::start().await;
    let (push, _store) = local_push(&[&hook]);
    let (server, rpc_client) = started(Setup {
        push: Some(push),
        ..Setup::default()
    })
    .await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let held = task_of(rest.send_message(&send(HOLD, None)).await.unwrap());

    let config = |id: &str| a2a::TaskPushNotificationConfig {
        url: hook.url(),
        id: Some(id.to_owned()),
        task_id: held.id.clone(),
        token: Some("secret".to_owned()),
        authentication: Some(a2a::AuthenticationInfo {
            scheme: "Bearer".to_owned(),
            credentials: Some("c".to_owned()),
        }),
        tenant: None,
    };
    // Create by REST, create by rpc: what comes back is the config without its secrets, the same.
    let by_rest = rest.create_push_config(&config("one")).await.unwrap();
    let args: procedures::create_push_config::Args = task_args_of(&held.id, &config("two"));
    let by_rpc: a2a::TaskPushNotificationConfig = sdk(&rpc_client
        .procedures()
        .create_push_config(&args)
        .await
        .unwrap());
    assert_eq!((by_rest.token, by_rpc.token), (None, None));
    assert_eq!(by_rpc.id.as_deref(), Some("two"));

    // Get, list, delete.
    let request = a2a::GetTaskPushNotificationConfigRequest {
        task_id: held.id.clone(),
        id: "one".to_owned(),
        tenant: None,
    };
    let args: procedures::get_push_config::Args = task_args(&request);
    let got: a2a::TaskPushNotificationConfig = sdk(&rpc_client
        .procedures()
        .get_push_config(&args)
        .await
        .unwrap());
    assert_eq!(got, rest.get_push_config(&request).await.unwrap());

    let request = a2a::ListTaskPushNotificationConfigsRequest {
        task_id: held.id.clone(),
        page_size: None,
        page_token: None,
        tenant: None,
    };
    let args: procedures::list_push_configs::Args = task_args(&request);
    let listed: a2a::ListTaskPushNotificationConfigsResponse = sdk(&rpc_client
        .procedures()
        .list_push_configs(&args)
        .await
        .unwrap());
    assert_eq!(listed, rest.list_push_configs(&request).await.unwrap());
    assert_eq!(listed.configs.len(), 2);

    let request = a2a::DeleteTaskPushNotificationConfigRequest {
        task_id: held.id.clone(),
        id: "two".to_owned(),
        tenant: None,
    };
    let args: procedures::delete_push_config::Args = task_args(&request);
    assert!(
        rpc_client
            .procedures()
            .delete_push_config(&args)
            .await
            .unwrap()
            .deleted
    );
    let after = rest
        .list_push_configs(&a2a::ListTaskPushNotificationConfigsRequest {
            task_id: held.id,
            page_size: None,
            page_token: None,
            tenant: None,
        })
        .await
        .unwrap();
    assert_eq!(after.configs.len(), 1);
}

/// The input of `createPushConfig` for a config (the config carries its own task id).
fn task_args_of<A: serde::de::DeserializeOwned>(
    _task: &str,
    config: &a2a::TaskPushNotificationConfig,
) -> A {
    let call = json!({"caller": {"sub": PERSON, "device": "d", "kind": "web"}, "thread": "thread-1", "iat": now(), "extensions": [], "config": config});
    serde_json::from_value(json!({ "args": call })).unwrap()
}

#[tokio::test]
async fn the_card_is_the_same_on_both_bindings() {
    let (server, rpc_client) = started(Setup {
        extended: Some(adam_a2a::ExtendedCardConfig::new().with_description("The longer story")),
        ..Setup::default()
    })
    .await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let request = a2a::GetExtendedAgentCardRequest { tenant: None };
    let args: procedures::get_agent_card::Args = task_args(&request);
    let by_rpc = rpc_client.procedures().get_agent_card(&args).await.unwrap();
    let card: a2a::AgentCard =
        serde_json::from_value(serde_json::to_value(&by_rpc.card).unwrap()).unwrap();
    assert_eq!(card, rest.get_extended_agent_card(&request).await.unwrap());
    assert_eq!(card.description, "The longer story");

    // Without an extended card the agent's card is the public one.
    let (_plain, plain_client) = started(Setup::default()).await;
    let args: procedures::get_agent_card::Args = task_args(&request);
    let by_rpc = plain_client
        .procedures()
        .get_agent_card(&args)
        .await
        .unwrap();
    let card: a2a::AgentCard =
        serde_json::from_value(serde_json::to_value(&by_rpc.card).unwrap()).unwrap();
    assert_eq!(card.description, "Echoes messages");
}

#[tokio::test]
async fn a_refusal_is_the_same_refusal_on_both_bindings() {
    let (server, rpc_client) = started(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let (other_rest, _) = server.rest_client(Some(OTHER_TOKEN)).await;
    let task = task_of(rest.send_message(&send("hello", None)).await.unwrap());

    // A task of another caller is not found, whichever binding asks, and the person is the bearer's.
    let request = support::get(&task.id);
    let args: procedures::get_task::Args = task_args(&request);
    let other_args: procedures::get_task::Args = task_args_as(&request, OTHER_PERSON);
    assert_eq!(
        other_rest.get_task(&request).await.unwrap_err().code,
        a2a::error_code::TASK_NOT_FOUND
    );
    let err = rpc_client
        .procedures()
        .get_task(&other_args)
        .await
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("not found")
            || format!("{err:?}").to_lowercase().contains("notfound"),
        "{err:?}"
    );
    assert!(rpc_client.procedures().get_task(&args).await.is_ok());

    // A task that does not exist.
    let args: procedures::get_task::Args = task_args(&support::get("nope"));
    assert!(rpc_client.procedures().get_task(&args).await.is_err());

    // A message with no part, and a message that is not from the user, are refused by the handler, on both.
    let mut empty = send("x", None);
    empty.message = Message::new(Role::User, vec![]);
    assert_eq!(
        rest.send_message(&empty).await.unwrap_err().code,
        a2a::error_code::INVALID_PARAMS
    );
    let args: procedures::send_message::Args = task_args(&empty);
    assert!(rpc_client.procedures().send_message(&args).await.is_err());
    let mut agent = send("x", None);
    agent.message = Message::new(Role::Agent, vec![Part::text("x")]);
    let args: procedures::send_message::Args = task_args(&agent);
    assert!(rpc_client.procedures().send_message(&args).await.is_err());
}
