//! What each OpenAI-compatible provider offers, as data, and a client that serves no more than that
//! (ADR 0098, slice D6: DeepInfra, OpenRouter and Together).
//!
//! A client says what it **can do** ([`ModelClient::serves`]); a provider says what it **offers**
//! ([`ProviderOffers`]); what a call may use is the intersection. [`ProviderOffers::restrict`] is
//! that intersection, and [`ProviderClient`] applies it to any client, so [`serves`] never claims
//! an endpoint or a mechanism the provider lacks and [`resolve`](crate::resolve) refuses it here
//! instead of the provider refusing it with a 404.
//!
//! Everything a provider says is a table of [`Offer`]s ([`Provider::offers`]): the wires
//! (endpoints) a mechanism works on, its window and caps, what the provider keeps, and, for a
//! mechanism that is offered for some models only, the models. **A model is a row of a table,
//! never a branch of code**: Together's batch discount covers the models its page lists, and the
//! list is [`TOGETHER`]'s `models`.
//!
//! The facts below are the providers' own documentation, read on **2026-12-03**. Each [`Offer`]
//! carries its [`Source`]; what could not be verified is listed in
//! [`ProviderOffers::not_declared`] and is **not served**: a provider that changes its terms is a
//! one-place edit here.
//!
//! [`serves`]: ModelClient::serves

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;

use crate::{
    InputModalities, Mechanism, MechanismSupport, ModelClient, ModelDelta, ModelError, ModelJobs,
    ModelProfile, ModelRequest, ModelResponse, Retention, Serves, Wire,
};

/// A provider adam knows the offers of. Closed on purpose: a new provider must fail to compile in
/// every host that matches on it, and gets its table in [`Provider::offers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    /// DeepInfra, `https://api.deepinfra.com/v1/openai`.
    DeepInfra,
    /// OpenRouter, `https://openrouter.ai/api/v1`.
    OpenRouter,
    /// Together AI, `https://api.together.ai/v1`.
    Together,
}

impl Provider {
    /// Every provider.
    pub const ALL: [Self; 3] = [Self::DeepInfra, Self::OpenRouter, Self::Together];

    /// The word a setting (`MODEL_PROVIDER`) and a log spell it with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeepInfra => "deepinfra",
            Self::OpenRouter => "openrouter",
            Self::Together => "together",
        }
    }

    /// Read a word of `MODEL_PROVIDER`, in any letter case; `None` for anything else.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "deepinfra" => Some(Self::DeepInfra),
            "openrouter" => Some(Self::OpenRouter),
            "together" => Some(Self::Together),
            _ => None,
        }
    }

    /// What the provider offers.
    #[must_use]
    pub const fn offers(self) -> &'static ProviderOffers {
        match self {
            Self::DeepInfra => &DEEPINFRA,
            Self::OpenRouter => &OPENROUTER,
            Self::Together => &TOGETHER,
        }
    }
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whose request shape a mechanism of a provider uses. Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Api {
    /// The shape adam's OpenAI-compatible clients already send (a `service_tier` member, the OpenAI
    /// files-and-batches flow): a client that declares the mechanism can use it here.
    Compatible,
    /// The provider's **own** API (Together's batch, OpenRouter's inline batch). No client speaks
    /// it yet, so [`ProviderOffers::restrict`] never serves it, and a setting that would send the
    /// OpenAI shape to it is refused at startup.
    Own,
}

/// Where a fact comes from: the provider's page and the day it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    /// The page.
    pub url: &'static str,
    /// The day it was read, `YYYY-MM-DD`.
    pub verified: &'static str,
}

/// One mechanism of one provider: where it works and its limits. A row of a table, in
/// [`ProviderOffers::offers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// The mechanism. [`Mechanism::Stream`] is the provider's ordinary endpoint, so its wires are the
    /// wires the provider speaks at all.
    pub mechanism: Mechanism,
    /// The wires (endpoints) the mechanism works on. Never empty: a provider names its endpoints.
    pub wires: &'static [Wire],
    /// Whose request shape it uses.
    pub api: Api,
    /// The models the mechanism is offered for, `None` for every model. For a batch whose discount
    /// covers listed models, the list is here and nowhere in code.
    pub models: Option<&'static [&'static str]>,
    /// For [`Mechanism::Tier`]: the words the provider accepts as `service_tier`.
    pub tiers: &'static [&'static str],
    /// The longest the provider takes, `None` when it states none.
    pub window: Option<Duration>,
    /// The most requests of one job, when the provider caps it.
    pub max_requests: Option<u64>,
    /// The most bytes of one job, when the provider caps it.
    pub max_bytes: Option<u64>,
    /// What the provider keeps.
    pub retention: Retention,
    /// Where the row comes from.
    pub source: Source,
}

impl Offer {
    /// Whether the offer covers `model`.
    #[must_use]
    pub fn covers(&self, model: &str) -> bool {
        self.models.is_none_or(|models| models.contains(&model))
    }
}

/// What one provider offers: a table of [`Offer`]s, and what was looked for and **not** found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderOffers {
    /// Which provider.
    pub provider: Provider,
    /// Its mechanisms.
    pub offers: &'static [Offer],
    /// What is not declared, each with the reason (not documented, or *unverified*). Not served.
    pub not_declared: &'static [&'static str],
}

impl ProviderOffers {
    /// The offer of `mechanism` that works on `wire` and covers `model`, whoever's API it speaks.
    #[must_use]
    pub fn offered(&self, mechanism: Mechanism, wire: Wire, model: &str) -> Option<&Offer> {
        self.offers
            .iter()
            .find(|o| o.mechanism == mechanism && o.wires.contains(&wire) && o.covers(model))
    }

    /// The wires the provider speaks: those of its [`Mechanism::Stream`] offer.
    #[must_use]
    pub fn wires(&self) -> Vec<Wire> {
        self.offers
            .iter()
            .filter(|o| o.mechanism == Mechanism::Stream)
            .flat_map(|o| o.wires.iter().copied())
            .collect()
    }

    /// Why `mechanism` cannot be turned on for a client of `wire` (for any model), or `None` when
    /// some offer in adam's own request shape ([`Api::Compatible`]) works there. The text is what a
    /// startup problem says.
    #[must_use]
    pub fn refusal(&self, mechanism: Mechanism, wire: Wire) -> Option<String> {
        let name = self.provider;
        let mut rows = self.offers.iter().filter(|o| o.mechanism == mechanism);
        let usable = rows
            .clone()
            .any(|o| o.api == Api::Compatible && o.wires.contains(&wire));
        if usable {
            return None;
        }
        Some(match rows.next() {
            None => format!(
                "{name} declares no `{mechanism}` mechanism (not documented, or unverified): leave it off or unset MODEL_PROVIDER"
            ),
            Some(row) if rows.any(|o| o.api == Api::Compatible) || row.api == Api::Compatible => {
                format!(
                    "{name} offers `{mechanism}` on {} only, not on the `{wire}` wire: set MODEL_WIRE accordingly or unset MODEL_PROVIDER",
                    wire_list(self, mechanism),
                )
            }
            Some(_) => format!(
                "{name}'s `{mechanism}` is its own API, not the OpenAI shape this client sends, and no client for it is built: leave it off or unset MODEL_PROVIDER"
            ),
        })
    }

    /// Whether `word` is a `service_tier` the provider accepts on `wire`.
    #[must_use]
    pub fn accepts_tier(&self, wire: Wire, word: &str) -> bool {
        self.offers.iter().any(|o| {
            o.mechanism == Mechanism::Tier
                && o.api == Api::Compatible
                && o.wires.contains(&wire)
                && o.tiers.iter().any(|t| t.eq_ignore_ascii_case(word))
        })
    }

    /// The mechanisms of `serves` that the provider offers, for a client of `wire` and `model`:
    /// each with the provider's own window, caps and retention where it states them, and on the one
    /// wire of the client. A mechanism the provider lacks, offers for other models or wires only,
    /// or offers in its own API ([`Api::Own`]) is dropped. [`Mechanism::OffPeak`] is the
    /// deployment's and passes untouched. A client of a wire the provider does not speak serves
    /// nothing, so [`resolve`](crate::resolve) refuses every call it is asked about.
    #[must_use]
    pub fn restrict(&self, serves: &Serves, wire: Wire, model: &str) -> Serves {
        Serves::only(
            serves
                .all()
                .iter()
                .filter_map(|support| self.restrict_one(support, wire, model)),
        )
    }

    fn restrict_one(
        &self,
        support: &MechanismSupport,
        wire: Wire,
        model: &str,
    ) -> Option<MechanismSupport> {
        if support.mechanism == Mechanism::OffPeak {
            return Some(support.clone());
        }
        if !support.serves_wire(wire) {
            return None;
        }
        let offer = self
            .offered(support.mechanism, wire, model)
            .filter(|o| o.api == Api::Compatible)?;
        let mut out = support.clone();
        out.wires = vec![wire];
        out.window = offer.window.or(support.window);
        out.max_requests = offer.max_requests.or(support.max_requests);
        out.max_bytes = offer.max_bytes.or(support.max_bytes);
        out.retention = offer.retention;
        Some(out)
    }
}

fn wire_list(offers: &ProviderOffers, mechanism: Mechanism) -> String {
    let mut words: Vec<&str> = offers
        .offers
        .iter()
        .filter(|o| o.mechanism == mechanism && o.api == Api::Compatible)
        .flat_map(|o| o.wires.iter().map(|w| w.as_str()))
        .collect();
    words.dedup();
    format!("the `{}` wire", words.join("`, `"))
}

const DAY: Duration = Duration::from_secs(24 * 3600);
const MB: u64 = 1_000_000;

/// DeepInfra. Read 2026-12-03.
///
/// * Chat Completions at `https://api.deepinfra.com/v1/openai` ([chat overview](https://docs.deepinfra.com/chat/overview)).
///   *Not declared*: the Responses wire. The same page says "Clients that speak the OpenAI Responses
///   API use the Responses API at the same base URL" in one sentence, with no endpoint reference or
///   example, and the batch pages list `/v1/chat/completions`, `/v1/completions` and
///   `/v1/embeddings` only ("Other OpenAI batch endpoints are not yet supported and are rejected
///   at validation"): *unverified*, so a client of that wire is refused.
/// * Flex: `service_tier: "flex"` on `/v1/chat/completions` and `/v1/completions`, 0.8x the price,
///   waits up to 10 minutes for capacity, then runs or answers `429` (not billed); a model without
///   flex is served at the standard tier and price ([post](https://deepinfra.com/blog/flex-service-tier)).
///   The post says nothing of retention: declared as nothing kept, *unverified*.
/// * Batch: OpenAI-style files and batches, `24h` only, 20% below real time, 50,000 lines or 200 MB
///   per file, 100 concurrent batches ([introduction](https://docs.deepinfra.com/batch/introduction));
///   output and error files expire 30 days after creation unless `output_expires_after` says
///   otherwise ([endpoints](https://docs.deepinfra.com/batch/batch-endpoints)). Its endpoints are
///   chat completions, completions and embeddings, so **no Responses wire**. `OpenAiCompatible::with_batch` speaks that flow on the chat
///   wire (slice D12): `/v1/chat/completions` lines, `endpoint` the same; the upload at `/files` is
///   *unverified* (the endpoints page documents `POST /v1/openai/batches` only).
pub static DEEPINFRA: ProviderOffers = ProviderOffers {
    provider: Provider::DeepInfra,
    offers: &[
        Offer {
            mechanism: Mechanism::Stream,
            wires: &[Wire::Chat],
            api: Api::Compatible,
            models: None,
            tiers: &[],
            window: None,
            max_requests: None,
            max_bytes: None,
            retention: Retention::None,
            source: Source {
                url: "https://docs.deepinfra.com/chat/overview",
                verified: "2026-12-03",
            },
        },
        Offer {
            mechanism: Mechanism::Tier,
            wires: &[Wire::Chat],
            api: Api::Compatible,
            models: None,
            tiers: &["flex"],
            window: Some(Duration::from_secs(10 * 60)),
            max_requests: None,
            max_bytes: None,
            retention: Retention::None,
            source: Source {
                url: "https://deepinfra.com/blog/flex-service-tier",
                verified: "2026-12-03",
            },
        },
        Offer {
            mechanism: Mechanism::Batch,
            wires: &[Wire::Chat],
            api: Api::Compatible,
            models: None,
            tiers: &[],
            window: Some(DAY),
            max_requests: Some(50_000),
            max_bytes: Some(200 * MB),
            retention: Retention::Days(30),
            source: Source {
                url: "https://docs.deepinfra.com/batch/introduction",
                verified: "2026-12-03",
            },
        },
    ],
    not_declared: &[
        "the Responses wire (one sentence in the chat overview, no endpoint reference; the batch endpoints exclude it): unverified",
        "the Anthropic Messages wire: not documented",
        "background mode: not documented",
        "a service tier other than flex (spot is Fireworks's): not documented",
    ],
};

/// OpenRouter. Read 2026-12-03.
///
/// * `POST /api/v1/responses` and `POST /api/v1/chat/completions`
///   ([API overview](https://openrouter.ai/docs/api-reference/overview): "OpenRouter supports two
///   request shapes"). *Not declared*: the Messages wire. The batch page lists `/v1/messages`, the
///   overview does not: *unverified*.
/// * Batch: its **own** API, requests inline, one endpoint per batch (`/v1/chat/completions`,
///   `/v1/responses`, `/v1/messages`, `/v1/embeddings`), `24h` "the only accepted value", no
///   streaming, artifacts kept 30 days. No discount of its own: "you pay the price of the provider
///   that runs the batch" ([batch quickstart](https://openrouter.ai/docs/projects/docs/batch-quickstart)),
///   so no price is a number in code. The page names a 200 MB request limit and points to another
///   page for the per-batch numbers: no cap declared.
/// * *Not declared*: a service tier (`service_tier` appears only in a sample response) and
///   background mode: not documented.
pub static OPENROUTER: ProviderOffers = ProviderOffers {
    provider: Provider::OpenRouter,
    offers: &[
        Offer {
            mechanism: Mechanism::Stream,
            wires: &[Wire::Chat, Wire::Responses],
            api: Api::Compatible,
            models: None,
            tiers: &[],
            window: None,
            max_requests: None,
            max_bytes: None,
            retention: Retention::None,
            source: Source {
                url: "https://openrouter.ai/docs/api-reference/overview",
                verified: "2026-12-03",
            },
        },
        Offer {
            mechanism: Mechanism::Batch,
            wires: &[Wire::Chat, Wire::Responses],
            api: Api::Own,
            models: None,
            tiers: &[],
            window: Some(DAY),
            max_requests: None,
            max_bytes: None,
            retention: Retention::Days(30),
            source: Source {
                url: "https://openrouter.ai/docs/projects/docs/batch-quickstart",
                verified: "2026-12-03",
            },
        },
    ],
    not_declared: &[
        "the Anthropic Messages wire (listed by the batch page, not by the API overview): unverified",
        "a service tier (not documented as a request parameter)",
        "background mode: not documented",
        "per-batch caps: the page points elsewhere",
    ],
};

/// The models the discount of Together's batch covers: the models its batch page lists,
/// *verified 2026-12-03* ([batch inference](https://docs.together.ai/docs/batch-inference): "Selected
/// serverless models run at 50% off batch rates"). Both are audio models served on
/// `/v1/audio/transcriptions`, not chat models, so no chat-wire call matches today; a model the page
/// lists later is one more string here. ADR 0098 read one model on 2026-11-29; the page lists two.
pub const TOGETHER_BATCH_MODELS: &[&str] =
    &["openai/whisper-large-v3", "nvidia/parakeet-tdt-0.6b-v3"];

/// Together. Read 2026-12-03.
///
/// * `/v1/chat/completions` and `/v1/responses` ([OpenAI compatibility](https://docs.together.ai/docs/openai-api-compatibility)).
///   `service_tier` "is accepted but ignored": *not declared* as a tier. The same page says "The
///   OpenAI-shaped Batch API and Files API are not exposed through `/v1`".
/// * Batch: its **own** API, a JSONL file per batch of one model, `24h` best effort, 50,000
///   requests, 100 MB per file, files kept 7 days; the discount (50%) covers
///   [`TOGETHER_BATCH_MODELS`] and other models run at standard rates
///   ([batch inference](https://docs.together.ai/docs/batch-inference)). A batch with no discount
///   is a day's wait for nothing, so the offer covers the listed models only.
/// * *Not declared*: background mode, a service tier: not documented.
pub static TOGETHER: ProviderOffers = ProviderOffers {
    provider: Provider::Together,
    offers: &[
        Offer {
            mechanism: Mechanism::Stream,
            wires: &[Wire::Chat, Wire::Responses],
            api: Api::Compatible,
            models: None,
            tiers: &[],
            window: None,
            max_requests: None,
            max_bytes: None,
            retention: Retention::None,
            source: Source {
                url: "https://docs.together.ai/docs/openai-api-compatibility",
                verified: "2026-12-03",
            },
        },
        Offer {
            mechanism: Mechanism::Batch,
            wires: &[Wire::Chat],
            api: Api::Own,
            models: Some(TOGETHER_BATCH_MODELS),
            tiers: &[],
            window: Some(DAY),
            max_requests: Some(50_000),
            max_bytes: Some(100 * MB),
            retention: Retention::Days(7),
            source: Source {
                url: "https://docs.together.ai/docs/batch-inference",
                verified: "2026-12-03",
            },
        },
    ],
    not_declared: &[
        "the Anthropic Messages wire: not documented",
        "a service tier (`service_tier` is accepted but ignored)",
        "background mode: not documented",
        "the OpenAI-shaped Batch and Files API (not exposed through /v1)",
        "a batch for a model the batch page does not list (standard rates: no discount)",
    ],
};

/// A client that serves no more than its provider offers: [`ProviderOffers::restrict`] over what
/// the wrapped client declares. Every call goes to the wrapped client unchanged.
///
/// Wrap it **inside** an [`OffPeakClient`](crate::OffPeakClient): the off-peak hours are the
/// deployment's, not the provider's, and pass through either way.
pub struct ProviderClient<C> {
    inner: C,
    offers: &'static ProviderOffers,
}

impl<C> ProviderClient<C> {
    /// `inner`, serving what `provider` offers.
    pub fn new(inner: C, provider: Provider) -> Self {
        Self::with_offers(inner, provider.offers())
    }

    /// `inner`, serving what `offers` says: a host with a provider of its own, or a test.
    pub fn with_offers(inner: C, offers: &'static ProviderOffers) -> Self {
        Self { inner, offers }
    }
}

#[async_trait]
impl<C: ModelClient> ModelClient for ProviderClient<C> {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.inner.complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.inner.stream(req).await
    }

    fn wire(&self) -> Wire {
        self.inner.wire()
    }

    fn endpoint(&self) -> Option<&str> {
        self.inner.endpoint()
    }

    fn provider(&self) -> Option<&str> {
        self.inner.provider()
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        self.inner.context_window(model)
    }

    fn input_modalities(&self, model: &str) -> InputModalities {
        self.inner.input_modalities(model)
    }

    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        self.inner.profile(model)
    }

    fn serves(&self, model: &str) -> Serves {
        self.offers
            .restrict(&self.inner.serves(model), self.inner.wire(), model)
    }

    fn jobs(&self) -> Option<&dyn ModelJobs> {
        self.inner.jobs()
    }
}

impl<C> std::fmt::Debug for ProviderClient<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderClient")
            .field("provider", &self.offers.provider)
            .finish_non_exhaustive()
    }
}

/// The wrapper over a shared client, as the configuration builds it.
impl ProviderClient<Arc<dyn ModelClient>> {
    /// `inner` shared, serving what `provider` offers.
    #[must_use]
    pub fn shared(inner: Arc<dyn ModelClient>, provider: Provider) -> Arc<dyn ModelClient> {
        Arc::new(Self::new(inner, provider))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Classify, ErrorClass, Fallback, Urgency, UrgencyPolicy, resolve};

    /// A client that only declares: the wire it speaks and what it serves.
    struct Declares(Wire, Serves);

    #[async_trait]
    impl ModelClient for Declares {
        async fn complete(&self, _req: ModelRequest) -> Result<ModelResponse, ModelError> {
            Err(ModelError::unsupported("a declaration only"))
        }

        async fn stream(
            &self,
            _req: ModelRequest,
        ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
            Err(ModelError::unsupported("a declaration only"))
        }

        fn wire(&self) -> Wire {
            self.0
        }

        fn serves(&self, _model: &str) -> Serves {
            self.1.clone()
        }
    }

    /// A client of `wire` that declares every mechanism a client may: what the provider offers is
    /// then exactly what survives.
    fn everything(wire: Wire) -> Serves {
        Serves::default()
            .and(MechanismSupport::new(Mechanism::Tier).on_wires([wire]))
            .and(
                MechanismSupport::new(Mechanism::Background)
                    .on_wires([wire])
                    .retaining(Retention::Temporary),
            )
            .and(
                MechanismSupport::new(Mechanism::Batch)
                    .on_wires([wire])
                    .retaining(Retention::Days(30)),
            )
    }

    fn words(serves: &Serves) -> Vec<&'static str> {
        serves.all().iter().map(|s| s.mechanism.as_str()).collect()
    }

    fn fail() -> UrgencyPolicy {
        UrgencyPolicy {
            fallback: Fallback::Fail,
            ..UrgencyPolicy::default()
        }
    }

    #[test]
    fn the_words_round_trip_and_every_provider_has_its_table() {
        for provider in Provider::ALL {
            assert_eq!(Provider::parse(provider.as_str()), Some(provider));
            assert_eq!(
                Provider::parse(&provider.as_str().to_uppercase()),
                Some(provider)
            );
            assert_eq!(provider.offers().provider, provider);
        }
        assert_eq!(Provider::parse("openai"), None);
        assert_eq!(Provider::parse(""), None);
    }

    /// Rule 9: every row names its page and the day it was read; every provider says what it left
    /// out.
    #[test]
    fn every_row_has_its_source_and_every_provider_its_gaps() {
        for provider in Provider::ALL {
            let offers = provider.offers();
            assert!(!offers.not_declared.is_empty(), "{provider}");
            assert!(
                offers
                    .offers
                    .iter()
                    .any(|o| o.mechanism == Mechanism::Stream),
                "{provider} speaks at least one wire"
            );
            for offer in offers.offers {
                assert!(!offer.wires.is_empty(), "{provider} {}", offer.mechanism);
                assert!(offer.source.url.starts_with("https://"), "{provider}");
                let day = offer.source.verified.as_bytes();
                assert!(
                    day.len() == 10 && day[4] == b'-' && day[7] == b'-',
                    "{provider} {}: {}",
                    offer.mechanism,
                    offer.source.verified
                );
                assert_eq!(
                    offer.mechanism == Mechanism::Tier,
                    !offer.tiers.is_empty(),
                    "{provider}: tier words belong to the tier row alone"
                );
            }
        }
    }

    #[test]
    fn deepinfra_serves_the_chat_wire_with_flex_and_a_batch_and_no_responses() {
        let offers = Provider::DeepInfra.offers();
        let serves = offers.restrict(&everything(Wire::Chat), Wire::Chat, "m");
        // Background is not DeepInfra's: dropped. The rest carry DeepInfra's own limits.
        assert_eq!(words(&serves), ["stream", "tier", "batch"]);
        let tier = serves.at(Urgency::Deferred).next().expect("tier");
        assert_eq!(tier.window, Some(Duration::from_secs(600)));
        assert_eq!(tier.wires, [Wire::Chat]);
        assert_eq!(tier.retention, Retention::None);
        let batch = serves.at(Urgency::Bulk).next().expect("batch");
        assert_eq!(batch.window, Some(DAY));
        assert_eq!(batch.max_requests, Some(50_000));
        assert_eq!(batch.max_bytes, Some(200_000_000));
        assert_eq!(batch.retention, Retention::Days(30));
        assert!(batch.serves_wire(Wire::Chat) && !batch.serves_wire(Wire::Responses));
        assert_eq!(offers.wires(), [Wire::Chat]);
        assert!(offers.accepts_tier(Wire::Chat, "flex"));
        assert!(!offers.accepts_tier(Wire::Chat, "spot"));
        assert!(!offers.accepts_tier(Wire::Responses, "flex"));
        // What resolve does with it: a bulk call gets the batch, a deferred call the tier.
        let policy = UrgencyPolicy::default();
        assert_eq!(
            resolve(Urgency::Bulk, &serves, &policy)
                .expect("bulk")
                .mechanism(),
            Mechanism::Batch
        );
        assert_eq!(
            resolve(Urgency::Deferred, &serves, &policy)
                .expect("deferred")
                .mechanism(),
            Mechanism::Tier
        );
    }

    /// The gate of the slice: `/v1/responses` is refused at `resolve`, not by the provider.
    #[test]
    fn deepinfra_refuses_the_responses_wire_at_resolve() {
        let offers = Provider::DeepInfra.offers();
        let serves = offers.restrict(&everything(Wire::Responses), Wire::Responses, "m");
        assert!(serves.all().is_empty(), "{:?}", words(&serves));
        for urgency in Urgency::ALL.into_iter().skip(1) {
            for policy in [fail(), UrgencyPolicy::default()] {
                let refused = resolve(urgency, &serves, &policy).expect_err("refused");
                assert_eq!(refused.class(), ErrorClass::Unsupported, "{urgency}");
            }
        }
        // Through the client, the way the loop asks.
        let client = ProviderClient::new(
            Declares(Wire::Responses, everything(Wire::Responses)),
            Provider::DeepInfra,
        );
        let refused = resolve(Urgency::Bulk, &client.serves("m"), &fail()).expect_err("refused");
        assert_eq!(refused.class(), ErrorClass::Unsupported);
        // The reason for a setting is the provider's: both of the responses-wire features.
        let why = offers
            .refusal(Mechanism::Stream, Wire::Responses)
            .expect("refused");
        assert!(
            why.contains("deepinfra") && why.contains("`chat` wire"),
            "{why}"
        );
        assert!(offers.refusal(Mechanism::Stream, Wire::Chat).is_none());
        assert!(offers.refusal(Mechanism::Batch, Wire::Responses).is_some());
    }

    #[test]
    fn deepinfra_declares_no_background_and_says_so() {
        let offers = Provider::DeepInfra.offers();
        let why = offers
            .refusal(Mechanism::Background, Wire::Chat)
            .expect("refused");
        assert!(why.contains("declares no `background`"), "{why}");
    }

    #[test]
    fn openrouter_serves_chat_and_responses_streams_and_no_batch_yet() {
        let offers = Provider::OpenRouter.offers();
        assert_eq!(offers.wires(), [Wire::Chat, Wire::Responses]);
        for wire in [Wire::Chat, Wire::Responses] {
            let serves = offers.restrict(&everything(wire), wire, "m");
            // Its batch is its own inline API, which no client speaks: not served, not claimed.
            assert_eq!(words(&serves), ["stream"], "{wire}");
            assert!(offers.offered(Mechanism::Batch, wire, "m").is_some());
            let why = offers.refusal(Mechanism::Batch, wire).expect("refused");
            assert!(why.contains("its own API"), "{why}");
            assert!(offers.refusal(Mechanism::Tier, wire).is_some());
            assert!(!offers.accepts_tier(wire, "flex"));
        }
        // The Messages wire is not declared: nothing is served on it.
        assert!(
            offers
                .restrict(&everything(Wire::Anthropic), Wire::Anthropic, "m")
                .all()
                .is_empty()
        );
        // The batch has no price of its own: no number is declared.
        let batch = offers
            .offered(Mechanism::Batch, Wire::Chat, "m")
            .expect("batch");
        assert_eq!(batch.window, Some(DAY));
        assert_eq!(batch.retention, Retention::Days(30));
    }

    #[test]
    fn together_serves_chat_and_responses_streams_and_its_batch_is_for_listed_models() {
        let offers = Provider::Together.offers();
        assert_eq!(offers.wires(), [Wire::Chat, Wire::Responses]);
        for wire in [Wire::Chat, Wire::Responses] {
            let serves = offers.restrict(&everything(wire), wire, "meta/llama");
            assert_eq!(words(&serves), ["stream"], "{wire}");
        }
        assert!(!offers.accepts_tier(Wire::Chat, "flex"));
        // The batch exists for the listed models only, in its own API: offered, not served.
        for model in TOGETHER_BATCH_MODELS {
            let batch = offers
                .offered(Mechanism::Batch, Wire::Chat, model)
                .expect("listed");
            assert_eq!(batch.retention, Retention::Days(7));
            assert_eq!(batch.max_requests, Some(50_000));
            assert_eq!(batch.max_bytes, Some(100_000_000));
            assert_eq!(batch.api, Api::Own);
            let serves = offers.restrict(&everything(Wire::Chat), Wire::Chat, model);
            assert_eq!(words(&serves), ["stream"], "{model}: own API, not served");
        }
        assert!(
            offers
                .offered(Mechanism::Batch, Wire::Chat, "meta/llama")
                .is_none()
        );
        assert!(
            offers
                .offered(Mechanism::Batch, Wire::Responses, TOGETHER_BATCH_MODELS[0])
                .is_none()
        );
    }

    /// The gate of the slice: a model is a row of a table. Swap the table and the answer follows,
    /// with no code changed.
    #[test]
    fn togethers_listed_models_are_data_that_drives_what_is_served() {
        static LISTED: &[&str] = &["acme/chat-small"];
        static OTHER: ProviderOffers = ProviderOffers {
            provider: Provider::Together,
            offers: &[
                Offer {
                    mechanism: Mechanism::Stream,
                    wires: &[Wire::Chat],
                    api: Api::Compatible,
                    models: None,
                    tiers: &[],
                    window: None,
                    max_requests: None,
                    max_bytes: None,
                    retention: Retention::None,
                    source: Source {
                        url: "https://example.test/a",
                        verified: "2026-12-03",
                    },
                },
                // The same row as Together's batch, in the shape a client speaks, for another model.
                Offer {
                    mechanism: Mechanism::Batch,
                    wires: &[Wire::Chat],
                    api: Api::Compatible,
                    models: Some(LISTED),
                    tiers: &[],
                    window: Some(DAY),
                    max_requests: Some(7),
                    max_bytes: None,
                    retention: Retention::Days(7),
                    source: Source {
                        url: "https://example.test/b",
                        verified: "2026-12-03",
                    },
                },
            ],
            not_declared: &["everything else"],
        };
        let client = |model: &str| {
            ProviderClient::with_offers(Declares(Wire::Chat, everything(Wire::Chat)), &OTHER)
                .serves(model)
        };
        let listed = client("acme/chat-small");
        assert_eq!(words(&listed), ["stream", "batch"]);
        assert_eq!(
            listed.at(Urgency::Bulk).next().expect("batch").max_requests,
            Some(7)
        );
        assert_eq!(words(&client("acme/chat-large")), ["stream"]);
        // And Together's own list is the constant, nothing else.
        assert_eq!(
            TOGETHER.offers.iter().find_map(|o| o.models),
            Some(TOGETHER_BATCH_MODELS)
        );
    }

    #[test]
    fn off_peak_is_the_deployments_and_passes_through() {
        let hours = crate::PeakHours::parse("Mon-Fri 01:00-04:00 UTC").expect("hours");
        let serves = everything(Wire::Responses)
            .and(MechanismSupport::new(Mechanism::OffPeak).with_peak_hours(hours));
        let kept = Provider::OpenRouter
            .offers()
            .restrict(&serves, Wire::Responses, "m");
        assert_eq!(words(&kept), ["stream", "off_peak"]);
        // On a wire the provider does not speak, off-peak is all that is left, and it is the
        // deployment's own declaration.
        let kept = Provider::DeepInfra
            .offers()
            .restrict(&serves, Wire::Responses, "m");
        assert_eq!(words(&kept), ["off_peak"]);
    }

    #[test]
    fn a_client_that_declared_less_is_never_given_more() {
        let only_stream = Serves::default();
        for provider in Provider::ALL {
            let serves = provider.offers().restrict(&only_stream, Wire::Chat, "m");
            assert_eq!(words(&serves), ["stream"], "{provider}");
        }
    }
}
