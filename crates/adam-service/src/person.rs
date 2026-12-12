//! `identity/v1`: the settings that turn the check of the person on (`PERSON_*`, ADR 0072), and
//! the source of the keys it is made against.
//!
//! | Variable | Meaning |
//! |---|---|
//! | `PERSON_MODE` | `off` (the default: the card lists nothing, nothing is verified), `optional` (listed; a message with no assertion is served as no person) or `required` (a message with no valid assertion is refused) |
//! | `PERSON_REQUIRED` | the card says `required: true`, so the orchestrator sends no message it cannot give an assertion to; `required` mode implies it |
//! | `PERSON_ISSUER` | `iss` of the assertions, exactly as the orchestrator writes it: an http(s) URL with no trailing slash |
//! | `PERSON_AUDIENCE` | `aud` of the assertions: this agent's card URL, exactly as the orchestrator calls it |
//! | `PERSON_JWKS_URL` | where the orchestrator's keys are: its `/identity/v1/jwks.json` |
//!
//! A malformed value, or a mode other than `off` with no issuer, audience or key URL, is a startup
//! problem (exit 78) naming the variable. The keys are fetched with a timeout, no redirect and a
//! size limit, and kept five minutes (`adam_person::KeyCache`).

use std::sync::Arc;
use std::time::Duration;

use adam_core::turn::KeySet;
use adam_person::{KeySource, KeySourceError, PersonGate, PersonMode};
use async_trait::async_trait;
use url::Url;

use crate::config::{not_blank, parse_flag};

/// The longest an issuer or an audience may be, in bytes: the assertion's own bound.
const MAX_CLAIM_BYTES: usize = adam_person::MAX_CLAIM_BYTES;

/// The longest a key set may be, in bytes. A key is about 150 bytes: this is a hundred of them.
pub const MAX_KEYS_BYTES: usize = 16 * 1024;

/// How long a fetch of the keys may take in all.
pub const KEYS_TIMEOUT: Duration = Duration::from_secs(5);

/// `PERSON_*`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PersonSettings {
    /// `PERSON_MODE`.
    pub mode: PersonMode,
    /// `PERSON_REQUIRED`, or `PERSON_MODE=required`: the card says `required: true`.
    pub required: bool,
    /// `PERSON_ISSUER`. `Some` when the mode is not `off`.
    pub issuer: Option<String>,
    /// `PERSON_AUDIENCE`. `Some` when the mode is not `off`.
    pub audience: Option<String>,
    /// `PERSON_JWKS_URL`. `Some` when the mode is not `off`.
    pub jwks_url: Option<Url>,
}

impl PersonSettings {
    /// Read the variables; a bad value is a problem naming it, and the default.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let mode = match get("PERSON_MODE") {
            None => PersonMode::Off,
            Some(raw) => raw.trim().parse().unwrap_or_else(|()| {
                problems.push(format!(
                    "PERSON_MODE must be off, optional or required, got {raw:?}"
                ));
                PersonMode::Off
            }),
        };
        let flag = parse_flag(&get, "PERSON_REQUIRED", problems);
        let issuer = get("PERSON_ISSUER").and_then(|raw| issuer(raw.trim(), problems));
        let audience = get("PERSON_AUDIENCE").and_then(|raw| audience(raw.trim(), problems));
        let jwks_url = get("PERSON_JWKS_URL").and_then(|raw| keys_url(raw.trim(), problems));
        if mode == PersonMode::Off {
            if flag {
                problems.push(
                    "PERSON_REQUIRED needs PERSON_MODE optional or required: with the mode off nothing is verified"
                        .into(),
                );
            }
            return Self {
                mode,
                required: false,
                issuer,
                audience,
                jwks_url,
            };
        }
        for (name, set) in [
            ("PERSON_ISSUER", issuer.is_some()),
            ("PERSON_AUDIENCE", audience.is_some()),
            ("PERSON_JWKS_URL", jwks_url.is_some()),
        ] {
            if !set && get(name).is_none() {
                problems.push(format!(
                    "{name} is required when PERSON_MODE is {}",
                    mode.as_str()
                ));
            }
        }
        Self {
            mode,
            required: flag || mode == PersonMode::Required,
            issuer,
            audience,
            jwks_url,
        }
    }

    /// Whether the card lists the extension: the mode is not `off`.
    pub fn is_on(&self) -> bool {
        self.mode != PersonMode::Off
    }

    /// The gate for these settings, fetching the keys with `source`. `None` when the mode is
    /// `off`, or a setting is missing (which [`parse`](Self::parse) has already reported).
    pub fn gate(&self, source: Arc<dyn KeySource>) -> Option<PersonGate> {
        if !self.is_on() {
            return None;
        }
        Some(PersonGate::new(
            self.mode,
            self.issuer.clone()?,
            self.audience.clone()?,
            source,
        ))
    }

    /// The gate over the orchestrator's published keys, fetched over HTTP.
    pub fn http_gate(&self) -> Option<PersonGate> {
        let url = self.jwks_url.clone()?;
        let source = HttpKeys::new(url)?;
        self.gate(Arc::new(source))
    }
}

fn issuer(raw: &str, problems: &mut Vec<String>) -> Option<String> {
    let ok = raw.len() <= MAX_CLAIM_BYTES
        && !raw.ends_with('/')
        && Url::parse(raw).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && u.query().is_none()
                && u.fragment().is_none()
        });
    if !ok {
        problems.push(
            "PERSON_ISSUER must be an http(s) URL with no query, fragment or trailing slash, as the orchestrator writes it"
                .into(),
        );
    }
    ok.then(|| raw.to_owned())
}

fn audience(raw: &str, problems: &mut Vec<String>) -> Option<String> {
    let ok = raw.len() <= MAX_CLAIM_BYTES
        && Url::parse(raw).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && u.fragment().is_none()
        });
    if !ok {
        problems.push("PERSON_AUDIENCE must be this agent's card URL, an http(s) URL".into());
    }
    ok.then(|| raw.to_owned())
}

fn keys_url(raw: &str, problems: &mut Vec<String>) -> Option<Url> {
    let url = Url::parse(raw).ok().filter(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
    });
    if url.is_none() {
        problems
            .push("PERSON_JWKS_URL must be an http(s) URL with no credentials or fragment".into());
    }
    url
}

/// The orchestrator's keys over HTTP: `GET` the URL, no redirect followed, at most
/// [`KEYS_TIMEOUT`] and [`MAX_KEYS_BYTES`], an answer that is not `200` and a JWKS of the
/// contract an error. Nothing about the URL or the answer is put in an error.
pub struct HttpKeys {
    client: reqwest::Client,
    url: Url,
}

impl std::fmt::Debug for HttpKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpKeys").finish_non_exhaustive()
    }
}

impl HttpKeys {
    /// A source of `url`'s keys. `None` when no HTTP client can be built.
    pub fn new(url: Url) -> Option<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(KEYS_TIMEOUT)
            .build()
            .ok()?;
        Some(Self { client, url })
    }
}

#[async_trait]
impl KeySource for HttpKeys {
    async fn fetch(&self) -> Result<KeySet, KeySourceError> {
        let mut response = self
            .client
            .get(self.url.clone())
            .header(
                reqwest::header::ACCEPT,
                "application/jwk-set+json, application/json",
            )
            .send()
            .await
            .map_err(|_| KeySourceError::Unreachable)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(KeySourceError::Unreachable);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| KeySourceError::Unreachable)?
        {
            if body.len() + chunk.len() > MAX_KEYS_BYTES {
                return Err(KeySourceError::NotAKeySet);
            }
            body.extend_from_slice(&chunk);
        }
        let set = KeySet::from_jwks_slice(&body).map_err(|_| KeySourceError::NotAKeySet)?;
        if set.is_empty() {
            return Err(KeySourceError::NotAKeySet);
        }
        Ok(set)
    }
}
