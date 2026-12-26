//! The compact signed wire to an agent of ours, as an A2A client transport (ADR 0108, decision 5; ADR 0110, W4).
//!
//! [`CompactTransport`] is an [`a2a_client::Transport`] over the generated client of `a2a.cstack` ([`crate::rpc::client`]): each A2A
//! method is the procedure of the same name on `POST <agent>/rpc/procedure.<name>`, signed in process with the caller's own leaf
//! ([`adam_leaf::LeafHolder`]), so a caller that already holds the SDK's client (a remote subagent, the promotion delegate, the
//! orchestrator) swaps its transport and keeps the rest. A call is made for one person: **every input carries `caller` (`sub`, `device`,
//! `kind`), `thread` and `iat` (now), and the person's signed prompt as `envelope` (`user`, `binding`, and the message's `content` and
//! `forwardedProps`) when the call has one**. An agent that calls another agent carries the person's envelope: only the orchestrator's
//! stamp is a user on its own (ADR 0110, decision 3). A transport with no valid leaf sends nothing.
//!
//! The extensions of a call (`ServiceParams`, `A2A-Extensions` on the other wires) are the input's `extensions`. No bearer is sent: the
//! signature is the credential.

use std::borrow::Cow;
use std::sync::Arc;

use crate::extensions::PROMPT_STATEMENT_EXTENSION;
use crate::prompt_statement::PROMPT_PLEDGE_MEMBER;
use crate::rpc::client::schema::{self, procedures};
use crate::rpc::convert;
use crate::signed::{SigningTransport, client};
use a2a::{
    A2AError, AgentCard, CancelTaskRequest, GetExtendedAgentCardRequest,
    GetTaskPushNotificationConfigRequest, GetTaskRequest, ListTaskPushNotificationConfigsRequest,
    ListTaskPushNotificationConfigsResponse, ListTasksRequest, ListTasksResponse,
    SVC_PARAM_EXTENSIONS, SendMessageRequest, SendMessageResponse, StreamResponse,
    SubscribeToTaskRequest, Task, TaskPushNotificationConfig, error_code,
};
use a2a_client::{ServiceParams, Transport};
use adam_leaf::LeafHolder;
use cratestack::client_rust::RpcClientError as ClientError;
use futures::stream::BoxStream;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// The kind a call names when the edge saw none (a message that did not come through it).
const UNKNOWN_KIND: &str = "unknown";

/// Who the call is made for: the `sub`, `device` and `kind` the input's `caller` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// The person's subject.
    pub sub: String,
    /// The device, when known.
    pub device: Option<String>,
    /// The device's kind (`phone`, `desktop`, `web`...), when known.
    pub kind: Option<String>,
}

/// The person's own signed prompt as the input's `envelope`: `user` and `binding`, byte for byte, and what the agent recomputes `p` from.
/// Its `Debug` says what it has and shows none of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope {
    /// The COSE envelope, as the prompt statement carries it.
    pub user: String,
    /// The binding's preimage, base64url, as the prompt statement carries it.
    pub binding: String,
    /// The message's `content`, verbatim.
    pub content: Value,
    /// The run's `forwardedProps`, verbatim.
    pub forwarded_props: Option<Value>,
    /// The pledge of the project's owner, when the run has one: it goes in the metadata of each message sent, not in the envelope.
    pub pledge: Option<String>,
}

impl std::fmt::Debug for Envelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Envelope")
            .field("pledge", &self.pledge.as_ref().map(|_| "[REDACTED]"))
            .finish_non_exhaustive()
    }
}

/// The transport of one call, or of the calls of one operation, made for one person.
pub struct CompactTransport {
    client: schema::client::Client,
    thread: String,
    caller: Caller,
    envelope: Option<Envelope>,
}

impl CompactTransport {
    /// A transport to the agent served at `base`, signing with the leaf in `holder`, for `caller` in `thread`.
    ///
    /// # Errors
    /// An [`A2AError`] when `base` is not a URL.
    pub fn new(
        base: &str,
        holder: Arc<LeafHolder>,
        http: reqwest::Client,
        thread: impl Into<String>,
        caller: Caller,
        envelope: Option<Envelope>,
    ) -> Result<Self, A2AError> {
        let mut base = base.trim().to_owned();
        if !base.ends_with('/') {
            base.push('/');
        }
        let base = base.parse().map_err(|_| {
            A2AError::new(
                error_code::INVALID_REQUEST,
                "the agent's address is not a URL",
            )
        })?;
        Ok(CompactTransport {
            client: client(base, SigningTransport::new(holder, http)),
            thread: thread.into(),
            caller,
            envelope,
        })
    }

    /// The five members every input starts with, bar `extensions`.
    fn call(&self, params: &ServiceParams) -> Map<String, Value> {
        let mut call = Map::new();
        call.insert(
            "caller".to_owned(),
            json!({
                "sub": self.caller.sub,
                "device": self.caller.device.as_deref().unwrap_or_default(),
                "kind": self.caller.kind.as_deref().unwrap_or(UNKNOWN_KIND),
            }),
        );
        call.insert("thread".to_owned(), json!(self.thread));
        call.insert("iat".to_owned(), json!(now()));
        if let Some(envelope) = &self.envelope {
            let mut value = json!({
                "user": envelope.user,
                "binding": envelope.binding,
                "content": envelope.content,
            });
            if let (Some(props), Some(map)) = (&envelope.forwarded_props, value.as_object_mut()) {
                map.insert("forwardedProps".to_owned(), props.clone());
            }
            call.insert("envelope".to_owned(), value);
        }
        let extensions = params
            .get(SVC_PARAM_EXTENSIONS)
            .cloned()
            .unwrap_or_default();
        call.insert("extensions".to_owned(), json!(extensions));
        call
    }

    /// `request` with the pledge of the call's envelope in its message, where the agent reads it.
    fn with_pledge<'a>(&self, request: &'a SendMessageRequest) -> Cow<'a, SendMessageRequest> {
        let Some(pledge) = self.envelope.as_ref().and_then(|e| e.pledge.as_ref()) else {
            return Cow::Borrowed(request);
        };
        let mut request = request.clone();
        request
            .message
            .metadata
            .get_or_insert_with(Default::default)
            .insert(
                PROMPT_STATEMENT_EXTENSION.to_owned(),
                json!({ PROMPT_PLEDGE_MEMBER: pledge }),
            );
        Cow::Owned(request)
    }

    /// The input of a procedure: the A2A request with the call's members in it.
    fn input<S: DeserializeOwned>(
        &self,
        params: &ServiceParams,
        request: &impl Serialize,
    ) -> Result<S, A2AError> {
        convert::input(request, self.call(params)).map_err(invalid)
    }
}

/// The arguments of a procedure, made of its input (the generated client takes `{ args: <input> }`).
fn args_of<A: DeserializeOwned>(input: &impl Serialize) -> Result<A, A2AError> {
    let value = serde_json::to_value(input)
        .map_err(|e| A2AError::new(error_code::INVALID_PARAMS, e.to_string()))?;
    serde_json::from_value(json!({ "args": value }))
        .map_err(|e| A2AError::new(error_code::INVALID_PARAMS, e.to_string()))
}

/// The seconds since the epoch, for `iat`.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn invalid(e: convert::ConvertError) -> A2AError {
    A2AError::new(error_code::INVALID_PARAMS, e.to_string())
}

fn unmapped(e: convert::ConvertError) -> A2AError {
    A2AError::new(error_code::INTERNAL_ERROR, e.to_string())
}

/// What a failed call means in the SDK's own terms, so that a caller that reads the standard wire's errors reads these the same. The status class of a refusal follows the A2A code the agent had (`not found` for an
/// unknown task, `conflict` for a task that cannot be cancelled or an operation it does not support, `bad
/// request` for the rest of the client's mistakes), and a call that never got an answer says so in the words
/// of a transport failure. `method` is the A2A method that was called.
fn refused(method: &str, e: ClientError) -> A2AError {
    match e {
        ClientError::Remote(remote) => {
            let (status, message) = (remote.status, remote.body.message);
            let code = match status.as_u16() {
                404 => error_code::TASK_NOT_FOUND,
                409 if method == "CancelTask" => error_code::TASK_NOT_CANCELABLE,
                409 => error_code::UNSUPPORTED_OPERATION,
                400 | 413 | 415 | 422 => error_code::INVALID_PARAMS,
                // the bare-HTTP spellings the classifier knows: a refusal of who the caller is, a
                // slow-down, an outage
                401 | 403 | 408 | 429 | 500..=599 => {
                    return A2AError::new(
                        error_code::INTERNAL_ERROR,
                        format!(
                            "HTTP {} {}",
                            status.as_u16(),
                            status.canonical_reason().unwrap_or("")
                        ),
                    );
                }
                _ => error_code::INTERNAL_ERROR,
            };
            A2AError::new(code, message)
        }
        ClientError::Transport(_) | ClientError::HttpTransport(_) | ClientError::Envelope(_) => {
            A2AError::new(
                error_code::INTERNAL_ERROR,
                "HTTP request failed: the agent could not be reached or the call could not be signed",
            )
        }
        other => A2AError::new(
            error_code::INTERNAL_ERROR,
            format!("the agent's answer is not what the procedure says: {other}"),
        ),
    }
}

fn unsupported(what: &str) -> A2AError {
    A2AError::new(
        error_code::UNSUPPORTED_OPERATION,
        format!("{what} is not served on the compact wire"),
    )
}

/// The stream of a `@stream` procedure (a receiver of decoded items), as the SDK's stream of events.
fn events(
    rx: tokio::sync::mpsc::Receiver<Result<schema::StreamEvent, ClientError>>,
) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
    Box::pin(futures::stream::unfold(rx, |mut rx| async move {
        let item = rx.recv().await?;
        let item = match item {
            Ok(event) => convert::to_a2a::<StreamResponse>(&event).map_err(unmapped),
            Err(e) => Err(refused("stream", e)),
        };
        Some((item, rx))
    }))
}

#[async_trait::async_trait]
impl Transport for CompactTransport {
    async fn send_message(
        &self,
        params: &ServiceParams,
        req: &SendMessageRequest,
    ) -> Result<SendMessageResponse, A2AError> {
        let input: schema::SendMessageInput = self.input(params, self.with_pledge(req).as_ref())?;
        let args: procedures::send_message::Args = args_of(&input)?;
        let result = self
            .client
            .procedures()
            .send_message(&args)
            .await
            .map_err(|e| refused("SendMessage", e))?;
        convert::to_a2a(&result).map_err(unmapped)
    }

    async fn send_streaming_message(
        &self,
        params: &ServiceParams,
        req: &SendMessageRequest,
    ) -> Result<BoxStream<'static, Result<StreamResponse, A2AError>>, A2AError> {
        let input: schema::SendMessageInput = self.input(params, self.with_pledge(req).as_ref())?;
        let args: procedures::send_streaming_message::Args = args_of(&input)?;
        let rx = self
            .client
            .procedures()
            .send_streaming_message(&args)
            .await
            .map_err(|e| refused("SendStreamingMessage", e))?;
        Ok(events(rx))
    }

    async fn get_task(
        &self,
        params: &ServiceParams,
        req: &GetTaskRequest,
    ) -> Result<Task, A2AError> {
        let input: schema::GetTaskInput = self.input(params, req)?;
        let args: procedures::get_task::Args = args_of(&input)?;
        let result = self
            .client
            .procedures()
            .get_task(&args)
            .await
            .map_err(|e| refused("GetTask", e))?;
        convert::to_a2a(&result).map_err(unmapped)
    }

    async fn list_tasks(
        &self,
        params: &ServiceParams,
        req: &ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError> {
        let input: schema::ListTasksInput = self.input(params, req)?;
        let args: procedures::list_tasks::Args = args_of(&input)?;
        let result = self
            .client
            .procedures()
            .list_tasks(&args)
            .await
            .map_err(|e| refused("ListTasks", e))?;
        convert::to_a2a(&result).map_err(unmapped)
    }

    async fn cancel_task(
        &self,
        params: &ServiceParams,
        req: &CancelTaskRequest,
    ) -> Result<Task, A2AError> {
        let input: schema::CancelTaskInput = self.input(params, req)?;
        let args: procedures::cancel_task::Args = args_of(&input)?;
        let result = self
            .client
            .procedures()
            .cancel_task(&args)
            .await
            .map_err(|e| refused("CancelTask", e))?;
        convert::to_a2a(&result).map_err(unmapped)
    }

    async fn subscribe_to_task(
        &self,
        params: &ServiceParams,
        req: &SubscribeToTaskRequest,
    ) -> Result<BoxStream<'static, Result<StreamResponse, A2AError>>, A2AError> {
        let input: schema::SubscribeToTaskInput = self.input(params, req)?;
        let args: procedures::subscribe_to_task::Args = args_of(&input)?;
        let rx = self
            .client
            .procedures()
            .subscribe_to_task(&args)
            .await
            .map_err(|e| refused("SubscribeToTask", e))?;
        Ok(events(rx))
    }

    async fn create_push_config(
        &self,
        _params: &ServiceParams,
        _req: &TaskPushNotificationConfig,
    ) -> Result<TaskPushNotificationConfig, A2AError> {
        Err(unsupported("a push notification config"))
    }

    async fn get_push_config(
        &self,
        _params: &ServiceParams,
        _req: &GetTaskPushNotificationConfigRequest,
    ) -> Result<TaskPushNotificationConfig, A2AError> {
        Err(unsupported("a push notification config"))
    }

    async fn list_push_configs(
        &self,
        _params: &ServiceParams,
        _req: &ListTaskPushNotificationConfigsRequest,
    ) -> Result<ListTaskPushNotificationConfigsResponse, A2AError> {
        Err(unsupported("a push notification config"))
    }

    async fn delete_push_config(
        &self,
        _params: &ServiceParams,
        _req: &a2a::DeleteTaskPushNotificationConfigRequest,
    ) -> Result<(), A2AError> {
        Err(unsupported("a push notification config"))
    }

    async fn get_extended_agent_card(
        &self,
        _params: &ServiceParams,
        _req: &GetExtendedAgentCardRequest,
    ) -> Result<AgentCard, A2AError> {
        Err(unsupported("the extended agent card"))
    }

    async fn destroy(&self) -> Result<(), A2AError> {
        Ok(())
    }
}
