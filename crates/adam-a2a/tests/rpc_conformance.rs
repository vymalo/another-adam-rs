//! ADR 0108, slice W1: every A2A call gives the same result over `/rpc` (the generated client) and over the HTTP+JSON
//! binding (the official client), and a refusal is the same refusal.
//!
//! The server is the real router over `InMemoryBackend`, with the bearer check as before: this slice puts the
//! procedures on the router, the signed wire comes in the next one.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;

use a2a::{
    CancelTaskRequest, ListTasksRequest, Message, Part, Role, SendMessageResponse, StreamResponse,
    SubscribeToTaskRequest, Task, TaskState,
};
use adam_a2a::rpc::client::schema::{self, procedures};
use adam_a2a::rpc::convert;
use async_trait::async_trait;
use cratestack::client_rust::{
    AuthorizationRequest, CborCodec, ClientConfig, ClientError, CratestackClient, RequestAuthorizer,
};
use futures::StreamExt;
use serde_json::{Value, json};
use support::{
    OTHER_TOKEN, Setup, TOKEN, TestServer, Webhook, local_push, send, stream_label, task_of,
    wait_for_state,
};

/// Puts the bearer token on every call of the generated client.
struct Bearer(&'static str);

#[async_trait]
impl RequestAuthorizer for Bearer {
    async fn authorize(
        &self,
        _request: &AuthorizationRequest,
    ) -> Result<Vec<(String, String)>, ClientError> {
        Ok(vec![(
            "authorization".to_owned(),
            format!("Bearer {}", self.0),
        )])
    }
}

fn rpc(server: &TestServer, token: &'static str) -> schema::client::Client {
    let base = format!("{}/", server.base()).parse().unwrap();
    let runtime = CratestackClient::new(ClientConfig::new(base), CborCodec)
        .with_request_authorizer(Arc::new(Bearer(token)));
    schema::client::Client::new(runtime)
}

fn stamp() -> Value {
    json!({"sub": "ignored-in-this-slice", "device": "d", "kind": "web"})
}

/// An input of the schema from the SDK's request and what every call carries.
fn input<S: serde::de::DeserializeOwned>(request: &impl serde::Serialize) -> S {
    let call = json!({"caller": stamp(), "thread": "thread-1", "iat": 1_800_000_000});
    convert::input(request, call.as_object().unwrap().clone()).unwrap()
}

/// What a schema result is, as the SDK's type.
fn sdk<R: serde::de::DeserializeOwned>(result: &impl serde::Serialize) -> R {
    convert::to_a2a(result).unwrap()
}

fn task_args<A: serde::de::DeserializeOwned>(request: &impl serde::Serialize) -> A {
    serde_json::from_value(
        json!({ "args": serde_json::to_value(input::<Value>(request)).unwrap() }),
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
    let server = TestServer::start(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let rpc_client = rpc(&server, TOKEN);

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
    let held = task_of(rest.send_message(&send("hold", None)).await.unwrap());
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
    let server = TestServer::start(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let rpc_client = rpc(&server, TOKEN);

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
    let held = task_of(rest.send_message(&send("hold", None)).await.unwrap());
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
    let server = TestServer::start(Setup {
        push: Some(push),
        ..Setup::default()
    })
    .await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let rpc_client = rpc(&server, TOKEN);
    let held = task_of(rest.send_message(&send("hold", None)).await.unwrap());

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
    let call = json!({"caller": stamp(), "thread": "thread-1", "iat": 1_800_000_000, "extensions": [], "config": config});
    serde_json::from_value(json!({ "args": call })).unwrap()
}

#[tokio::test]
async fn the_card_is_the_same_on_both_bindings() {
    let server = TestServer::start(Setup {
        extended: Some(adam_a2a::ExtendedCardConfig::new().with_description("The longer story")),
        ..Setup::default()
    })
    .await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let rpc_client = rpc(&server, TOKEN);
    let request = a2a::GetExtendedAgentCardRequest { tenant: None };
    let args: procedures::get_agent_card::Args = task_args(&request);
    let by_rpc = rpc_client.procedures().get_agent_card(&args).await.unwrap();
    let card: a2a::AgentCard =
        serde_json::from_value(serde_json::to_value(&by_rpc.card).unwrap()).unwrap();
    assert_eq!(card, rest.get_extended_agent_card(&request).await.unwrap());
    assert_eq!(card.description, "The longer story");

    // Without an extended card the agent's card is the public one.
    let plain = TestServer::start(Setup::default()).await;
    let args: procedures::get_agent_card::Args = task_args(&request);
    let by_rpc = rpc(&plain, TOKEN)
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
    let server = TestServer::start(Setup::default()).await;
    let (rest, _) = server.rest_client(Some(TOKEN)).await;
    let (other_rest, _) = server.rest_client(Some(OTHER_TOKEN)).await;
    let rpc_client = rpc(&server, TOKEN);
    let other_rpc = rpc(&server, OTHER_TOKEN);
    let task = task_of(rest.send_message(&send("hello", None)).await.unwrap());

    // A task of another caller is not found, whichever binding asks, and the person is the bearer's.
    let request = support::get(&task.id);
    let args: procedures::get_task::Args = task_args(&request);
    assert_eq!(
        other_rest.get_task(&request).await.unwrap_err().code,
        a2a::error_code::TASK_NOT_FOUND
    );
    let err = other_rpc.procedures().get_task(&args).await.unwrap_err();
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

    // A call with no bearer token never reaches a procedure.
    let anonymous = {
        let base = format!("{}/", server.base()).parse().unwrap();
        schema::client::Client::new(CratestackClient::new(ClientConfig::new(base), CborCodec))
    };
    let args: procedures::get_task::Args = task_args(&request);
    assert!(anonymous.procedures().get_task(&args).await.is_err());
}
