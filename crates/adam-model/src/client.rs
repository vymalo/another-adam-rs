use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::BoxStream;

use crate::{
    InputModalities, ModelDelta, ModelError, ModelJobs, ModelProfile, ModelRequest, ModelResponse,
    Serves, Wire,
};

/// A language model behind some API.
///
/// Implementations do not retry; they report failures as [`ModelError`] and
/// the runtime decides (see [`Classify::is_retryable`](adam_error::Classify::is_retryable)).
#[async_trait]
pub trait ModelClient: Send + Sync + 'static {
    /// One non-streaming completion.
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError>;

    /// Streaming completion. The final item is always [`ModelDelta::Finished`]
    /// carrying the fully assembled message (text + tool calls) and usage.
    ///
    /// The outer `Result` covers failures before the first byte (connection,
    /// HTTP status); failures after that arrive as an `Err` item, after which
    /// the stream ends without a `Finished`.
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError>;

    /// The wire this client speaks ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)).
    /// The loop reads it to decide how a tool that appears after the run's first call reaches the
    /// model: the Responses wire keeps the tools array whole and takes an `additional_tools` item
    /// in the history, the others take a suffix of the array. The default is [`Wire::Chat`], so a
    /// client written before wires existed keeps today's behaviour; a client of another wire
    /// **must** override it, and a wrapper must forward it.
    fn wire(&self) -> Wire {
        Wire::Chat
    }

    /// The stable id of the endpoint this client calls (a fingerprint of its base URL, with a
    /// prefix of its wire; the id [`ProviderTurn::endpoint`](crate::ProviderTurn::endpoint) carries),
    /// or `None` (the default) when the client does not say. The loop records it beside the model
    /// and the wire of each call, to tell a run that goes on at another gateway from one that does
    /// not ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md),
    /// decision 5). A wrapper must forward it; a client that does not say it is never reported as
    /// having switched gateway.
    fn endpoint(&self) -> Option<&str> {
        None
    }

    /// The provider this client talks to, as a lower-case label for reports (`openai` for an
    /// OpenAI-compatible endpoint): what the `usage/v1` extension calls `provider`. `None` (the
    /// default) when the client does not say.
    fn provider(&self) -> Option<&str> {
        None
    }

    /// The context window, in tokens, of the model the alias `model` names, as the deployment
    /// configured it ([ADR 0088](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0088-the-context-window-follows-the-model-and-the-history-budget-is-200k.md)):
    /// what the history budget, the clamp of the output cap and each `usage/v1` report use for
    /// that alias. `None` when nobody said: a report then carries no window.
    ///
    /// The default is the window of the model's [`profile`](Self::profile)
    /// ([`resolve_context_window`](crate::resolve_context_window) with nothing else configured). A
    /// client that knows windows outside the profiles answers through the same function, so the
    /// profile's window always wins.
    fn context_window(&self, model: &str) -> Option<u64> {
        crate::resolve_context_window(self.profile(model), None)
    }

    /// What the model the alias `model` names can read besides text, as the deployment declared
    /// it. Text only (the default) unless somebody said otherwise: it is never guessed from the
    /// name of a model, and an alias nobody declared stays text only.
    fn input_modalities(&self, model: &str) -> InputModalities {
        let _ = model;
        InputModalities::text_only()
    }

    /// The deployment's profile of the model the alias `model` names, when it declared one
    /// (`MODEL_ALIASES_FILE`, ADR 0063 and ADR 0064): its reasoning levels and how they are sent,
    /// its output cap, its extra body. `None` (the default) when nobody declared one, and then
    /// nothing of a profile is applied.
    ///
    /// Hosts will read it to resolve a call's settings — the cap resolved per call once the model
    /// is chosen at run time (ADR 0064 slice 5, not built; the cap itself is built per agent, slice
    /// 2) — and the OpenAI-compatible client reads it to send a request's reasoning level through
    /// the model's wire.
    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        let _ = model;
        None
    }

    /// What this client can serve for the model the alias `model` names: which
    /// [`Urgency`](crate::Urgency) levels, by which mechanisms, with which limits
    /// ([ADR 0098](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md),
    /// decision 3). [`resolve`](crate::resolve) reads it. The default serves
    /// [`Urgency::Interactive`](crate::Urgency::Interactive) only, by the stream, so a client
    /// written before urgencies existed keeps today's behaviour; a wrapper must forward it.
    fn serves(&self, model: &str) -> Serves {
        let _ = model;
        Serves::default()
    }

    /// The client's jobs, when it can serve a call as one that outlives the process
    /// ([ADR 0098](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md),
    /// decision 3): submit, poll once, cancel ([`ModelJobs`]). `None` (the default) for a client that
    /// serves the stream only, so no implementer breaks. A client whose [`serves`](Self::serves)
    /// lists a mechanism other than the stream **should** return `Some`, or a run cannot park on it;
    /// a wrapper must forward it.
    fn jobs(&self) -> Option<&dyn ModelJobs> {
        None
    }
}

/// A shared, type-erased [`ModelClient`].
pub type DynModel = Arc<dyn ModelClient>;

#[async_trait]
impl<T: ModelClient + ?Sized> ModelClient for Arc<T> {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        (**self).complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        (**self).stream(req).await
    }

    fn wire(&self) -> Wire {
        (**self).wire()
    }

    fn endpoint(&self) -> Option<&str> {
        (**self).endpoint()
    }

    fn provider(&self) -> Option<&str> {
        (**self).provider()
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        (**self).context_window(model)
    }

    fn input_modalities(&self, model: &str) -> InputModalities {
        (**self).input_modalities(model)
    }

    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        (**self).profile(model)
    }

    fn serves(&self, model: &str) -> Serves {
        (**self).serves(model)
    }

    fn jobs(&self) -> Option<&dyn ModelJobs> {
        (**self).jobs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageLimits, ImageOrigin, MockModel, ReasoningEffort, ReasoningWire};

    #[test]
    fn a_client_speaks_chat_unless_it_says_otherwise_and_a_wrapper_forwards_it() {
        let plain = Arc::new(MockModel::new());
        assert_eq!(plain.wire(), Wire::Chat);
        let responses = Arc::new(MockModel::new().with_wire(Wire::Responses));
        assert_eq!(responses.wire(), Wire::Responses);
        let dynamic: Arc<dyn ModelClient> = responses;
        assert_eq!(Arc::new(dynamic).wire(), Wire::Responses);
    }

    #[test]
    fn arc_forwards_input_modalities() {
        let limits = ImageLimits {
            max_bytes: 10,
            max_count: 2,
            max_side: 64,
            sources: [ImageOrigin::Person].into(),
        };
        let seeing = Arc::new(MockModel::new().seeing_images(limits.clone()));
        assert_eq!(seeing.input_modalities("m").images, Some(limits));
        let shared: DynModel = seeing.clone();
        let twice: Arc<DynModel> = Arc::new(shared);
        assert!(twice.input_modalities("m").images.is_some());
        // A client that says nothing is text only.
        let blind: DynModel = Arc::new(MockModel::new());
        assert_eq!(blind.input_modalities("m"), InputModalities::text_only());
    }

    /// A client that answers a profile for one alias, to test the forward.
    struct Profiled(ModelProfile);

    #[async_trait]
    impl ModelClient for Profiled {
        async fn complete(&self, _req: ModelRequest) -> Result<ModelResponse, ModelError> {
            Err(ModelError::invalid_request(
                "a test client completes nothing",
            ))
        }

        async fn stream(
            &self,
            _req: ModelRequest,
        ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
            Err(ModelError::invalid_request("a test client streams nothing"))
        }

        fn profile(&self, model: &str) -> Option<&ModelProfile> {
            (model == "m").then_some(&self.0)
        }
    }

    #[test]
    fn the_default_window_is_the_profiles() {
        let windowed: DynModel = Arc::new(Profiled(ModelProfile {
            context_window: Some(400_000),
            ..ModelProfile::default()
        }));
        assert_eq!(windowed.context_window("m"), Some(400_000));
        assert_eq!(windowed.context_window("other"), None, "no profile");
        let bare: DynModel = Arc::new(Profiled(ModelProfile::default()));
        assert_eq!(bare.context_window("m"), None, "a profile without one");
    }

    /// A client that declares a batch, to test the default and the forward.
    struct Batching;

    #[async_trait]
    impl ModelClient for Batching {
        async fn complete(&self, _req: ModelRequest) -> Result<ModelResponse, ModelError> {
            Err(ModelError::invalid_request(
                "a test client completes nothing",
            ))
        }

        async fn stream(
            &self,
            _req: ModelRequest,
        ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
            Err(ModelError::invalid_request("a test client streams nothing"))
        }

        fn serves(&self, _model: &str) -> Serves {
            Serves::default().and(crate::MechanismSupport::new(crate::Mechanism::Batch))
        }
    }

    #[test]
    fn a_client_serves_interactive_only_unless_it_says_otherwise_and_arc_forwards_it() {
        let plain: DynModel = Arc::new(MockModel::new());
        assert_eq!(plain.serves("m"), Serves::interactive_only());
        let batching: DynModel = Arc::new(Batching);
        assert!(batching.serves("m").serves(crate::Urgency::Bulk));
        let twice: Arc<DynModel> = Arc::new(batching);
        assert!(twice.serves("m").serves(crate::Urgency::Bulk));
    }

    #[test]
    fn arc_forwards_the_profile() {
        let profile = ModelProfile {
            reasoning_efforts: Some(vec![ReasoningEffort::Low]),
            reasoning_wire: Some(ReasoningWire::ReasoningEffort),
            ..ModelProfile::default()
        };
        let shared: DynModel = Arc::new(Profiled(profile.clone()));
        assert_eq!(shared.profile("m"), Some(&profile));
        assert_eq!(shared.profile("other"), None);
        let twice: Arc<DynModel> = Arc::new(shared);
        assert_eq!(twice.profile("m"), Some(&profile));
        // A client that says nothing has no profile.
        let plain: DynModel = Arc::new(MockModel::new());
        assert_eq!(plain.profile("m"), None);
    }
}
