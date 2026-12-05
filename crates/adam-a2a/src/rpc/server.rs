//! The generated server of `schema/a2a.cstack`, and the registry that answers each procedure with the same
//! [`BackendHandler`] the JSON-RPC and HTTP+JSON bindings use, so a call gives the same result on every binding
//! (ADR 0108, slice W1).
//!
//! Each procedure turns its typed input into the SDK's request, calls the handler, and turns the SDK's answer back into
//! the schema's value. The A2A values are plain serde types on both sides (the schema names its members as the A2A JSON
//! does), so the conversion is one `serde_json` pass and the A2A semantics (ownership, extension activation, push
//! policy, history trimming, paging) stay in the handler and in the backend, in one place.

#![allow(missing_docs, clippy::all, clippy::pedantic, clippy::nursery)]

/// The macro's output, kept in a module of its own so the schema's types do not mix with this crate's.
pub mod generated {
    cratestack::include_server_schema!("schema/a2a.cstack", db = None);
}

pub use generated::cratestack_schema as schema;

use std::sync::Arc;

use a2a::{A2AError, AgentCard, StreamResponse, error_code};
use a2a_server::{RequestHandler, ServiceParams};
use cratestack::axum::Router;
use cratestack::futures::{Stream, StreamExt};
use cratestack::{
    AuthProvider, CborCodec, CodecSet, CratestackContext, CratestackError, JsonCodec,
    RequestContext, Value,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::convert;
use crate::auth::CALLER_HEADER;
use crate::handler::BackendHandler;
use schema::procedures::{self, ProcedureRegistry};

/// Answers the procedures of `a2a.cstack` from a handler.
#[derive(Clone)]
pub struct A2aProcedures {
    handler: Arc<BackendHandler>,
    /// The public agent card, which `getAgentCard` answers when the agent has no extended card.
    card: Arc<AgentCard>,
}

impl A2aProcedures {
    pub(crate) fn new(handler: Arc<BackendHandler>, card: Arc<AgentCard>) -> Self {
        Self { handler, card }
    }
}

/// How the identity of a call is read from the context the router's [`AuthProvider`] built. The subject is the person
/// whose tasks the call reads and writes.
fn subject_of(ctx: &CratestackContext) -> Result<String, CratestackError> {
    match ctx.auth_field("sub") {
        Some(Value::String(sub)) if !sub.is_empty() => Ok(sub.clone()),
        _ => Err(CratestackError::Unauthorized(
            "the call has no caller".to_owned(),
        )),
    }
}

/// The parameters the handler reads: the trusted caller, and the extensions the call activates.
fn params(subject: &str, extensions: &[String]) -> ServiceParams {
    let mut params = ServiceParams::new();
    params.insert(CALLER_HEADER.as_str().to_owned(), vec![subject.to_owned()]);
    if !extensions.is_empty() {
        params.insert(
            crate::activation::HEADER.to_owned(),
            vec![extensions.join(", ")],
        );
    }
    params
}

/// A2A's error, as the error of a procedure: the status class follows the A2A code, the message is the A2A message.
fn refused(error: A2AError) -> CratestackError {
    let message = error.message;
    match error.code {
        error_code::TASK_NOT_FOUND => CratestackError::NotFound(message),
        error_code::TASK_NOT_CANCELABLE | error_code::UNSUPPORTED_OPERATION => {
            CratestackError::Conflict(message)
        }
        error_code::INVALID_PARAMS
        | error_code::INVALID_REQUEST
        | error_code::PUSH_NOTIFICATION_NOT_SUPPORTED
        | error_code::CONTENT_TYPE_NOT_SUPPORTED
        | error_code::EXTENDED_CARD_NOT_CONFIGURED
        | error_code::EXTENSION_SUPPORT_REQUIRED
        | error_code::VERSION_NOT_SUPPORTED => CratestackError::BadRequest(message),
        _ => CratestackError::Internal(message),
    }
}

fn request<R: DeserializeOwned>(input: &impl Serialize) -> Result<R, CratestackError> {
    convert::request(input).map_err(|e| CratestackError::BadRequest(e.to_string()))
}

fn member<R: DeserializeOwned>(input: &impl Serialize) -> Result<R, CratestackError> {
    convert::to_a2a(input).map_err(|e| CratestackError::BadRequest(e.to_string()))
}

fn answer<T: DeserializeOwned>(value: &impl Serialize) -> Result<T, CratestackError> {
    convert::from_a2a(value).map_err(|e| CratestackError::Internal(e.to_string()))
}

/// The members of a typed A2A event, from the SDK's.
fn event(response: &StreamResponse) -> Result<schema::StreamEvent, CratestackError> {
    answer(response)
}

/// An event stream, from what the handler gave: an error before the stream is its first (and only) item.
fn events(
    opened: Result<futures::stream::BoxStream<'static, Result<StreamResponse, A2AError>>, A2AError>,
) -> impl Stream<Item = Result<schema::StreamEvent, CratestackError>> + Send {
    let stream: futures::stream::BoxStream<'static, _> = match opened {
        Ok(stream) => stream,
        Err(error) => Box::pin(futures::stream::once(async move { Err(error) })),
    };
    stream.map(|item| match item {
        Ok(response) => event(&response),
        Err(error) => Err(refused(error)),
    })
}

impl ProcedureRegistry for A2aProcedures {
    async fn send_message(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::send_message::Args,
        _authorized: procedures::send_message::Authorized,
    ) -> Result<procedures::send_message::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let request = request(&input)?;
        let sent = self
            .handler
            .send_message(&params(&subject, &input.extensions), request)
            .await
            .map_err(refused)?;
        answer(&sent)
    }

    fn send_streaming_message(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::send_streaming_message::Args,
        _authorized: procedures::send_streaming_message::Authorized,
    ) -> impl Stream<Item = Result<schema::StreamEvent, CratestackError>> + Send {
        let handler = self.handler.clone();
        let input = args.args;
        let subject = subject_of(ctx);
        async_stream_events(async move {
            let subject = subject?;
            let request = request(&input)?;
            Ok(handler
                .send_streaming_message(&params(&subject, &input.extensions), request)
                .await)
        })
    }

    async fn get_task(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_task::Args,
        _authorized: procedures::get_task::Authorized,
    ) -> Result<procedures::get_task::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let task = self
            .handler
            .get_task(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        answer(&task)
    }

    async fn list_tasks(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::list_tasks::Args,
        _authorized: procedures::list_tasks::Authorized,
    ) -> Result<procedures::list_tasks::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let page = self
            .handler
            .list_tasks(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        answer(&page)
    }

    async fn cancel_task(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::cancel_task::Args,
        _authorized: procedures::cancel_task::Authorized,
    ) -> Result<procedures::cancel_task::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let task = self
            .handler
            .cancel_task(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        answer(&task)
    }

    fn subscribe_to_task(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::subscribe_to_task::Args,
        _authorized: procedures::subscribe_to_task::Authorized,
    ) -> impl Stream<Item = Result<schema::StreamEvent, CratestackError>> + Send {
        let handler = self.handler.clone();
        let input = args.args;
        let subject = subject_of(ctx);
        async_stream_events(async move {
            let subject = subject?;
            let request = request(&input)?;
            Ok(handler
                .subscribe_to_task(&params(&subject, &input.extensions), request)
                .await)
        })
    }

    async fn create_push_config(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::create_push_config::Args,
        _authorized: procedures::create_push_config::Authorized,
    ) -> Result<procedures::create_push_config::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let config = self
            .handler
            .create_push_config(&params(&subject, &input.extensions), member(&input.config)?)
            .await
            .map_err(refused)?;
        answer(&config)
    }

    async fn get_push_config(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_push_config::Args,
        _authorized: procedures::get_push_config::Authorized,
    ) -> Result<procedures::get_push_config::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let config = self
            .handler
            .get_push_config(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        answer(&config)
    }

    async fn list_push_configs(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::list_push_configs::Args,
        _authorized: procedures::list_push_configs::Authorized,
    ) -> Result<procedures::list_push_configs::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let configs = self
            .handler
            .list_push_configs(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        answer(&configs)
    }

    async fn delete_push_config(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::delete_push_config::Args,
        _authorized: procedures::delete_push_config::Authorized,
    ) -> Result<procedures::delete_push_config::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        self.handler
            .delete_push_config(&params(&subject, &input.extensions), request(&input)?)
            .await
            .map_err(refused)?;
        Ok(schema::Deleted { deleted: true })
    }

    async fn get_agent_card(
        &self,
        _db: &schema::Cratestack,
        ctx: &CratestackContext,
        args: procedures::get_agent_card::Args,
        _authorized: procedures::get_agent_card::Authorized,
    ) -> Result<procedures::get_agent_card::Output, CratestackError> {
        let input = args.args;
        let subject = subject_of(ctx)?;
        let params = params(&subject, &input.extensions);
        let card = match self
            .handler
            .get_extended_agent_card(&params, request(&input)?)
            .await
        {
            Ok(extended) => extended,
            // No extended card: the public one is the agent's card.
            Err(e) if e.code == error_code::UNSUPPORTED_OPERATION => AgentCard::clone(&self.card),
            Err(e) => return Err(refused(e)),
        };
        let card = serde_json::to_value(&card)
            .map_err(|e| CratestackError::Internal(format!("the card cannot be written: {e}")))?;
        Ok(schema::AgentCardResult {
            card: cratestack::Json(Value::from_plain_json(card)),
        })
    }
}

/// The stream of a procedure that opens its events with an `async` step: a failure of the step is the stream's only item.
fn async_stream_events<F>(
    open: F,
) -> impl Stream<Item = Result<schema::StreamEvent, CratestackError>> + Send
where
    F: std::future::Future<
            Output = Result<
                Result<
                    futures::stream::BoxStream<'static, Result<StreamResponse, A2AError>>,
                    A2AError,
                >,
                CratestackError,
            >,
        > + Send
        + 'static,
{
    cratestack::async_stream::stream! {
        match open.await {
            Err(error) => yield Err(error),
            Ok(opened) => {
                let mut items = Box::pin(events(opened));
                while let Some(item) = items.next().await {
                    yield item;
                }
            }
        }
    }
}

/// The context of a call the server already authenticated: the subject the layer in front put in the request.
#[derive(Clone, Debug)]
pub struct TrustedCaller;

impl AuthProvider for TrustedCaller {
    type Error = CratestackError;

    async fn authenticate(
        &self,
        request: &RequestContext<'_>,
    ) -> Result<CratestackContext, Self::Error> {
        let subject = request
            .headers
            .get(CALLER_HEADER)
            .and_then(|value| value.to_str().ok())
            .filter(|subject| !subject.is_empty());
        Ok(match subject {
            Some(subject) => CratestackContext::authenticated([(
                "sub".to_owned(),
                Value::String(subject.to_owned()),
            )]),
            None => CratestackContext::anonymous(),
        })
    }
}

/// The router of `POST /rpc/{op_id}` for `handler`.
pub(crate) fn router(handler: Arc<BackendHandler>, card: Arc<AgentCard>) -> Router {
    schema::axum::rpc_router(
        schema::Cratestack::builder().build(),
        A2aProcedures::new(handler, card),
        (),
        CodecSet::new(CborCodec, JsonCodec),
        TrustedCaller,
        a2a_server::jsonrpc::MAX_REQUEST_BODY_BYTES,
    )
}
