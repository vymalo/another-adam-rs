//! The generated server of `schema/a2a.cstack`, and the registry that answers each procedure with the same
//! `BackendHandler` the JSON-RPC and HTTP+JSON bindings use, so a call gives the same result on every binding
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
use crate::call::{Signer, VerifiedCall};
use crate::extensions::PROMPT_STATEMENT_EXTENSION;
use crate::handler::BackendHandler;
use crate::identity::{Call, EnvelopeRef, IdentityPolicy, IdentityRefused};
use crate::prompt_statement::PROMPT_PLEDGE_MEMBER;
use schema::procedures::{self, ProcedureRegistry};

/// Answers the procedures of `a2a.cstack` from a handler.
#[derive(Clone)]
pub struct A2aProcedures {
    handler: Arc<BackendHandler>,
    /// The public agent card, which `getAgentCard` answers when the agent has no extended card.
    card: Arc<AgentCard>,
    /// Who the user of a call is (ADR 0110).
    identity: IdentityPolicy,
}

impl A2aProcedures {
    pub(crate) fn new(
        handler: Arc<BackendHandler>,
        card: Arc<AgentCard>,
        identity: IdentityPolicy,
    ) -> Self {
        Self {
            handler,
            card,
            identity,
        }
    }

    /// The user of a call, before anything else happens: the policy of `identity.mode` over who signed and what the
    /// input says. A refusal is the call's answer and no task exists.
    async fn user(
        &self,
        ctx: &CratestackContext,
        call: &Call<'_>,
    ) -> Result<String, CratestackError> {
        user_of(&self.identity, signer_of(ctx)?, call).await
    }
}

async fn user_of(
    identity: &IdentityPolicy,
    signer: Signer,
    call: &Call<'_>,
) -> Result<String, CratestackError> {
    identity
        .user(&signer, call)
        .await
        .map_err(|refused| match refused {
            IdentityRefused::Unauthorized(why) => CratestackError::Unauthorized(why.to_owned()),
            IdentityRefused::Forbidden(why) => CratestackError::Forbidden(why.to_owned()),
            IdentityRefused::Unavailable => CratestackError::Unavailable(refused.to_string()),
        })
}

/// Who signed the call, from the context the router's [`AuthProvider`] built.
fn signer_of(ctx: &CratestackContext) -> Result<Signer, CratestackError> {
    let text = |name: &str| match ctx.auth_field(name) {
        Some(Value::String(value)) => Some(value.clone()),
        _ => None,
    };
    match (text("kind"), text("sub"), text("device"), text("kid")) {
        (Some(kind), Some(sub), Some(device), Some(kid)) => Ok(Signer {
            kind,
            sub,
            device,
            kid,
        }),
        _ => Err(CratestackError::Unauthorized(
            "the call is not signed".to_owned(),
        )),
    }
}

/// The members every input starts with, as the identity policy reads them.
fn call_of<'a>(
    caller: &'a schema::CallerStamp,
    thread: &'a str,
    iat: i64,
    envelope: Option<&'a schema::Envelope>,
    carries_message: bool,
) -> Call<'a> {
    Call {
        stamp_sub: &caller.sub,
        thread,
        iat,
        envelope: envelope.map(|e| EnvelopeRef {
            user: &e.user,
            binding: &e.binding,
            content: e.content.0.to_plain_json(),
            forwarded_props: e.forwardedProps.as_ref().map(|p| p.0.to_plain_json()),
        }),
        carries_message,
    }
}

/// The person's pair, in the message's metadata under `prompt-statement/v1`, activated: the agent keeps it with the run and
/// every model call carries it, byte for byte (ADR 0104). The envelope of the input replaces what the message held, but for the pledge
/// of a project's owner: the envelope has no member for it, so it stays in the message's entry, under the same signature of the call.
fn attach(request: &mut a2a::SendMessageRequest, envelope: &schema::Envelope, thread: &str) {
    let metadata = request
        .message
        .metadata
        .get_or_insert_with(Default::default);
    let pledge = metadata
        .get(PROMPT_STATEMENT_EXTENSION)
        .and_then(|entry| entry.get(PROMPT_PLEDGE_MEMBER))
        .cloned();
    metadata.insert(PROMPT_STATEMENT_EXTENSION.to_owned(), {
        // The person's pair, and what its binding covers (`content`, `forwardedProps`): kept with the run, so that an agent
        // that calls another passes the person's envelope on whole (ADR 0110, decision 3). Never logged.
        let mut entry = serde_json::json!({
            "user": envelope.user,
            "binding": envelope.binding,
            "content": envelope.content.0.to_plain_json(),
            "thread": thread,
        });
        if let (Some(props), Some(map)) = (&envelope.forwardedProps, entry.as_object_mut()) {
            map.insert("forwardedProps".to_owned(), props.0.to_plain_json());
        }
        if let (Some(pledge), Some(map)) = (pledge, entry.as_object_mut()) {
            map.insert(PROMPT_PLEDGE_MEMBER.to_owned(), pledge);
        }
        entry
    });
    let extensions = request.message.extensions.get_or_insert_with(Vec::new);
    if !extensions.iter().any(|e| e == PROMPT_STATEMENT_EXTENSION) {
        extensions.push(PROMPT_STATEMENT_EXTENSION.to_owned());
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    true,
                ),
            )
            .await?;
        let mut request: a2a::SendMessageRequest = request(&input)?;
        if let Some(envelope) = &input.envelope {
            attach(&mut request, envelope, &input.thread);
        }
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
        let identity = self.identity.clone();
        let input = args.args;
        let signer = signer_of(ctx);
        async_stream_events(async move {
            let call = call_of(
                &input.caller,
                &input.thread,
                input.iat,
                input.envelope.as_ref(),
                true,
            );
            let subject = user_of(&identity, signer?, &call).await?;
            let mut request: a2a::SendMessageRequest = request(&input)?;
            if let Some(envelope) = &input.envelope {
                attach(&mut request, envelope, &input.thread);
            }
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let identity = self.identity.clone();
        let input = args.args;
        let signer = signer_of(ctx);
        async_stream_events(async move {
            let call = call_of(
                &input.caller,
                &input.thread,
                input.iat,
                input.envelope.as_ref(),
                false,
            );
            let subject = user_of(&identity, signer?, &call).await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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
        let subject = self
            .user(
                ctx,
                &call_of(
                    &input.caller,
                    &input.thread,
                    input.iat,
                    input.envelope.as_ref(),
                    false,
                ),
            )
            .await?;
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

/// The context of a call whose signature the layer in front verified ([`crate::call`]): who signed, from the record the
/// identity provider sealed. A request the layer did not pass is anonymous, and every procedure refuses it.
#[derive(Clone, Debug)]
pub struct VerifiedSigner;

impl AuthProvider for VerifiedSigner {
    type Error = CratestackError;

    async fn authenticate(
        &self,
        request: &RequestContext<'_>,
    ) -> Result<CratestackContext, Self::Error> {
        Ok(match request.extensions.get::<VerifiedCall>() {
            Some(VerifiedCall { signer }) => CratestackContext::authenticated([
                ("sub".to_owned(), Value::String(signer.sub.clone())),
                ("kind".to_owned(), Value::String(signer.kind.clone())),
                ("device".to_owned(), Value::String(signer.device.clone())),
                ("kid".to_owned(), Value::String(signer.kid.clone())),
            ]),
            None => CratestackContext::anonymous(),
        })
    }
}

/// The router of `POST /rpc/{op_id}` for `handler`: the generated procedures behind the layer that checks the signed wire.
pub(crate) fn router(
    handler: Arc<BackendHandler>,
    card: Arc<AgentCard>,
    identity: IdentityPolicy,
) -> Router {
    let wire = crate::call::Wire {
        verifier: identity.verifier().clone(),
    };
    schema::axum::rpc_router(
        schema::Cratestack::builder().build(),
        A2aProcedures::new(handler, card, identity),
        (),
        CodecSet::new(CborCodec, JsonCodec),
        VerifiedSigner,
        a2a_server::jsonrpc::MAX_REQUEST_BODY_BYTES,
    )
    .layer(cratestack::axum::middleware::from_fn_with_state(
        wire,
        crate::call::signed_wire,
    ))
}
