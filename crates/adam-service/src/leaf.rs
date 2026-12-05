//! The process's own signing leaf (ADR 0109): where it comes from, the value that holds it, the credentials that sign a
//! model call with it, and the readiness route that follows it.
//!
//! - [`LeafConfig`]: `LEAF_SOURCE` (`none`, `issuer` or `files`) and the settings of each source, read by every profile.
//! - [`Signing`]: an `Arc<LeafHolder>` that hands out [`CallSigner`]s. [`Signing::start`] makes the holder and spawns
//!   its renewal; a host binary may give its own [`LeafSource`] ([`Signing::with_source`]).
//! - [`LeafSigned`]: the [`ModelCredentials`] of `MODEL_AUTH=leaf`. Each call's body is signed with the current leaf on the
//!   compact signed wire of `adam-cose-stream`: a single message when the body is at most [`MESSAGE_MAX`] bytes, else a
//!   stream with a `Stream-Header`. A process with no valid leaf sends nothing.
//! - [`with_readiness`]: `GET /readyz`, `503` while no valid leaf is held.
//!
//! The key is made in memory by `adam-leaf`; nothing here writes a key to a file or to the environment, and nothing logs a
//! key, a token or a body.
//!
//! The `CallVerifier` port of an incoming call is not here: it comes with `/rpc`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use adam_cose_stream::{Params, StreamConfig, encode_stream_with};
use adam_leaf::{Backoff, DEFAULT_TOKEN_PATH, Files, Issuer, LeafHolder};
use adam_model::{
    CredentialHeaders, CredentialRequest, InjectedRun, ModelCredentials, ModelError,
    PROMPT_BINDING_HEADER, PROMPT_USER_SIGNATURE_HEADER, Park, RUN_HEADER, Refusal, SignedBody,
};
use async_trait::async_trait;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::SecretString;

pub use adam_leaf::{CallSigner, LeafError, LeafSource};

use crate::ConfigError;

/// The longest body signed as a single message, bytes: above it the call is a stream.
pub const MESSAGE_MAX: usize = 4096;

/// The size of a chunk of a signed stream, bytes.
pub const STREAM_CHUNK: usize = 16 * 1024;

/// How long a signed call stays valid, from the moment it is signed. The model gateway accepts at most 900 s (*verified
/// 2026-12-05*, `max_stream_lifetime` of `adam-request-verify`); a call is sent at once, so a minute is plenty.
pub const CALL_TTL: Duration = Duration::from_secs(60);

/// The audience the deployment's issuer is known by, unless `LEAF_ISSUER_AUDIENCE` says another.
pub const DEFAULT_AUDIENCE: &str = "another-idp";

/// Where the readiness route is served, on the listener of `/healthz`.
pub const READINESS_PATH: &str = "/readyz";

/// The header that carries the head of a signed stream.
pub const STREAM_HEADER: &str = "Stream-Header";

/// Where a process gets its leaf: `LEAF_SOURCE`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LeafConfig {
    /// No leaf: the process signs nothing and its readiness does not depend on one. The default, for a local run.
    #[default]
    None,
    /// The deployment's issuer: a CSR and the pod's projected service-account token (`leaf/v1`).
    Issuer {
        /// `LEAF_ISSUER_URL`: the issuer's in-cluster address.
        url: String,
        /// `LEAF_ISSUER_AUDIENCE`: the issuer's name, the audience of the token.
        audience: String,
        /// `LEAF_TOKEN_PATH`: where the kubelet projects the token.
        token_path: PathBuf,
    },
    /// A chain and a key from files, for tests and for operators with their own tooling.
    Files {
        /// `LEAF_CHAIN_FILE`: a PEM chain, leaf first.
        chain: PathBuf,
        /// `LEAF_KEY_FILE`: the leaf's PKCS#8 key, PEM.
        key: PathBuf,
    },
}

impl LeafConfig {
    /// Read `LEAF_SOURCE` and the settings of its source through `lookup` (`None` = unset; a blank value counts as
    /// unset). Every variable is read whatever the source is, and a setting of another source is a problem, never
    /// ignored. Each problem adds a line to `problems`.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| {
            lookup(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let source = get("LEAF_SOURCE");
        let url = get("LEAF_ISSUER_URL");
        let audience = get("LEAF_ISSUER_AUDIENCE");
        let token_path = get("LEAF_TOKEN_PATH");
        let chain = get("LEAF_CHAIN_FILE");
        let key = get("LEAF_KEY_FILE");
        let mut foreign = |names: &[(&str, bool)], source: &str| {
            for (name, set) in names {
                if *set {
                    problems.push(format!(
                        "{name} does not fit LEAF_SOURCE={source}: unset it or change LEAF_SOURCE"
                    ));
                }
            }
        };
        match source.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("none") => {
                foreign(
                    &[
                        ("LEAF_ISSUER_URL", url.is_some()),
                        ("LEAF_CHAIN_FILE", chain.is_some()),
                        ("LEAF_KEY_FILE", key.is_some()),
                    ],
                    "none",
                );
                Self::None
            }
            Some("issuer") => {
                foreign(
                    &[
                        ("LEAF_CHAIN_FILE", chain.is_some()),
                        ("LEAF_KEY_FILE", key.is_some()),
                    ],
                    "issuer",
                );
                let Some(url) = url else {
                    problems.push("LEAF_ISSUER_URL is required with LEAF_SOURCE=issuer".into());
                    return Self::None;
                };
                match check_issuer_url(&url) {
                    Ok(()) => Self::Issuer {
                        url,
                        audience: audience.unwrap_or_else(|| DEFAULT_AUDIENCE.to_owned()),
                        token_path: PathBuf::from(
                            token_path.unwrap_or_else(|| DEFAULT_TOKEN_PATH.to_owned()),
                        ),
                    },
                    Err(why) => {
                        problems.push(format!("LEAF_ISSUER_URL {why}"));
                        Self::None
                    }
                }
            }
            Some("files") => {
                foreign(&[("LEAF_ISSUER_URL", url.is_some())], "files");
                match (chain, key) {
                    (Some(chain), Some(key)) => Self::Files {
                        chain: PathBuf::from(chain),
                        key: PathBuf::from(key),
                    },
                    (chain, key) => {
                        for (name, value) in [("LEAF_CHAIN_FILE", chain), ("LEAF_KEY_FILE", key)] {
                            if value.is_none() {
                                problems.push(format!("{name} is required with LEAF_SOURCE=files"));
                            }
                        }
                        Self::None
                    }
                }
            }
            Some(_) => {
                problems.push("LEAF_SOURCE must be `none`, `issuer` or `files`".into());
                Self::None
            }
        }
    }

    /// Whether the process holds a leaf of its own: the source is not `none`.
    #[must_use]
    pub fn is_set(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// An issuer's address must be an absolute `http` or `https` URL with a host.
fn check_issuer_url(raw: &str) -> Result<(), &'static str> {
    let parsed = url::Url::parse(raw).map_err(|_| "is not a URL")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("must be an absolute http(s) URL");
    }
    Ok(())
}

/// The process's leaf: a holder that renews it and hands out signers. Cheap to clone; clones share the holder.
#[derive(Clone)]
pub struct Signing {
    holder: Arc<LeafHolder>,
}

impl std::fmt::Debug for Signing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signing")
            .field("ready", &self.holder.ready())
            .finish()
    }
}

impl Signing {
    /// A signing over `holder`, which the caller keeps alive (spawns its `run`, or installs a leaf).
    #[must_use]
    pub fn new(holder: Arc<LeafHolder>) -> Self {
        Self { holder }
    }

    /// Make a holder and keep a leaf in it from `source` for as long as the runtime lives: the task asks at once, then at
    /// two thirds of each leaf's life. Must run inside a tokio runtime.
    #[must_use]
    pub fn with_source(source: Arc<dyn LeafSource>) -> Self {
        let holder = LeafHolder::new();
        tokio::spawn(Arc::clone(&holder).run(source, Backoff::default()));
        Self { holder }
    }

    /// The signing `config` names, started: `None` for `LEAF_SOURCE=none`. Must run inside a tokio runtime.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the source cannot be built (the HTTP client of the issuer).
    pub fn start(config: &LeafConfig) -> Result<Option<Self>, ConfigError> {
        let source: Arc<dyn LeafSource> = match config {
            LeafConfig::None => return Ok(None),
            LeafConfig::Issuer {
                url,
                audience,
                token_path,
            } => Arc::new(
                Issuer::new(url.clone(), audience.clone(), token_path.clone())
                    .map_err(|e| ConfigError::new(vec![format!("LEAF_SOURCE=issuer: {e}")]))?,
            ),
            LeafConfig::Files { chain, key } => Arc::new(Files::new(chain.clone(), key.clone())),
        };
        Ok(Some(Self::with_source(source)))
    }

    /// The holder.
    #[must_use]
    pub fn holder(&self) -> &Arc<LeafHolder> {
        &self.holder
    }

    /// True while a leaf is held and has not ended: the readiness check.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.holder.ready()
    }

    /// A signer over the current leaf.
    ///
    /// # Errors
    ///
    /// [`LeafError::NoLeaf`] before the first leaf, [`LeafError::Expired`] once it ended.
    pub fn signer(&self) -> Result<CallSigner, LeafError> {
        self.holder.signer()
    }
}

/// `GET /readyz` added to `router`: `200` while `signing` holds a valid leaf, `503` before the first leaf and after the
/// last one ended. With no signing the route answers `200`: readiness depends on no leaf. `/healthz` stays liveness.
///
/// The route is added with `Router::route`, after the router's own layers, so it is public like `/healthz` and the
/// router's fallback (and its authentication of every other path) is left as it was.
pub fn with_readiness(router: Router, signing: Option<Signing>) -> Router {
    router.route(
        READINESS_PATH,
        get(move || {
            let ready = signing.as_ref().is_none_or(Signing::ready);
            async move {
                if ready {
                    (StatusCode::OK, "ready")
                } else {
                    (StatusCode::SERVICE_UNAVAILABLE, "no leaf yet")
                }
            }
        }),
    )
}

/// A router with `GET /readyz` alone: [`with_readiness`] over an empty one.
pub fn readiness(signing: Option<Signing>) -> Router {
    with_readiness(Router::new(), signing)
}

/// The credentials of `MODEL_AUTH=leaf`: the body of each call, signed with the current leaf (ADR 0109 decision 5).
///
/// No key and no bearer is sent. The run's id (`X-Run-Id`) and the person's pair (`Prompt-User-Signature`,
/// `Prompt-Binding`) pass through as headers, as they do with the injector. A call is signed again on a retry, with a
/// fresh nonce. A process that holds no valid leaf fails the call and sends nothing.
#[derive(Debug, Clone)]
pub struct LeafSigned {
    signing: Signing,
    ttl: Duration,
}

impl LeafSigned {
    /// Sign with `signing`, each call valid for [`CALL_TTL`].
    #[must_use]
    pub fn new(signing: Signing) -> Self {
        Self {
            signing,
            ttl: CALL_TTL,
        }
    }

    /// The same, each call valid for `ttl` (never past the leaf's end).
    #[must_use]
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }
}

fn unsigned(e: LeafError) -> ModelError {
    ModelError::transient("the process holds no valid leaf: the call is not sent unsigned")
        .with_source(e)
}

fn refused(what: &str) -> ModelError {
    ModelError::invalid_request(format!("the call cannot be signed: {what}"))
}

#[async_trait]
impl ModelCredentials for LeafSigned {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        let signer = self.signing.signer().map_err(unsigned)?;
        let url = url::Url::parse(call.url).map_err(|_| refused("the URL is not a URL"))?;
        let single = call.body.len() <= MESSAGE_MAX;
        let params = Params {
            alg: signer.alg(),
            method: call.method,
            path: url.path(),
            content_type: call.content_type,
            exp: signer.exp(self.ttl),
            config: StreamConfig::new(if single { MESSAGE_MAX } else { STREAM_CHUNK }),
        };
        let mut headers = CredentialHeaders::none();
        if single {
            let message = signer
                .sign_message(&params, call.body)
                .await
                .map_err(unsigned)?;
            headers = headers.with_body(SignedBody::new(message.media_type, message.body));
        } else {
            let encoded = encode_stream_with(
                |to_be_signed: Vec<u8>| std::future::ready(signer.sign(&to_be_signed)),
                signer.kid(),
                CallSigner::nonce().map_err(unsigned)?,
                CallSigner::nonce().map_err(unsigned)?,
                &params,
                call.body,
            )
            .await
            .map_err(unsigned)?;
            headers = headers
                .with(
                    STREAM_HEADER,
                    SecretString::from(URL_SAFE_NO_PAD.encode(&encoded.header)),
                )
                .with_body(SignedBody::new(encoded.media_type, encoded.body));
        }
        if let Some(run) = call.run.filter(|run| !run.is_empty()) {
            headers = headers.with(RUN_HEADER, SecretString::from(run.to_owned()));
        }
        if let Some(prompt) = call.prompt_statement {
            headers = headers
                .with(
                    PROMPT_USER_SIGNATURE_HEADER,
                    SecretString::from(prompt.user().to_owned()),
                )
                .with(
                    PROMPT_BINDING_HEADER,
                    SecretString::from(prompt.binding().to_owned()),
                );
        }
        Ok(headers)
    }

    /// The gateway that checks the leaf's signature refuses as it refuses the injector's calls: `missing_identity` and
    /// `signature_refused` park the run on a timer, `prompt_expired` until the person writes again.
    fn parks(&self, refusal: &Refusal) -> Park {
        InjectedRun::new().parks(refusal)
    }
}
