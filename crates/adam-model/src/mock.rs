use adam_cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};

use crate::{
    ContentPart, DynModel, ImageLimits, InputModalities, Message, ModelClient, ModelDelta,
    ModelError, ModelProfile, ModelProfiles, ModelRequest, ModelResponse, ToolCall,
    resolve_context_window,
};

/// One call a [`MockModel`] received.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedCall {
    /// The request as the caller passed it.
    pub request: ModelRequest,
    /// `true` for [`ModelClient::stream`], `false` for [`ModelClient::complete`].
    pub streaming: bool,
}

#[derive(Default)]
struct Inner {
    script: VecDeque<Result<ModelResponse, ModelError>>,
    calls: Vec<RecordedCall>,
}

/// A scripted [`ModelClient`] for tests.
///
/// Queue outcomes with the `push_*` methods; each call to
/// [`complete`](ModelClient::complete) or [`stream`](ModelClient::stream) pops
/// the next one and records the request it received. When the queue is empty
/// the call fails with [`ModelError::InvalidRequest`] (a script that is too
/// short is a bug in the test, and this keeps it non-retryable).
///
/// `stream` replays the queued response as deltas: one [`ModelDelta::Reasoning`] (if the response
/// has [`ModelResponse::reasoning`]), one [`ModelDelta::Text`]
/// (if there is any text), one [`ModelDelta::ToolCallStarted`] per tool call,
/// then [`ModelDelta::Finished`]. A queued error fails the call before the
/// stream starts.
///
/// It is always compiled, so any crate can use it from its tests through a
/// normal dependency on `adam-model`. All methods take `&self`, so a mock can
/// be scripted after it has been shared as a [`DynModel`]:
///
/// ```
/// use std::sync::Arc;
/// use adam_model::{Classify, MockModel, ModelClient, ModelError, ModelRequest};
///
/// # futures::executor::block_on(async {
/// let mock = Arc::new(MockModel::new());
/// mock.push_error(ModelError::transient("blip"));
/// mock.push_text("done");
///
/// let model: Arc<dyn ModelClient> = mock.clone();
/// assert!(model.complete(ModelRequest::new("m")).await.unwrap_err().is_retryable());
/// assert_eq!(model.complete(ModelRequest::new("m")).await.unwrap().message.text(), "done");
/// assert_eq!(mock.requests().len(), 2);
/// # });
/// ```
#[derive(Default)]
pub struct MockModel {
    inner: Cell<Inner>,
    provider: Option<String>,
    context_windows: Vec<(String, u64)>,
    profiles: ModelProfiles,
    images: Option<ImageLimits>,
    wire: crate::Wire,
    endpoint: Option<String>,
    jobs: Option<Arc<crate::MockJobs>>,
    batches: bool,
    tier: bool,
    job_window: Option<std::time::Duration>,
}

impl std::fmt::Debug for MockModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.with(|inner| {
            f.debug_struct("MockModel")
                .field("remaining", &inner.script.len())
                .field("calls", &inner.calls.len())
                .finish()
        })
    }
}

impl MockModel {
    /// An empty mock; script it with the `push_*` methods.
    pub fn new() -> Self {
        Self::default()
    }

    /// A mock preloaded with `script`.
    pub fn scripted(script: impl IntoIterator<Item = Result<ModelResponse, ModelError>>) -> Self {
        let mock = Self::new();
        mock.inner.with(|state| state.script.extend(script));
        mock
    }

    /// Say `provider` as [`ModelClient::provider`] (a mock says none by default).
    #[must_use]
    pub fn with_provider(mut self, provider: impl Into<String>) -> Self {
        self.provider = Some(provider.into());
        self
    }

    /// Say `wire` as the [`ModelClient::wire`] (a mock speaks [`Wire::Chat`](crate::Wire::Chat)
    /// by default): what decides how a tool added mid-run reaches the model.
    #[must_use]
    pub fn with_wire(mut self, wire: crate::Wire) -> Self {
        self.wire = wire;
        self
    }

    /// Say `endpoint` as the [`ModelClient::endpoint`] (a mock says none by default): what a test
    /// of a run that goes on at another gateway names.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Say `window` as the [`ModelClient::context_window`] of the alias `model`, as
    /// `DEFAULT_MODEL_CONTEXT_WINDOW` does for the real client: a profile's `contextWindow`
    /// ([`with_profiles`](Self::with_profiles)) wins over it.
    #[must_use]
    pub fn with_context_window(mut self, model: impl Into<String>, window: u64) -> Self {
        self.context_windows.push((model.into(), window));
        self
    }

    /// Answer `profiles` as [`ModelClient::profile`], as the real client does with the
    /// deployment's `MODEL_ALIASES_FILE`: a profile's `contextWindow` is then its alias's
    /// [`ModelClient::context_window`]. A mock has no profile by default.
    #[must_use]
    pub fn with_profiles(mut self, profiles: ModelProfiles) -> Self {
        self.profiles = profiles;
        self
    }

    /// Say the model sees images within `limits`, for every alias
    /// ([`ModelClient::input_modalities`]). A mock sees none by default.
    #[must_use]
    pub fn seeing_images(mut self, limits: ImageLimits) -> Self {
        self.images = Some(limits);
        self
    }

    /// Serve [`Urgency::Deferred`](crate::Urgency::Deferred) as jobs on `jobs`
    /// ([`ModelClient::jobs`] answers it, [`ModelClient::serves`] lists
    /// [`Mechanism::Background`](crate::Mechanism::Background), found by key when `jobs` finds by
    /// key). `complete` and `stream` stay scripted. Keep the [`Arc`] to finish and count jobs.
    #[must_use]
    pub fn with_jobs(mut self, jobs: Arc<crate::MockJobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Serve [`Urgency::Bulk`](crate::Urgency::Bulk) as jobs on the same provider
    /// ([`Mechanism::Batch`](crate::Mechanism::Batch)), beside the background mode
    /// [`with_jobs`](Self::with_jobs) lists: a `Bulk` call that expires has a level to go to.
    #[must_use]
    pub fn serving_batches(mut self) -> Self {
        self.batches = true;
        self
    }

    /// Declare `window` as the completion window of the job mechanisms this mock serves
    /// ([`with_jobs`](Self::with_jobs), [`serving_batches`](Self::serving_batches)), as a
    /// provider's own (24 h for a batch) is: the cap on a run's wait defaults to it.
    #[must_use]
    pub fn with_job_window(mut self, window: std::time::Duration) -> Self {
        self.job_window = Some(window);
        self
    }

    /// Serve [`Urgency::Deferred`](crate::Urgency::Deferred) by a service tier
    /// ([`Mechanism::Tier`](crate::Mechanism::Tier)): one request through `complete` or `stream`,
    /// no job. The request carries the urgency; a scripted response may carry the note of its own
    /// fallback.
    #[must_use]
    pub fn serving_tier(mut self) -> Self {
        self.tier = true;
        self
    }

    /// Wrap into a [`DynModel`].
    pub fn into_dyn(self) -> DynModel {
        Arc::new(self)
    }

    /// Queue a response.
    pub fn push_response(&self, response: ModelResponse) -> &Self {
        self.inner
            .with(|state| state.script.push_back(Ok(response)));
        self
    }

    /// Queue a text-only response ([`ModelResponse::text`]).
    pub fn push_text(&self, text: impl Into<String>) -> &Self {
        self.push_response(ModelResponse::text(text))
    }

    /// Queue a response asking for tool calls ([`ModelResponse::tool_calls`]).
    pub fn push_tool_calls(&self, calls: Vec<ToolCall>) -> &Self {
        self.push_response(ModelResponse::tool_calls(calls))
    }

    /// Queue a failure.
    pub fn push_error(&self, error: ModelError) -> &Self {
        self.inner.with(|state| state.script.push_back(Err(error)));
        self
    }

    /// Every request received so far, in order (both `complete` and `stream`).
    pub fn requests(&self) -> Vec<ModelRequest> {
        self.inner
            .with(|state| state.calls.iter().map(|c| c.request.clone()).collect())
    }

    /// Every call received so far, with whether it was streaming.
    pub fn calls(&self) -> Vec<RecordedCall> {
        self.inner.with(|state| state.calls.clone())
    }

    /// The most recent request, if any.
    pub fn last_request(&self) -> Option<ModelRequest> {
        self.inner
            .with(|state| state.calls.last().map(|c| c.request.clone()))
    }

    /// How many scripted outcomes have not been consumed yet.
    pub fn remaining(&self) -> usize {
        self.inner.with(|state| state.script.len())
    }

    fn next(&self, request: ModelRequest, streaming: bool) -> Result<ModelResponse, ModelError> {
        self.inner.with(|inner| {
            inner.calls.push(RecordedCall { request, streaming });
            inner.script.pop_front().unwrap_or_else(|| {
                Err(ModelError::invalid_request(
                    "MockModel script exhausted: no queued response",
                ))
            })
        })
    }
}

#[async_trait]
impl ModelClient for MockModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.next(req, false)
    }

    fn wire(&self) -> crate::Wire {
        self.wire
    }

    fn endpoint(&self) -> Option<&str> {
        self.endpoint.as_deref()
    }

    fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }

    fn serves(&self, _model: &str) -> crate::Serves {
        let mut serves = crate::Serves::interactive_only();
        if self.tier {
            serves = serves.and(crate::MechanismSupport::new(crate::Mechanism::Tier));
        }
        let Some(jobs) = &self.jobs else {
            return serves;
        };
        let mut support = crate::MechanismSupport::new(crate::Mechanism::Background);
        if jobs.finds_by_key() {
            support = support.found_by_key();
        }
        if let Some(window) = self.job_window {
            support = support.with_window(window);
        }
        let serves = serves.and(support);
        if self.batches {
            let mut batch = crate::MechanismSupport::new(crate::Mechanism::Batch);
            if jobs.finds_by_key() {
                batch = batch.found_by_key();
            }
            if let Some(window) = self.job_window {
                batch = batch.with_window(window);
            }
            return serves.and(batch);
        }
        serves
    }

    fn jobs(&self) -> Option<&dyn crate::ModelJobs> {
        self.jobs.as_deref().map(|j| j as &dyn crate::ModelJobs)
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        let configured = self
            .context_windows
            .iter()
            .find(|(alias, _)| alias == model)
            .map(|(_, window)| *window);
        resolve_context_window(self.profile(model), configured)
    }

    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        self.profiles.profile(model)
    }

    fn input_modalities(&self, _model: &str) -> InputModalities {
        match &self.images {
            Some(limits) => InputModalities::with_images(limits.clone()),
            None => InputModalities::text_only(),
        }
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let response = self.next(req, true)?;
        let mut deltas = Vec::new();
        if let Message::Assistant {
            content,
            tool_calls,
            ..
        } = &response.message
        {
            if let Some(reasoning) = response.reasoning.as_ref().filter(|r| !r.is_empty()) {
                deltas.push(ModelDelta::Reasoning(reasoning.clone()));
            }
            let text: String = content.iter().map(ContentPart::as_text).collect();
            if !text.is_empty() {
                deltas.push(ModelDelta::Text(text));
            }
            for call in tool_calls {
                deltas.push(ModelDelta::ToolCallStarted {
                    id: call.id.clone(),
                    name: call.name.clone(),
                });
            }
        }
        deltas.push(ModelDelta::Finished(response));
        Ok(stream::iter(deltas.into_iter().map(Ok)).boxed())
    }
}

#[cfg(test)]
mod tests {
    use futures::TryStreamExt;
    use serde_json::json;

    use super::*;
    use crate::FinishReason;
    use adam_error::Classify;

    #[tokio::test]
    async fn pops_in_order_and_records() {
        let mock = MockModel::scripted([
            Ok(ModelResponse::text("one")),
            Err(ModelError::Auth("nope".into())),
        ]);
        let mut req = ModelRequest::new("m");
        Arc::make_mut(&mut req.messages).push(Message::user_text("hi"));

        assert_eq!(
            mock.complete(req.clone()).await.unwrap().message.text(),
            "one"
        );
        assert!(matches!(
            mock.complete(req.clone()).await.unwrap_err(),
            ModelError::Auth(m) if m == "nope"
        ));
        assert_eq!(mock.requests(), vec![req.clone(), req.clone()]);
        assert_eq!(mock.last_request(), Some(req));
        assert_eq!(mock.remaining(), 0);
    }

    #[tokio::test]
    async fn exhausted_script_is_a_non_retryable_error() {
        let err = MockModel::new()
            .complete(ModelRequest::new("m"))
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::InvalidRequest { .. }));
        assert!(!err.is_retryable());
    }

    #[tokio::test]
    async fn stream_replays_text_and_tool_calls() {
        let mock = MockModel::new();
        let response = ModelResponse {
            message: Message::Assistant {
                extra_content: None,
                content: vec![ContentPart::text("let me look")],
                tool_calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "search".into(),
                    arguments: json!({"q": "x"}),
                    ..Default::default()
                }],
                reasoning: None,
                provider: None,
            },
            finish: FinishReason::ToolCalls,
            usage: Default::default(),
            reasoning: Some("the user wants a search".into()),
        };
        mock.push_response(response.clone());

        let deltas: Vec<_> = mock
            .stream(ModelRequest::new("m"))
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        assert_eq!(
            deltas,
            vec![
                ModelDelta::Reasoning("the user wants a search".into()),
                ModelDelta::Text("let me look".into()),
                ModelDelta::ToolCallStarted {
                    id: "c1".into(),
                    name: "search".into()
                },
                ModelDelta::Finished(response),
            ]
        );
        assert!(mock.calls()[0].streaming);
    }

    #[tokio::test]
    async fn stream_error_fails_before_the_stream_starts() {
        let mock = MockModel::new();
        mock.push_error(ModelError::RateLimited { retry_after: None });
        assert!(mock.stream(ModelRequest::new("m")).await.is_err());
    }

    #[tokio::test]
    async fn usable_as_dyn_model_and_through_arc() {
        let mock = Arc::new(MockModel::new());
        mock.push_text("a").push_text("b");
        let dyn_model: DynModel = mock.clone();
        assert_eq!(
            dyn_model
                .complete(ModelRequest::new("m"))
                .await
                .unwrap()
                .message
                .text(),
            "a"
        );
        // `Arc<dyn ModelClient>` is itself a `ModelClient`.
        fn takes_client(_: impl ModelClient) {}
        takes_client(dyn_model.clone());
        // A mock says no provider and no window unless it is told one, and an `Arc` forwards both.
        assert_eq!(dyn_model.provider(), None);
        let told: DynModel = MockModel::new()
            .with_provider("mock")
            .with_context_window("m", 8192)
            .into_dyn();
        assert_eq!(told.provider(), Some("mock"));
        assert_eq!(told.context_window("m"), Some(8192));
        assert_eq!(told.context_window("other"), None);
        assert_eq!(
            dyn_model
                .complete(ModelRequest::new("m"))
                .await
                .unwrap()
                .message
                .text(),
            "b"
        );
    }

    /// The mock answers its window through the one rule the real client does: the profile's
    /// `contextWindow` wins over the window it was told, alias by alias.
    #[test]
    fn a_profiles_window_wins_over_the_told_one() {
        let profiles = ModelProfiles::parse_json(
            r#"{"profiles": {"big": {"contextWindow": 400000}, "plain": {}}}"#,
        )
        .expect("valid");
        let mock = MockModel::new()
            .with_context_window("big", 131_072)
            .with_context_window("plain", 8192)
            .with_profiles(profiles);
        assert_eq!(mock.context_window("big"), Some(400_000), "the profile");
        assert_eq!(mock.context_window("plain"), Some(8192), "the told one");
        assert_eq!(mock.context_window("other"), None, "nobody said");
        assert!(mock.profile("big").is_some());
        assert!(
            MockModel::new().profile("big").is_none(),
            "no profile by default"
        );
    }
}
