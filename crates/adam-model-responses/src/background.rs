//! OpenAI background mode on the Responses wire (ADR 0098, slice D2): a call of urgency
//! [`Urgency::Deferred`](adam_model::Urgency::Deferred) is created with `background: true`, then
//! read by id until it ends, or, with the `soonest` window, streamed and resumed.
//!
//! The flow, as the background guide says it (*verified 2026-12-03*, see the crate README):
//!
//! * create: `POST /responses` with `background: true` and
//!   `background_options.completion_window` (`soonest`, `2h`, `8h`); only `soonest` may stream;
//! * read: `GET /responses/{id}` while the status is `queued` or `in_progress`;
//! * resume a stream: `GET /responses/{id}?stream=true&starting_after={sequence_number}`;
//! * cancel: `POST /responses/{id}/cancel`.
//!
//! For a caller that stays, the wait is **in process**: the future of `complete` polls, and dropping
//! it (or a deadline) cancels the response at the provider. For a run that parks, the same calls are
//! [`ModelJobs`] (slice D3): `submit`, one `poll`, `cancel`, with no waiting loop and no cancel on
//! drop, so the wait survives the process.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_model::{
    Classify, JobId, JobKey, JobPoll, JobScope, ModelDelta, ModelError, ModelJobs, ModelRequest,
    ModelResponse, PromptStatement, Retention, Serves, Wire,
};
use adam_model_http::{Method, Post, SseDecoder, read_body};
use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use serde_json::Value;
use tokio::time::{Instant, sleep};

use crate::ResponsesClient;
use crate::wire::{self, Assembler, Job};

/// How long OpenAI takes to answer a background response (`background_options.completion_window`).
/// Closed on purpose: a window the API adds is a decision, not a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackgroundWindow {
    /// The default: no discount, and the only window that can stream.
    Soonest,
    /// Within two hours, at a discount.
    #[default]
    TwoHours,
    /// Within eight hours, at a larger discount.
    EightHours,
}

impl BackgroundWindow {
    /// The word on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Soonest => "soonest",
            Self::TwoHours => "2h",
            Self::EightHours => "8h",
        }
    }

    /// The longest the provider takes, `None` for `soonest` (it promises none).
    #[must_use]
    pub const fn duration(self) -> Option<Duration> {
        match self {
            Self::Soonest => None,
            Self::TwoHours => Some(Duration::from_secs(2 * 3600)),
            Self::EightHours => Some(Duration::from_secs(8 * 3600)),
        }
    }
}

impl fmt::Display for BackgroundWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How long and how often a background call waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Polling {
    /// The wait before the first poll; each wait doubles up to [`max`](Self::max).
    pub first: Duration,
    /// The longest wait between two polls.
    pub max: Duration,
    /// When to give up and cancel. `None` is the window plus ten minutes (one hour for `soonest`).
    pub deadline: Option<Duration>,
    /// Consecutive polls that may fail with a retryable class before the call fails.
    pub max_failures: u32,
    /// Times a cut `soonest` stream is resumed before the call fails.
    pub max_resumes: u32,
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(2),
            max: Duration::from_secs(60),
            deadline: None,
            max_failures: 3,
            max_resumes: 3,
        }
    }
}

impl Polling {
    fn deadline_for(&self, window: BackgroundWindow) -> Duration {
        self.deadline.unwrap_or_else(|| {
            window
                .duration()
                .map_or(Duration::from_secs(3600), |d| d + Duration::from_secs(600))
        })
    }
}

/// What a call says to the endpoint besides its body, owned so a cancel can outlive the call.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub(crate) model: String,
    pub(crate) run: Option<String>,
    prompt_statement: Option<PromptStatement>,
    /// The thread's token of the call (never journaled); a poll or a cancel has none.
    thread_token: Option<adam_model::ThreadToken>,
    headers: BTreeMap<String, String>,
}

impl Ctx {
    pub(crate) fn of(req: &ModelRequest) -> Self {
        Self {
            model: req.model.clone(),
            run: req.run.clone(),
            prompt_statement: req.prompt_statement.clone(),
            thread_token: req.thread_token.clone(),
            headers: req.headers.clone(),
        }
    }

    /// What a poll or a cancel says: the model and run of the job, and no headers of the call.
    pub(crate) fn scoped(scope: &JobScope) -> Self {
        Self {
            model: scope.model.clone(),
            run: scope.run.clone(),
            prompt_statement: None,
            thread_token: None,
            headers: BTreeMap::new(),
        }
    }

    pub(crate) fn post(&self, streaming: bool) -> Post<'_> {
        self.post_body(&[], streaming)
    }

    /// The call with `body` (what a credential provider signs).
    pub(crate) fn post_body<'a>(&'a self, body: &'a [u8], streaming: bool) -> Post<'a> {
        Post {
            body,
            streaming,
            model: &self.model,
            run: self.run.as_deref(),
            prompt_statement: self.prompt_statement.as_ref(),
            thread_token: self.thread_token.as_ref(),
            headers: &self.headers,
        }
    }
}

/// What a stream and its resumes share: the assembler, the id of the response, the last
/// `sequence_number` seen, and whether the stream said how it ended.
#[derive(Default)]
struct Shared {
    assembler: Cell<Assembler>,
    id: Cell<Option<String>>,
    seq: Cell<Option<u64>>,
    ended: Cell<bool>,
}

/// The decoder of every segment of one stream: it keeps one assembler across a cut and a resume.
struct Tracked(Arc<Shared>);

impl Tracked {
    fn note(&self, data: &str) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return;
        };
        if let Some(seq) = value.get("sequence_number").and_then(Value::as_u64) {
            self.0.seq.set(Some(seq));
        }
        if let Some(id) = value
            .pointer("/response/id")
            .and_then(Value::as_str)
            .filter(|id| wire::valid_id(id))
            && self.0.id.read(Option::is_none)
        {
            self.0.id.set(Some(id.to_owned()));
        }
        if matches!(
            value.get("type").and_then(Value::as_str),
            Some("response.completed" | "response.incomplete" | "response.failed" | "error")
        ) {
            self.0.ended.set(true);
        }
    }
}

impl SseDecoder for Tracked {
    fn push(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        self.note(data);
        self.0.assembler.with(|a| a.push(data))
    }

    fn push_last(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        self.note(data);
        self.0.assembler.with(|a| a.push_last(data))
    }

    fn remaining(&mut self) -> Vec<ModelDelta> {
        self.0.assembler.with(Assembler::remaining)
    }

    fn finish(self) -> Result<ModelResponse, ModelError> {
        self.0.assembler.read(Assembler::finished)
    }
}

/// Cancels the response at the provider when dropped while armed: the caller stopped waiting
/// (its future was dropped), so nobody will read the answer and it should not be paid for.
struct CancelOnDrop {
    client: ResponsesClient,
    ctx: Ctx,
    shared: Arc<Shared>,
    armed: bool,
}

impl CancelOnDrop {
    fn new(client: &ResponsesClient, ctx: Ctx, shared: Arc<Shared>) -> Self {
        Self {
            client: client.clone(),
            ctx,
            shared,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Some(id) = self.shared.id.get() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("a background response is not cancelled: no runtime to send it on");
            return;
        };
        let (client, ctx) = (self.client.clone(), self.ctx.clone());
        runtime.spawn(async move { client.cancel(&ctx, &id).await });
    }
}

impl ResponsesClient {
    /// The window background calls use, `None` (the default) when the client does not serve them.
    #[must_use]
    pub fn background_window(&self) -> Option<BackgroundWindow> {
        self.background
    }

    /// Serve [`Urgency::Deferred`](adam_model::Urgency::Deferred) by background mode with
    /// `window` ([`BackgroundWindow::default`] is two hours). **Off until this is called**: whether
    /// the gateway in front passes `GET /responses/{id}` and `POST /responses/{id}/cancel` through
    /// (and a request signer accepts them) is the deployment's to know. Background mode keeps the
    /// response at OpenAI for a time it does not state, even with `store: false`, and
    /// [`ModelClient::serves`](adam_model::ModelClient::serves) says so
    /// ([`Retention::Temporary`]). Without it, `serves` lists the stream only and a `Deferred`
    /// call is refused with class `Unsupported`.
    #[must_use]
    pub fn with_background_window(mut self, window: BackgroundWindow) -> Self {
        self.background = Some(window);
        self
    }

    /// How long and how often a background call waits.
    #[must_use]
    pub fn with_polling(mut self, polling: Polling) -> Self {
        self.polling = polling;
        self
    }

    /// What the client serves: the stream, and background mode once [`with_background_window`](Self::with_background_window) turned it on.
    pub(crate) fn serves_for(&self) -> Serves {
        let mut serves = Serves::interactive_only();
        if let Some(window) = self.background {
            let mut support = adam_model::MechanismSupport::new(adam_model::Mechanism::Background)
                .on_wires([Wire::Responses])
                .retaining(Retention::Temporary);
            if let Some(duration) = window.duration() {
                support = support.with_window(duration);
            }
            serves = serves.and(support);
        }
        if self.batch.is_some() {
            serves = serves.and(crate::batch::support());
        }
        serves
    }

    fn window_for(&self, req: &ModelRequest) -> Result<BackgroundWindow, ModelError> {
        self.background.ok_or_else(|| {
            ModelError::unsupported(format!(
                "this client does not serve background mode (model {})",
                req.model
            ))
        })
    }

    /// A [`Urgency::Deferred`](adam_model::Urgency::Deferred) completion: create, then poll.
    pub(crate) async fn complete_background(
        &self,
        req: ModelRequest,
    ) -> Result<ModelResponse, ModelError> {
        let window = self.window_for(&req)?;
        let body = wire::build_request(&req, false, self.options_with(Some(window)))?;
        let ctx = Ctx::of(&req);
        let response = self.send(body, false, &req).await?;
        let job = wire::parse_job(&read_body(response).await?)?;
        let shared = Arc::new(Shared::default());
        shared.id.set(Some(job.id.clone()));
        let mut guard = CancelOnDrop::new(self, ctx.clone(), shared);
        let outcome = self.wait_for(&ctx, job, window).await;
        // Whatever the outcome, the response is over or already cancelled by `wait_for`.
        guard.disarm();
        let finished = outcome.and_then(|value| wire::parse_response(&value))?;
        Ok(self.stamped(finished, &req.model))
    }

    /// Poll `job` until it ends, within the deadline: the object of its end.
    async fn wait_for(
        &self,
        ctx: &Ctx,
        mut job: Job,
        window: BackgroundWindow,
    ) -> Result<Value, ModelError> {
        let polling = self.polling;
        let deadline = Instant::now() + polling.deadline_for(window);
        let mut delay = polling.first;
        let mut failures = 0;
        while job.pending() {
            if Instant::now() + delay > deadline {
                self.cancel(ctx, &job.id).await;
                return Err(ModelError::transient(format!(
                    "the background response did not finish within {:?}",
                    polling.deadline_for(window)
                )));
            }
            sleep(delay).await;
            delay = (delay * 2).min(polling.max);
            match self.retrieve(ctx, &job.id).await {
                Ok(next) => {
                    failures = 0;
                    job = next;
                }
                Err(e) if e.is_retryable() && failures < polling.max_failures => {
                    failures += 1;
                    tracing::warn!(error = %e, failures, "polling a background response failed");
                }
                Err(e) => {
                    self.cancel(ctx, &job.id).await;
                    return Err(e);
                }
            }
        }
        Ok(job.value)
    }

    async fn retrieve(&self, ctx: &Ctx, id: &str) -> Result<Job, ModelError> {
        let response = self
            .http
            .request(Method::Get, &format!("/{id}"), ctx.post(false))
            .await?;
        wire::parse_job(&read_body(response).await?)
    }

    /// Cancel `id` at the provider. The answer does not matter to a caller that stopped waiting:
    /// a failure is logged, never raised.
    async fn cancel(&self, ctx: &Ctx, id: &str) {
        if let Err(e) = self
            .http
            .request(Method::Post, &format!("/{id}/cancel"), ctx.post(false))
            .await
        {
            tracing::warn!(error = %e, "cancelling a background response failed");
        }
    }

    /// A [`Urgency::Deferred`](adam_model::Urgency::Deferred) stream. `soonest` streams, and a cut
    /// stream resumes with `starting_after`; `2h` and `8h` cannot stream, so the answer comes as
    /// one `Finished` once the response ends.
    pub(crate) async fn stream_background(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let window = self.window_for(&req)?;
        if window != BackgroundWindow::Soonest {
            let this = self.clone();
            return Ok(stream::once(async move {
                this.complete_background(req)
                    .await
                    .map(ModelDelta::Finished)
            })
            .boxed());
        }
        let body = wire::build_request(&req, true, self.options_with(Some(window)))?;
        let ctx = Ctx::of(&req);
        let response = self.send(body, true, &req).await?;
        let shared = Arc::new(Shared::default());
        let state = Resumable {
            client: self.clone(),
            guard: CancelOnDrop::new(self, ctx.clone(), shared.clone()),
            model: req.model,
            ctx,
            current: self.segment(response, &shared),
            shared,
            resumes: 0,
            done: false,
        };
        Ok(stream::unfold(state, Resumable::next).boxed())
    }

    fn segment(
        &self,
        response: reqwest::Response,
        shared: &Arc<Shared>,
    ) -> BoxStream<'static, Result<ModelDelta, ModelError>> {
        adam_model_http::sse::deltas(
            response.bytes_stream(),
            self.timeout,
            Tracked(shared.clone()),
        )
        .boxed()
    }
}

/// A `soonest` stream with its resume state.
struct Resumable {
    client: ResponsesClient,
    guard: CancelOnDrop,
    model: String,
    ctx: Ctx,
    shared: Arc<Shared>,
    current: BoxStream<'static, Result<ModelDelta, ModelError>>,
    resumes: u32,
    done: bool,
}

type Item = Result<ModelDelta, ModelError>;

impl Resumable {
    async fn next(mut self) -> Option<(Item, Self)> {
        if self.done {
            return None;
        }
        loop {
            match self.current.next().await {
                Some(Ok(ModelDelta::Finished(response))) => {
                    self.done = true;
                    self.guard.disarm();
                    let response = self.client.stamped(response, &self.model);
                    return Some((Ok(ModelDelta::Finished(response)), self));
                }
                Some(Ok(delta)) => return Some((Ok(delta), self)),
                Some(Err(error)) => match self.resume(error).await {
                    Ok(()) => {}
                    Err(error) => {
                        self.done = true;
                        return Some((Err(error), self));
                    }
                },
                None => {
                    self.done = true;
                    return None;
                }
            }
        }
    }

    /// The stream broke with `error`: reconnect after the last event seen, or give `error` back
    /// when the stream said how it ended, the error is not retryable, there is no id to resume,
    /// or the resumes are spent.
    async fn resume(&mut self, error: ModelError) -> Result<(), ModelError> {
        let polling = self.client.polling;
        if self.shared.ended.get() {
            // The provider said how it ended (a failed response): nothing to cancel.
            self.guard.disarm();
            return Err(error);
        }
        let Some(id) = self.shared.id.get() else {
            return Err(error);
        };
        if !error.is_retryable() || self.resumes >= polling.max_resumes {
            return Err(error);
        }
        self.resumes += 1;
        sleep(polling.first).await;
        let mut suffix = format!("/{id}?stream=true");
        if let Some(seq) = self.shared.seq.get() {
            suffix.push_str(&format!("&starting_after={seq}"));
        }
        tracing::warn!(error = %error, resumes = self.resumes, "resuming a background stream");
        match self
            .client
            .http
            .request(Method::Get, &suffix, self.ctx.post(true))
            .await
        {
            Ok(response) => {
                self.current = self.client.segment(response, &self.shared);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

/// The header a submit carries its key in. OpenAI documents idempotency keys for some endpoints;
/// that `POST /responses` honours one is *unverified* (2026-12-03), which is why
/// [`ModelClient::serves`](adam_model::ModelClient::serves) does not claim a lookup by key and a
/// lost answer to a submit may make one duplicate job (logged by the caller).
pub const IDEMPOTENCY_HEADER: &str = "Idempotency-Key";

/// A provider's 404 on a job is an id it does not know, which polling never cures.
pub(crate) fn unknown_job(error: ModelError, id: &JobId) -> ModelError {
    match error {
        ModelError::InvalidRequest { message, .. } if message.starts_with("HTTP 404") => {
            ModelError::not_found(format!("the provider does not know the job {id}"))
        }
        other => other,
    }
}

#[async_trait]
impl ModelJobs for ResponsesClient {
    /// `POST /responses` with `background: true` and the window, and the key as
    /// [`IDEMPOTENCY_HEADER`]. Returns the response's id; never polls.
    async fn submit(&self, key: &JobKey, mut req: ModelRequest) -> Result<JobId, ModelError> {
        if req.urgency == adam_model::Urgency::Bulk {
            return self.submit_batch(key, req).await;
        }
        let window = self.window_for(&req)?;
        req.headers
            .insert(IDEMPOTENCY_HEADER.to_owned(), key.as_str().to_owned());
        let body = wire::build_request(&req, false, self.options_with(Some(window)))?;
        let response = self.send(body, false, &req).await?;
        let job = wire::parse_job(&read_body(response).await?)?;
        Ok(JobId::new(job.id))
    }

    /// One `GET /responses/{id}`: pending while `queued` or `in_progress`, else the answer.
    async fn poll(&self, id: &JobId, scope: &JobScope) -> Result<JobPoll, ModelError> {
        if let Some(batch) = crate::batch::batch_id(id) {
            return self.poll_batch(id, batch, scope).await;
        }
        if !wire::valid_id(id.as_str()) {
            return Err(ModelError::not_found(format!(
                "`{id}` is not a response id"
            )));
        }
        let ctx = Ctx::scoped(scope);
        let job = self
            .retrieve(&ctx, id.as_str())
            .await
            .map_err(|e| unknown_job(e, id))?;
        if job.pending() {
            return Ok(JobPoll::Pending { poll_after: None });
        }
        if job.value.get("status").and_then(Value::as_str) == Some("cancelled") {
            return Ok(JobPoll::Cancelled);
        }
        let finished = wire::parse_response(&job.value)?;
        Ok(JobPoll::Done(Box::new(
            self.stamped(finished, &scope.model),
        )))
    }

    /// One `POST /responses/{id}/cancel`. Cancelling a response that ended is answered by the
    /// provider as it likes; only a transport failure or an unknown id is an error here.
    async fn cancel(&self, id: &JobId, scope: &JobScope) -> Result<(), ModelError> {
        if let Some(batch) = crate::batch::batch_id(id) {
            return self.cancel_batch(id, batch, scope).await;
        }
        if !wire::valid_id(id.as_str()) {
            return Err(ModelError::not_found(format!(
                "`{id}` is not a response id"
            )));
        }
        let ctx = Ctx::scoped(scope);
        self.http
            .request(
                Method::Post,
                &format!("/{}/cancel", id.as_str()),
                ctx.post(false),
            )
            .await
            .map(drop)
            .map_err(|e| unknown_job(e, id))
    }
}
