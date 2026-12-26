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
//! | `PERSON_CA_FILE` | a PEM file of certificates trusted for `PERSON_JWKS_URL` and for the leases at `PERSON_ISSUER`, beside the default roots: for an orchestrator behind a private CA |
//! | `PERSON_LEASE_KEY_FILE` or `PERSON_LEASE_KEY` | the agent's lease key (a secret, at least 32 bytes): the bearer it redeems a lease of the person's GitHub token with. Exactly one of the two, a file being the way. With it the coder checks what the person may do on GitHub before it clones or pushes; without it that check is off |
//!
//! A malformed value, or a mode other than `off` with no issuer, audience or key URL, is a startup
//! problem (exit 78) naming the variable. The keys are fetched with a timeout, no redirect and a
//! size limit, and kept five minutes (`adam_person::KeyCache`).

use std::sync::Arc;
use std::time::Duration;

use adam_core::turn::KeySet;
use adam_model_http::ExtraRoots;
use adam_person::{
    KeySource, KeySourceError, Lease, LeaseError, LeaseSource, PersonGate, PersonMode,
};
use async_trait::async_trait;
use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;
use url::Url;

use crate::config::{not_blank, parse_flag};

/// The longest an issuer or an audience may be, in bytes: the assertion's own bound.
const MAX_CLAIM_BYTES: usize = adam_person::MAX_CLAIM_BYTES;

/// The longest a key set may be, in bytes. A key is about 150 bytes: this is a hundred of them.
pub const MAX_KEYS_BYTES: usize = 16 * 1024;

/// How long a fetch of the keys may take in all.
pub const KEYS_TIMEOUT: Duration = Duration::from_secs(5);

/// The fewest bytes of a lease key: the orchestrator's own rule for the key of its file.
pub const MIN_LEASE_KEY_BYTES: usize = 32;

/// The most bytes of a lease key: a header value, not a file.
pub const MAX_LEASE_KEY_BYTES: usize = 512;

/// How long a lease request may take in all.
pub const LEASE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most bytes read of a lease answer.
pub const MAX_LEASE_BYTES: usize = 16 * 1024;

/// The agent's lease key. `Debug` prints nothing of it.
#[derive(Clone)]
pub struct LeaseKey(SecretString);

impl LeaseKey {
    /// The key `text` is, or why not (no text of the key in the reason).
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        if text.len() < MIN_LEASE_KEY_BYTES {
            return Err("is shorter than 32 bytes");
        }
        if text.len() > MAX_LEASE_KEY_BYTES {
            return Err("is longer than 512 bytes");
        }
        if !text.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("has a space, a control character or a byte that is not ASCII");
        }
        Ok(Self(SecretString::from(text.to_owned())))
    }
}

impl LeaseKey {
    /// The key's text, for a redactor that must scrub it: read it for nothing else.
    pub fn expose_secret(&self) -> &str {
        self.0.expose_secret()
    }
}

impl std::fmt::Debug for LeaseKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LeaseKey(..)")
    }
}

impl PartialEq for LeaseKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.expose_secret() == other.0.expose_secret()
    }
}

impl Eq for LeaseKey {}

/// The certificates of `PERSON_CA_FILE`. Two are equal when they come from the same file.
#[derive(Clone, Debug)]
pub struct PersonCa {
    path: std::path::PathBuf,
    roots: ExtraRoots,
}

impl PersonCa {
    /// The certificates of the PEM file at `path`.
    ///
    /// # Errors
    ///
    /// As [`ExtraRoots::read`].
    pub fn read(path: &std::path::Path) -> Result<Self, adam_model_http::HttpConfigError> {
        Ok(Self {
            path: path.to_owned(),
            roots: ExtraRoots::read(path)?,
        })
    }
}

impl PartialEq for PersonCa {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for PersonCa {}

/// A client of the orchestrator: no redirect, at most `timeout`, and `ca` trusted beside the default roots.
fn client(timeout: Duration, ca: Option<&PersonCa>) -> Option<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if let Some(ca) = ca {
        builder = builder.tls_certs_merge(ca.roots.certificates());
    }
    builder.build().ok()
}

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
    /// `PERSON_CA_FILE`.
    pub ca: Option<PersonCa>,
    /// `PERSON_LEASE_KEY_FILE` or `PERSON_LEASE_KEY`. `Some` turns the check of the person's
    /// access to a repository on (the coder). Only read when the mode is not `off`.
    pub lease_key: Option<LeaseKey>,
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
        let ca = get("PERSON_CA_FILE").and_then(|raw| {
            let path = std::path::Path::new(raw.trim());
            PersonCa::read(path)
                .map_err(|e| {
                    problems.push(format!(
                        "PERSON_CA_FILE {:?}: {e}",
                        path.display().to_string()
                    ));
                })
                .ok()
        });
        let lease_key = lease_key(&get, problems);
        if lease_key.is_some() && mode == PersonMode::Off {
            problems.push(
                "PERSON_LEASE_KEY_FILE or PERSON_LEASE_KEY needs PERSON_MODE optional or required"
                    .into(),
            );
        }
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
                ca,
                lease_key: None,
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
            ca,
            lease_key,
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
        let source = HttpKeys::trusting(url, self.ca.as_ref())?;
        self.gate(Arc::new(source))
    }
}

/// The lease key of `PERSON_LEASE_KEY_FILE` or `PERSON_LEASE_KEY`. A problem names the variable and
/// never the key.
fn lease_key(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<LeaseKey> {
    let (file, direct) = (get("PERSON_LEASE_KEY_FILE"), get("PERSON_LEASE_KEY"));
    let (name, text) = match (file, direct) {
        (None, None) => return None,
        (Some(_), Some(_)) => {
            problems
                .push("PERSON_LEASE_KEY_FILE and PERSON_LEASE_KEY are both set: set one".into());
            return None;
        }
        (Some(path), None) => {
            let path = std::path::PathBuf::from(path.trim());
            match std::fs::read_to_string(&path) {
                Ok(text) => ("PERSON_LEASE_KEY_FILE", text),
                Err(e) => {
                    problems.push(format!(
                        "PERSON_LEASE_KEY_FILE {:?} cannot be read: {}",
                        path.display().to_string(),
                        e.kind()
                    ));
                    return None;
                }
            }
        }
        (None, Some(text)) => ("PERSON_LEASE_KEY", text),
    };
    match LeaseKey::parse(&text) {
        Ok(key) => Some(key),
        Err(why) => {
            problems.push(format!("{name} {why}"));
            None
        }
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
        Self::trusting(url, None)
    }

    /// [`new`](Self::new), with `ca` trusted beside the default roots.
    pub fn trusting(url: Url, ca: Option<&PersonCa>) -> Option<Self> {
        Some(Self {
            client: client(KEYS_TIMEOUT, ca)?,
            url,
        })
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

/// The lease of the person's GitHub token over HTTP (`identity/v1`, "the lease"): `POST
/// {iss}/thread-tools/{thread}/person/lease` with the agent's lease key as the bearer and the job's
/// assertion as the body.
///
/// The client follows no redirect (the key would go with it), is bounded in time and in size, and
/// sends to the one issuer the deployment names: the thread is a claim the orchestrator signed and
/// is written as one path segment, so it cannot change the host or the path around it. Nothing of
/// the key, the assertion, the token or the URL is put in an error or a log. A token that is not
/// `bearer`, or an answer that is not the contract's, is an error.
pub struct HttpLeases {
    client: reqwest::Client,
    issuer: Url,
    key: SecretString,
}

impl std::fmt::Debug for HttpLeases {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpLeases").finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LeaseAnswer {
    token: String,
    token_type: String,
    expires_at: String,
    /// The handle that renews the lease with no fresh assertion: sent unless the orchestrator has
    /// renewal off (`links.github.leaseRenewMaxSecs: 0`). This agent does not renew, it redeems the
    /// job's assertion again, so the handle, a secret, is skipped and never held.
    #[serde(default, rename = "renewal")]
    _renewal: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct ErrorAnswer {
    code: Option<String>,
}

impl HttpLeases {
    /// A source that leases from the orchestrator at `issuer` with `key`. `None` when `issuer` is
    /// not an `http(s)` URL that can take a path, or no HTTP client can be built.
    pub fn new(issuer: &str, key: &LeaseKey) -> Option<Self> {
        Self::trusting(issuer, key, None)
    }

    /// [`new`](Self::new), with `ca` trusted beside the default roots.
    pub fn trusting(issuer: &str, key: &LeaseKey, ca: Option<&PersonCa>) -> Option<Self> {
        let issuer = Url::parse(issuer).ok().filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && !u.cannot_be_a_base()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })?;
        Some(Self {
            client: client(LEASE_TIMEOUT, ca)?,
            issuer,
            key: key.0.clone(),
        })
    }

    fn url(&self, thread: &str) -> Option<Url> {
        let mut url = self.issuer.clone();
        url.path_segments_mut().ok()?.pop_if_empty().extend([
            "thread-tools",
            thread,
            "person",
            "lease",
        ]);
        Some(url)
    }
}

#[async_trait]
impl LeaseSource for HttpLeases {
    async fn redeem(&self, thread: &str, assertion: &SecretString) -> Result<Lease, LeaseError> {
        // A thread that is not a plain segment is not asked for.
        if thread.is_empty() || thread == "." || thread == ".." {
            return Err(LeaseError::Refused);
        }
        let url = self.url(thread).ok_or(LeaseError::Unavailable)?;
        let body = format!(
            "{{\"assertion\":{}}}",
            serde_json::to_string(assertion.expose_secret())
                .map_err(|_| LeaseError::Unavailable)?
        );
        let mut response = self
            .client
            .post(url)
            .bearer_auth(self.key.expose_secret())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| LeaseError::Unavailable)?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| LeaseError::Unavailable)?
        {
            if bytes.len() + chunk.len() > MAX_LEASE_BYTES {
                return Err(LeaseError::Unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        match status.as_u16() {
            200 => {
                let answer: LeaseAnswer =
                    serde_json::from_slice(&bytes).map_err(|_| LeaseError::Unavailable)?;
                if !answer.token_type.eq_ignore_ascii_case("bearer") || answer.token.is_empty() {
                    return Err(LeaseError::Unavailable);
                }
                let expires_at: Timestamp = answer
                    .expires_at
                    .parse()
                    .map_err(|_| LeaseError::Unavailable)?;
                Ok(Lease::new(SecretString::from(answer.token), expires_at))
            }
            401 | 403 => Err(LeaseError::Refused),
            404 => match code_of(&bytes).as_deref() {
                Some("not_linked") => Err(LeaseError::NotLinked),
                _ => Err(LeaseError::Refused),
            },
            409 => match code_of(&bytes).as_deref() {
                Some("job_over") => Err(LeaseError::JobOver),
                Some("needs_relink") => Err(LeaseError::NeedsRelink),
                _ => Err(LeaseError::Refused),
            },
            _ => Err(LeaseError::Unavailable),
        }
    }
}

fn code_of(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<ErrorAnswer>(body).ok()?.code
}
