//! The check of an incoming call on `/rpc`, and who the user is (ADR 0108 and 0110): where the identity provider's records are
//! read from, and the rule of `identity.mode`.
//!
//! - [`VerifyConfig`]: `VERIFY_REDIS_URL` and its settings, shared by both profiles. Unset, the process serves no `/rpc`.
//! - [`IdentityConfig`]: `IDENTITY_MODE`, `IDENTITY_PROMPT_AUDIENCE` and `IDENTITY_AGENT_NAMES`.
//!
//! The Redis user of the agent reads the identity provider's records and deny lists (`VERIFY_RECORDS_PREFIX`) and writes only
//! its own replay claims and rate counters (`VERIFY_REPLAY_PREFIX`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use adam_a2a::{IdentityMode, IdentityPolicy, RequestVerifier};
use adam_request_verify::cose::Key;
use adam_request_verify::ports::SystemClock;
use adam_request_verify::redis_store::RedisStore;
use adam_request_verify::verify::{Limits, Verifier};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::{ExposeSecret, SecretString};

use crate::config::{not_blank, parse_file, parse_flag};

/// The prefix of the identity provider's records and deny lists, unless `VERIFY_RECORDS_PREFIX` says another: the edge's.
pub const DEFAULT_RECORDS_PREFIX: &str = "edge:";

/// Install `aws-lc-rs` as the process's default rustls provider unless one is installed. The Redis client builds its TLS configuration
/// from the default and panics without one.
pub(crate) fn install_default_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Another thread may install one between the check and here: then theirs stays.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

/// How long the store may take to answer, and to connect.
pub const STORE_TIMEOUT: Duration = Duration::from_secs(2);

/// The most seal keys: the identity provider's old and new key while it rotates.
const MAX_IDP_KEYS: usize = 4;

/// `VERIFY_REDIS_URL` and the settings that go with it: where a call's signature is checked against.
#[derive(Clone)]
pub struct VerifyConfig {
    /// `VERIFY_REDIS_URL`: the identity provider's Redis (`redis://`, or `rediss://` over TLS).
    pub redis_url: SecretString,
    /// `VERIFY_REDIS_CLUSTER`: the URL is a seed node of a Redis cluster.
    pub cluster: bool,
    /// `VERIFY_REDIS_CA_FILE`: the PEM CA of a `rediss://` server under a private CA.
    pub ca_file: Option<PathBuf>,
    /// `VERIFY_RECORDS_PREFIX`: where the identity provider writes (default [`DEFAULT_RECORDS_PREFIX`]).
    pub records_prefix: String,
    /// `VERIFY_REPLAY_PREFIX`: where this process writes its replay claims and counters. `None`: `agent:<name>:`.
    pub replay_prefix: Option<String>,
    /// `VERIFY_IDP_KEY`: the Ed25519 public keys that seal the records, 32 bytes each. The first is the current one.
    pub idp_keys: Vec<Vec<u8>>,
}

impl std::fmt::Debug for VerifyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifyConfig")
            .field("redis_url", &"[REDACTED]")
            .field("cluster", &self.cluster)
            .field("ca_file", &self.ca_file)
            .field("records_prefix", &self.records_prefix)
            .field("replay_prefix", &self.replay_prefix)
            .field("idp_keys", &self.idp_keys.len())
            .finish()
    }
}

/// `IDENTITY_MODE` and `IDENTITY_PROMPT_AUDIENCE` (ADR 0110).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityConfig {
    /// `IDENTITY_MODE`: `stamp` (the default) or `envelope`.
    pub mode: IdentityMode,
    /// `IDENTITY_PROMPT_AUDIENCE`: what a person's envelope names: the API origin their device signed for. Required with
    /// `envelope`; without it, a call of an in-house agent (which is checked as an envelope call) is refused.
    pub prompt_audience: Option<String>,
    /// `IDENTITY_AGENT_NAMES`: the names an envelope's binding may carry as its `agent`: the id the orchestrator knows this
    /// agent by. Empty: the card's name.
    pub agent_names: Vec<String>,
}

impl Default for IdentityConfig {
    fn default() -> Self {
        Self {
            mode: IdentityMode::Stamp,
            prompt_audience: None,
            agent_names: Vec::new(),
        }
    }
}

/// What `/rpc` is served with: the check, and the rule.
#[derive(Clone, Debug, Default)]
pub struct RpcConfig {
    /// `VERIFY_REDIS_URL` and its settings. `None`: no `/rpc`.
    pub verify: Option<VerifyConfig>,
    /// `IDENTITY_MODE` and `IDENTITY_PROMPT_AUDIENCE`.
    pub identity: IdentityConfig,
}

fn prefix(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<String> {
    let value = get(name)?;
    let value = value.trim().to_owned();
    if value.len() > 64 || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        problems.push(format!(
            "{name} is invalid: at most 64 characters, no space or control character"
        ));
        return None;
    }
    Some(value)
}

impl RpcConfig {
    /// Read the settings through `lookup` (`None` = unset; a blank value counts as unset). Every variable is read whatever
    /// the others are, and a setting that fits nothing is a problem, never ignored. Each problem adds a line to `problems`.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let url = get("VERIFY_REDIS_URL");
        let cluster = get("VERIFY_REDIS_CLUSTER");
        let ca = get("VERIFY_REDIS_CA_FILE");
        let records = get("VERIFY_RECORDS_PREFIX");
        let replay = get("VERIFY_REPLAY_PREFIX");
        let idp = get("VERIFY_IDP_KEY");
        let mode = get("IDENTITY_MODE");
        let audience = get("IDENTITY_PROMPT_AUDIENCE");
        let names = get("IDENTITY_AGENT_NAMES");

        let identity = {
            let mode = match mode.as_deref() {
                None => IdentityMode::Stamp,
                Some(word) => word.parse().unwrap_or_else(|()| {
                    problems.push("IDENTITY_MODE must be `stamp` or `envelope`".into());
                    IdentityMode::Stamp
                }),
            };
            if let Some(audience) = &audience
                && url::Url::parse(audience).is_err_and(|_| true)
            {
                problems.push(
                    "IDENTITY_PROMPT_AUDIENCE must be an origin, such as https://api.example.com"
                        .into(),
                );
            }
            let agent_names: Vec<String> = names
                .as_deref()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect();
            if agent_names
                .iter()
                .any(|n| n.len() > 128 || n.chars().any(char::is_control))
            {
                problems.push(
                    "IDENTITY_AGENT_NAMES must be a comma-separated list of names of at most 128 characters".into(),
                );
            }
            IdentityConfig {
                mode,
                prompt_audience: audience.clone(),
                agent_names,
            }
        };
        if identity.mode == IdentityMode::Envelope && identity.prompt_audience.is_none() {
            problems.push(
                "IDENTITY_PROMPT_AUDIENCE is required with IDENTITY_MODE=envelope: the origin the person's device signed for"
                    .into(),
            );
        }

        let Some(url) = url else {
            // A setting with a default is set by the file layer whatever the deployment says: it is a contradiction only when it
            // differs from the default.
            for (name, set) in [
                (
                    "VERIFY_REDIS_CLUSTER",
                    cluster
                        .as_deref()
                        .is_some_and(|v| !v.eq_ignore_ascii_case("false") && v != "0"),
                ),
                ("VERIFY_REDIS_CA_FILE", ca.is_some()),
                (
                    "VERIFY_RECORDS_PREFIX",
                    records
                        .as_deref()
                        .is_some_and(|v| v != DEFAULT_RECORDS_PREFIX),
                ),
                ("VERIFY_REPLAY_PREFIX", replay.is_some()),
                ("VERIFY_IDP_KEY", idp.is_some()),
                ("IDENTITY_PROMPT_AUDIENCE", audience.is_some()),
                ("IDENTITY_AGENT_NAMES", names.is_some()),
            ] {
                if set {
                    problems.push(format!(
                        "{name} does not fit without VERIFY_REDIS_URL: there is no /rpc to check calls on"
                    ));
                }
            }
            return Self {
                verify: None,
                identity,
            };
        };
        if !(url.starts_with("redis://") || url.starts_with("rediss://")) {
            problems.push("VERIFY_REDIS_URL must be a redis:// or rediss:// URL".into());
        }
        let cluster = parse_flag(&get, "VERIFY_REDIS_CLUSTER", problems);
        let ca_file = parse_file(&get, "VERIFY_REDIS_CA_FILE", problems);
        let records_prefix = prefix(&get, "VERIFY_RECORDS_PREFIX", problems)
            .unwrap_or_else(|| DEFAULT_RECORDS_PREFIX.to_owned());
        let replay_prefix = prefix(&get, "VERIFY_REPLAY_PREFIX", problems);
        let idp_keys = match idp {
            None => {
                problems.push(
                    "VERIFY_IDP_KEY is required with VERIFY_REDIS_URL: the identity provider's Ed25519 public key that seals the records (base64url; several, comma-separated, while it rotates)"
                        .into(),
                );
                Vec::new()
            }
            Some(list) => {
                let keys: Vec<Vec<u8>> = list
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .filter_map(|k| URL_SAFE_NO_PAD.decode(k).ok().filter(|b| b.len() == 32))
                    .collect();
                let named = list.split(',').filter(|k| !k.trim().is_empty()).count();
                if keys.len() != named || keys.is_empty() || keys.len() > MAX_IDP_KEYS {
                    problems.push(format!(
                        "VERIFY_IDP_KEY must name 1 to {MAX_IDP_KEYS} Ed25519 public keys, each 32 bytes in base64url"
                    ));
                }
                keys
            }
        };
        if let Some(replay) = &replay_prefix
            && *replay == records_prefix
        {
            problems.push(
                "VERIFY_REPLAY_PREFIX must not be VERIFY_RECORDS_PREFIX: the process writes only under its own prefix"
                    .into(),
            );
        }
        Self {
            verify: Some(VerifyConfig {
                redis_url: SecretString::from(url),
                cluster,
                ca_file,
                records_prefix,
                replay_prefix,
                idp_keys,
            }),
            identity,
        }
    }
}

/// Why the check could not be built.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    /// The CA file cannot be read.
    #[error("VERIFY_REDIS_CA_FILE cannot be read")]
    CaFile(#[source] std::io::Error),
    /// The identity provider's Redis does not answer.
    #[error("the identity provider's Redis cannot be reached (VERIFY_REDIS_URL)")]
    Redis,
}

impl VerifyConfig {
    /// The identity rule for the agent named `agent`, over the Redis this names.
    ///
    /// # Errors
    ///
    /// [`VerifyError`] when the CA cannot be read or the first connection cannot be made.
    pub async fn policy(
        &self,
        identity: &IdentityConfig,
        agent: &str,
    ) -> Result<IdentityPolicy, VerifyError> {
        let ca = match &self.ca_file {
            Some(path) => Some(std::fs::read(path).map_err(VerifyError::CaFile)?),
            None => None,
        };
        let replay = self
            .replay_prefix
            .clone()
            .unwrap_or_else(|| format!("agent:{agent}:"));
        // `rediss://`: the Redis client takes the process's default crypto provider and panics when there is none (it is not
        // told one by reqwest's `rustls-no-provider`). 0.18.0 crashed here, in production, on its first connect.
        install_default_crypto_provider();
        let store = RedisStore::connect(
            self.redis_url.expose_secret(),
            &self.records_prefix,
            STORE_TIMEOUT,
            ca,
            self.cluster,
        )
        .await
        .map_err(|_| VerifyError::Redis)?
        .with_replay_prefix(&replay);
        let store = Arc::new(store);
        let key = |public: &Vec<u8>| Key {
            ed25519: true,
            public: public.clone(),
        };
        let mut keys = self.idp_keys.iter();
        let first = keys.next().map(key).unwrap_or(Key {
            ed25519: true,
            public: Vec::new(),
        });
        let verifier = Verifier::new(
            store.clone(),
            store.clone(),
            store,
            Arc::new(SystemClock),
            first,
            Limits::default(),
        )
        .with_extra_seal_keys(keys.map(key).collect());
        let names = if identity.agent_names.is_empty() {
            vec![agent.to_owned()]
        } else {
            identity.agent_names.clone()
        };
        Ok(IdentityPolicy::new(
            identity.mode,
            names,
            identity.prompt_audience.clone(),
            Arc::new(RequestVerifier::new(verifier)),
        ))
    }
}
