//! The credentials of a model call, asked of a provider the host gives (ADR 0058).
//!
//! A [`ModelClient`](crate::ModelClient) that talks HTTP asks its [`ModelCredentials`] for the headers of
//! **every** call, so a provider can mint, renew or prove a credential at the moment it is used: a
//! fixed key ([`StaticBearer`]), a token the host renews from the person's session, a proof bound to
//! the request (its method and URL are given), or a header that names the run for an injector in front
//! of the model, with no key at all. The client never stores what it is given and never journals it.

use adam_cell::Cell;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};

use crate::{
    ModelError, PROJECT_PLEDGE_HEADER, PROMPT_BINDING_HEADER, PROMPT_USER_SIGNATURE_HEADER,
    PromptStatement,
};

/// The call a provider is asked to authorise. Its `Debug` shows the body's length, never the body.
#[derive(Clone, Copy)]
pub struct CredentialRequest<'a> {
    /// The HTTP method, upper case (`POST`).
    pub method: &'a str,
    /// The full URL the call goes to, query included (a proof bound to the request needs it).
    pub url: &'a str,
    /// The `Content-Type` of the body as the caller built it (`application/json`), which a provider
    /// that signs the body names as the type of the bytes it signs.
    pub content_type: &'a str,
    /// `0` for the first try, `1` for the one retry after [`AfterRejection::Retry`].
    pub attempt: u32,
    /// The root run the call belongs to ([`ModelRequest::run`](crate::ModelRequest::run)), when the
    /// caller named one: what [`InjectedRun`] sends (ADR 0067).
    pub run: Option<&'a str>,
    /// The person's envelope and its binding for the call's run
    /// ([`ModelRequest::prompt_statement`](crate::ModelRequest::prompt_statement)), when it has
    /// them: what [`InjectedRun`] sends beside the run (ADR 0104). Its `Debug` holds no value.
    pub prompt_statement: Option<&'a PromptStatement>,
    /// The exact bytes of the call's body, as they are sent: what a request signature hashes
    /// (a proof bound to the request). Empty for a call with no body.
    pub body: &'a [u8],
}

impl fmt::Debug for CredentialRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("content_type", &self.content_type)
            .field("attempt", &self.attempt)
            .field("run", &self.run)
            .field("prompt_statement", &self.prompt_statement)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Why the endpoint refused a call: what a provider needs to decide whether a new credential would help.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rejection {
    /// The status code (`401`).
    pub status: u16,
    /// The `WWW-Authenticate` header, when there was one (`Bearer error="invalid_token"`).
    pub www_authenticate: Option<String>,
    /// The `DPoP-Nonce` header, when there was one (RFC 9449 §8: the server asks for a fresh nonce).
    pub dpop_nonce: Option<String>,
}

/// What a provider says after a [`Rejection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterRejection {
    /// A new credential may work: the client asks for headers again and sends the call once more.
    Retry,
    /// It would not: the call fails with the endpoint's answer.
    GiveUp,
}

/// What the endpoint answered when it refused a call (a status of 400 or above), as a provider is
/// asked about it ([`ModelCredentials::parks`], ADR 0067 decision 3). It holds no body and no
/// header: the problem type is the only part of the body that is read, and only from a problem
/// document.
///
/// `#[non_exhaustive]`: build one with [`Refusal::new`] and the `with_` methods.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refusal {
    /// The status code (`403`).
    pub status: u16,
    /// The `type` of an `application/problem+json` body (RFC 9457), as far as it could be read.
    pub problem: ProblemType,
    /// The `Retry-After` header, when there was one.
    pub retry_after: Option<Duration>,
}

impl Refusal {
    /// A refusal of status `status`, with no problem type and no `Retry-After`.
    #[must_use]
    pub fn new(status: u16) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    /// With the problem type `problem`.
    #[must_use]
    pub fn with_problem(mut self, problem: ProblemType) -> Self {
        self.problem = problem;
        self
    }

    /// With the slug `slug` ([`ProblemType::Slug`]).
    #[must_use]
    pub fn with_slug(self, slug: impl Into<String>) -> Self {
        self.with_problem(ProblemType::Slug(slug.into()))
    }

    /// With the `Retry-After` `after`.
    #[must_use]
    pub fn with_retry_after(mut self, after: Option<Duration>) -> Self {
        self.retry_after = after;
        self
    }

    /// The problem type's slug, when it had one ([`ProblemType::Slug`]).
    #[must_use]
    pub fn slug(&self) -> Option<&str> {
        match &self.problem {
            ProblemType::Slug(slug) => Some(slug),
            ProblemType::Absent | ProblemType::Unreadable => None,
        }
    }
}

/// The problem type of a refusal ([`Refusal::problem`]): none, a slug, or one that cannot be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ProblemType {
    /// No problem type: no problem document (another `Content-Type`, an empty body), no `type`
    /// member, or `about:blank` (RFC 9457 §4.2.1: the status says it all).
    #[default]
    Absent,
    /// The `type`'s slug (`run_not_bound`): its last path segment, or the member as is when it
    /// holds no `/`, when that is a word of at most 64 letters, digits, `_`, `-` and `.`.
    Slug(String),
    /// A problem document whose `type` is there but is no such word (`urn:gw:model_locked`, a
    /// query or a fragment, a member that is not a string, a body that is not a JSON object): the
    /// endpoint said what the refusal is, and adam cannot read it.
    Unreadable,
}

/// Whether a refused call parks its run, and how it wakes ([`ModelCredentials::parks`]).
///
/// Closed on purpose: whoever parks a run handles every way of waking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Park {
    /// Not a park: the call fails with the error it has without a park (`Auth` for a `401`, and so on).
    No,
    /// Park, and make the same call again after at least this long.
    OnTimer(Duration),
    /// Park until something outside the run wakes it (a person, the orchestrator).
    UntilWoken,
}

/// The first wait of a park on a timer, when the endpoint says no longer one: the first step of the
/// agent's backoff (ADR 0067 decision 4).
pub const FIRST_PARK: Duration = Duration::from_secs(30);

/// The longest wait of a park on a timer, whatever `Retry-After` says: 24 hours, so a wake time is
/// always one a clock can hold and a limit on parks applies (ADR 0067 decision 4).
pub const MAX_PARK: Duration = Duration::from_secs(24 * 60 * 60);

/// The slug of a refusal that says the model is not allowed at all
/// ([`ModelError::ModelLocked`] for every provider, ADR 0067 decision 7).
pub const MODEL_LOCKED_SLUG: &str = "model_locked";

/// The slug of the gateway's refusal of a call to a person's own model whose key its provider refused
/// (HTTP 403): [`ModelError::OwnKey`].
pub const OWN_KEY_REFUSED_SLUG: &str = "own_key_refused";

/// The slug of the gateway's refusal of a call to a person's own model whose daily cap is reached (HTTP 429):
/// [`ModelError::OwnKey`].
pub const OWN_KEY_CAP_REACHED_SLUG: &str = "own_key_cap_reached";

/// The slug a refusal of status `402` reads as, whatever the gateway's problem type called it: the
/// person's usage limit is reached for the model the call named, so a run tries another model and
/// parks until it is woken when none is left (ADR 0067 decision 3, amended 2026-11-25).
pub const OVER_LIMIT_SLUG: &str = "over_limit";

/// The slugs of the `402`s of a shared project's chat, which its owner pays for. They keep their name, because the limit
/// that was reached is not the writer's: the project's month, one person's share of it, the owner's own credit, and a
/// project whose owner signed no pledge that holds.
pub const PROJECT_STOP_SLUGS: [&str; 4] = [
    "project_limit_reached",
    "project_person_limit_reached",
    "project_owner_exhausted",
    "project_pledge_required",
];

/// The gateway's code for a model whose output cannot be used (tool-call arguments that are not valid
/// JSON): [`ModelError::OutputInvalid`], never a park and never sent again unchanged.
pub const MODEL_OUTPUT_INVALID_SLUG: &str = "model_output_invalid";

/// The headers of one call. Names are plain; values are secrets, never shown by `Debug`.
#[derive(Default, Clone)]
pub struct CredentialHeaders {
    headers: Vec<(String, SecretString)>,
    body: Option<SignedBody>,
}

/// A body a provider sent in place of the caller's: the caller's bytes inside a signature (ADR 0109),
/// with the `Content-Type` that says so. Its bytes are the request's, so `Debug` shows the length only.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedBody {
    content_type: String,
    bytes: Vec<u8>,
}

impl SignedBody {
    /// `bytes`, sent as `content_type`.
    #[must_use]
    pub fn new(content_type: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            content_type: content_type.into(),
            bytes,
        }
    }

    /// The `Content-Type` of the call.
    #[must_use]
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// The bytes to send.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for SignedBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedBody")
            .field("content_type", &self.content_type)
            .field("len", &self.bytes.len())
            .finish()
    }
}

impl CredentialHeaders {
    /// No header: the call goes out without credentials (a local server).
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// `Authorization: Bearer <token>`.
    #[must_use]
    pub fn bearer(token: &SecretString) -> Self {
        Self::none().with(
            "authorization",
            SecretString::from(format!("Bearer {}", token.expose_secret())),
        )
    }

    /// The same headers and one more; a later header of the same name replaces an earlier one.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: SecretString) -> Self {
        let name = name.into();
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
        self.headers.push((name, value));
        self
    }

    /// The same headers, and `body` sent in place of the caller's bytes with its own `Content-Type`:
    /// a provider that signs the body returns the signed bytes (ADR 0109). The client sends exactly
    /// these bytes, so what the provider signed is what goes out.
    #[must_use]
    pub fn with_body(mut self, body: SignedBody) -> Self {
        self.body = Some(body);
        self
    }

    /// The body to send instead of the caller's, when the provider made one.
    #[must_use]
    pub fn body(&self) -> Option<&SignedBody> {
        self.body.as_ref()
    }

    /// The headers, in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &SecretString)> {
        self.headers.iter().map(|(n, v)| (n.as_str(), v))
    }

    /// Whether there is no header.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.headers.is_empty()
    }
}

impl fmt::Debug for CredentialHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.headers.iter().map(|(n, _)| n))
            .finish()
    }
}

/// Where the credentials of model calls come from. Asked for every call, so an implementation that
/// mints or renews must be cheap when it has a valid credential at hand (a cache and a lock, not a
/// network call per request).
///
/// Errors are the provider's choice of class: [`ModelError::Auth`] when the person must act (signed
/// out, consent withdrawn), a transient one when the issuer could not be reached, so the runtime
/// retries it as it retries the model's own failures.
#[async_trait]
pub trait ModelCredentials: Send + Sync + 'static {
    /// The headers to add to `call`. They replace any header of the same name the client would send.
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError>;

    /// The endpoint answered `401` to `call`, sent with the headers of [`headers`](Self::headers).
    /// The default gives up: a fixed credential will not get better by asking again. A provider
    /// that renews drops what it holds and answers [`AfterRejection::Retry`]; the client retries
    /// once, never more.
    async fn rejected(&self, call: CredentialRequest<'_>, rejection: &Rejection) -> AfterRejection {
        let _ = (call, rejection);
        AfterRejection::GiveUp
    }

    /// The endpoint refused a call (a status of 400 or above): whether the run parks on it
    /// (ADR 0067
    /// decision 3). The default is [`Park::No`]: the call fails as it always has, so a wrong key is
    /// a failed task, not a run that waits for ever. Only a provider whose refusals are cured
    /// outside the run ([`InjectedRun`]) parks. Asked after [`rejected`](Self::rejected) gave up.
    fn parks(&self, refusal: &Refusal) -> Park {
        let _ = refusal;
        Park::No
    }
}

/// A shared, type-erased [`ModelCredentials`].
pub type DynCredentials = Arc<dyn ModelCredentials>;

#[async_trait]
impl<T: ModelCredentials + ?Sized> ModelCredentials for Arc<T> {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        (**self).headers(call).await
    }

    async fn rejected(&self, call: CredentialRequest<'_>, rejection: &Rejection) -> AfterRejection {
        (**self).rejected(call, rejection).await
    }

    fn parks(&self, refusal: &Refusal) -> Park {
        (**self).parks(refusal)
    }
}

/// A fixed bearer token, the same for every call: what `MODEL_API_KEY` gives. An empty token sends
/// no `Authorization` header.
#[derive(Clone)]
pub struct StaticBearer(SecretString);

impl StaticBearer {
    /// A provider that always answers `token`.
    #[must_use]
    pub fn new(token: SecretString) -> Self {
        Self(token)
    }
}

impl fmt::Debug for StaticBearer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = if self.0.expose_secret().is_empty() {
            "empty"
        } else {
            "[REDACTED]"
        };
        f.debug_tuple("StaticBearer").field(&set).finish()
    }
}

#[async_trait]
impl ModelCredentials for StaticBearer {
    async fn headers(&self, _call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        if self.0.expose_secret().is_empty() {
            Ok(CredentialHeaders::none())
        } else {
            Ok(CredentialHeaders::bearer(&self.0))
        }
    }
}

/// A fixed key sent under a header name of the wire's choice, with fixed companions: what a wire
/// that does not speak `Authorization: Bearer` needs. Anthropic's Messages API reads the key from
/// `x-api-key` and wants `anthropic-version` beside it (ADR 0097): `StaticKeyHeader::new("x-api-key",
/// key).with_header("anthropic-version", "2023-06-01")`. An empty key sends no key header (a local
/// server) but still the companions.
///
/// The name is the wire's, never a person's: a call's own headers cannot name a credential
/// ([`is_credential_header`](crate::is_credential_header)).
#[derive(Clone)]
pub struct StaticKeyHeader {
    name: String,
    key: SecretString,
    companions: Vec<(String, String)>,
}

impl StaticKeyHeader {
    /// A provider that always sends `key` as the header `name`.
    #[must_use]
    pub fn new(name: impl Into<String>, key: SecretString) -> Self {
        Self {
            name: name.into(),
            key,
            companions: Vec::new(),
        }
    }

    /// Also send `name: value` with every call (`anthropic-version`). Not a secret, so it is shown
    /// by `Debug`; a later header of the same name replaces an earlier one.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        self.companions
            .retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
        self.companions.push((name, value.into()));
        self
    }
}

impl fmt::Debug for StaticKeyHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = if self.key.expose_secret().is_empty() {
            "empty"
        } else {
            "[REDACTED]"
        };
        f.debug_struct("StaticKeyHeader")
            .field("name", &self.name)
            .field("key", &set)
            .field("companions", &self.companions)
            .finish()
    }
}

#[async_trait]
impl ModelCredentials for StaticKeyHeader {
    async fn headers(&self, _call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        let mut headers = CredentialHeaders::none();
        if !self.key.expose_secret().is_empty() {
            headers = headers.with(self.name.as_str(), self.key.clone());
        }
        for (name, value) in &self.companions {
            headers = headers.with(name.as_str(), SecretString::from(value.clone()));
        }
        Ok(headers)
    }
}

/// `headers` and the pair of `prompt`: [`PROMPT_USER_SIGNATURE_HEADER`] and
/// [`PROMPT_BINDING_HEADER`], and [`PROJECT_PLEDGE_HEADER`] when the pair has the pledge of a project's
/// owner, each byte for byte. Every provider that sends the pair adds it with this, so none sends the
/// pair and leaves out who pays.
#[must_use]
pub fn with_prompt(headers: CredentialHeaders, prompt: &PromptStatement) -> CredentialHeaders {
    let headers = headers
        .with(
            PROMPT_USER_SIGNATURE_HEADER,
            SecretString::from(prompt.user().to_owned()),
        )
        .with(
            PROMPT_BINDING_HEADER,
            SecretString::from(prompt.binding().to_owned()),
        );
    match prompt.pledge() {
        Some(pledge) => headers.with(PROJECT_PLEDGE_HEADER, SecretString::from(pledge.to_owned())),
        None => headers,
    }
}

/// The name of the header [`InjectedRun`] sends.
pub const RUN_HEADER: &str = "X-Run-Id";

/// No key, the run's id instead: what `MODEL_AUTH=injector` gives (ADR 0067). Every call carries
/// `X-Run-Id: <root run id>` and no `Authorization`; an injector in front of the model finds the
/// credential the run was leased and adds it upstream. The run id is an opaque capability, not a
/// secret.
///
/// A call whose run has the person's pair ([`CredentialRequest::prompt_statement`], ADR 0104) also
/// carries [`PROMPT_USER_SIGNATURE_HEADER`] (the envelope) and [`PROMPT_BINDING_HEADER`] (its
/// binding, at most 1 KiB decoded), each byte for byte, on **every** call; a run without a pair sends
/// neither, and the gateway refuses the call. A newer message's pair replaces the old one for the
/// later calls of the run. In a project's chat the call also carries [`PROJECT_PLEDGE_HEADER`], the
/// statement of the owner who pays. Of the providers here only this one sends them: a key or a device grant
/// alone talks to the model's own endpoint, which has no use for the person's signature.
///
/// A call that names no run is refused with [`ModelError::InvalidRequest`] before anything is sent:
/// there is no fallback to a key.
///
/// Its refusals park the run ([`parks`](ModelCredentials::parks)), by the problem type's slug:
///
/// | Answer | Park |
/// |---|---|
/// | `unauthenticated`, `run_not_bound`, `lease_expired`, `missing_identity`, `signature_refused` | [`Park::OnTimer`]`(`[`FIRST_PARK`]`)` |
/// | `prompt_expired` (the envelope is older than the gateway allows) | [`Park::UntilWoken`]: the person's next signed message brings a fresh one |
/// | `prompt_signature_invalid`, `prompt_signature_required` | [`Park::No`]: waiting does not cure a bad or missing pair |
/// | any `402` ([`OVER_LIMIT_SLUG`], `model_locked`, or no problem document) | [`Park::UntilWoken`] |
/// | `rate_limited`, `unavailable`, `project_too_many_in_flight`, `project_unavailable`, `budget_unavailable` | [`Park::OnTimer`] of `Retry-After`, at least [`FIRST_PARK`] and at most [`MAX_PARK`] |
/// | none ([`ProblemType::Absent`]), on a `401` or `403` | [`Park::OnTimer`]`(`[`FIRST_PARK`]`)`, as `unauthenticated` (an edge's own denial may carry no problem body, *unverified*) |
/// | `model_locked` on another status, any other slug, a `type` that cannot be read ([`ProblemType::Unreadable`]), none on any other status | [`Park::No`] |
///
/// A known slug decides whatever the status, and a `402` says the person's usage limit is reached
/// whatever the gateway named it (ADR 0067 decision 3, amended 2026-11-25). `model_locked` is
/// [`ModelError::ModelLocked`], which the client gives for every provider.
#[derive(Debug, Clone, Copy, Default)]
pub struct InjectedRun;

impl InjectedRun {
    /// The provider.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl ModelCredentials for InjectedRun {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        match call.run {
            Some(run) if !run.is_empty() => {
                let mut headers =
                    CredentialHeaders::none().with(RUN_HEADER, SecretString::from(run.to_owned()));
                if let Some(prompt) = call.prompt_statement {
                    headers = with_prompt(headers, prompt);
                }
                Ok(headers)
            }
            _ => Err(ModelError::invalid_request(
                "a model call through the injector names no run",
            )),
        }
    }

    fn parks(&self, refusal: &Refusal) -> Park {
        let after_retry_after = || {
            Park::OnTimer(
                refusal
                    .retry_after
                    .map_or(FIRST_PARK, |after| after.clamp(FIRST_PARK, MAX_PARK)),
            )
        };
        match &refusal.problem {
            // A `402` is the person's usage limit reached whatever the gateway called it (`over_limit`,
            // the injector's `model_locked`, or no problem document): waiting for the person is what
            // cures it. A `type` adam cannot read is no refusal it acts on, as for every status.
            ProblemType::Unreadable => Park::No,
            _ if refusal.status == 402 => Park::UntilWoken,
            ProblemType::Slug(slug) => match slug.as_str() {
                // A gateway that checks a workload's signature calls a missing or refused one
                // `missing_identity` or `signature_refused`: a signer that restarts or a clock that
                // drifts heals, as an unauthenticated call does.
                "unauthenticated" | "run_not_bound" | "lease_expired" | "missing_identity"
                | "signature_refused" => Park::OnTimer(FIRST_PARK),
                "over_limit" | "prompt_expired" => Park::UntilWoken,
                "prompt_signature_invalid" | "prompt_signature_required" => Park::No,
                // The `project_*` ones and `budget_unavailable` are a project's: its owner's limit is
                // being counted, or cannot be read now. A reached limit is a `402`, above.
                "rate_limited"
                | "unavailable"
                | "project_too_many_in_flight"
                | "project_unavailable"
                | "budget_unavailable" => after_retry_after(),
                // `model_locked` is no park (the client makes it `ModelLocked`), nor a slug it does
                // not know.
                _ => Park::No,
            },
            ProblemType::Absent if matches!(refusal.status, 401 | 403) => Park::OnTimer(FIRST_PARK),
            ProblemType::Absent => Park::No,
        }
    }
}

/// A test double that mints `token-1`, `token-2`, ... and renews on a rejection: every call to
/// [`headers`](ModelCredentials::headers) answers the current token, every [`rejected`](ModelCredentials::rejected)
/// moves to the next one and asks for the retry. It records what it was asked, for the tests of a
/// client: [`issued`](Self::issued), [`rejections`](Self::rejections).
#[derive(Debug, Default)]
pub struct RenewingCredentials {
    current: AtomicU32,
    issued: AtomicU32,
    rejections: Cell<Vec<Rejection>>,
}

impl RenewingCredentials {
    /// Starts at `token-1`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            current: AtomicU32::new(1),
            ..Self::default()
        }
    }

    /// How many times headers were asked for.
    #[must_use]
    pub fn issued(&self) -> u32 {
        self.issued.load(Ordering::SeqCst)
    }

    /// The rejections it was told about, oldest first.
    #[must_use]
    pub fn rejections(&self) -> Vec<Rejection> {
        self.rejections.get()
    }
}

#[async_trait]
impl ModelCredentials for RenewingCredentials {
    async fn headers(&self, _call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        self.issued.fetch_add(1, Ordering::SeqCst);
        let n = self.current.load(Ordering::SeqCst).max(1);
        Ok(CredentialHeaders::bearer(&SecretString::from(format!(
            "token-{n}"
        ))))
    }

    async fn rejected(
        &self,
        _call: CredentialRequest<'_>,
        rejection: &Rejection,
    ) -> AfterRejection {
        self.rejections.with(|r| {
            r.push(rejection.clone());
        });
        self.current.fetch_add(1, Ordering::SeqCst);
        AfterRejection::Retry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> CredentialRequest<'static> {
        CredentialRequest {
            method: "POST",
            url: "https://models.example.test/v1/chat/completions",
            attempt: 0,
            run: None,
            prompt_statement: None,
            body: b"",
            content_type: "application/json",
        }
    }

    fn header_pairs(headers: &CredentialHeaders) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(n, v)| (n.to_owned(), v.expose_secret().to_owned()))
            .collect()
    }

    #[tokio::test]
    async fn the_injector_names_the_run_and_sends_no_key() {
        for attempt in [0, 1] {
            let headers = InjectedRun::new()
                .headers(CredentialRequest {
                    run: Some("run-root-1"),
                    attempt,
                    ..call()
                })
                .await
                .unwrap();
            assert_eq!(
                header_pairs(&headers),
                vec![("X-Run-Id".to_owned(), "run-root-1".to_owned())],
                "exactly one header, and no authorization"
            );
        }
        assert_eq!(RUN_HEADER, "X-Run-Id");
    }

    #[tokio::test]
    async fn the_injector_sends_the_envelope_and_its_binding_on_every_call() {
        let user = adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p"));
        let binding = "hGFhYWJj";
        let pair = PromptStatement::new(user.clone(), binding).unwrap();
        for attempt in [0, 1] {
            let headers = InjectedRun::new()
                .headers(CredentialRequest {
                    run: Some("run-root-1"),
                    attempt,
                    prompt_statement: Some(&pair),
                    ..call()
                })
                .await
                .unwrap();
            assert_eq!(
                header_pairs(&headers),
                vec![
                    ("X-Run-Id".to_owned(), "run-root-1".to_owned()),
                    ("Prompt-User-Signature".to_owned(), user.clone()),
                    ("Prompt-Binding".to_owned(), binding.to_owned()),
                ]
            );
            // No `Prompt-Statement`: the statement member is gone (ADR 0104).
            assert!(
                !header_pairs(&headers)
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case("Prompt-Statement"))
            );
            assert!(!format!("{headers:?}").contains(binding));
        }
        // A newer message's pair replaces the old one: the call carries what it is given.
        let newer_user = adam_core::turn::testkit::prompt_signature([2; 8], Some(b"q"));
        let newer = PromptStatement::new(newer_user.clone(), "AAEC").unwrap();
        let headers = InjectedRun::new()
            .headers(CredentialRequest {
                run: Some("run-root-1"),
                prompt_statement: Some(&newer),
                ..call()
            })
            .await
            .unwrap();
        assert_eq!(
            header_pairs(&headers),
            vec![
                ("X-Run-Id".to_owned(), "run-root-1".to_owned()),
                ("Prompt-User-Signature".to_owned(), newer_user),
                ("Prompt-Binding".to_owned(), "AAEC".to_owned()),
            ]
        );
        // A key never sends them.
        let headers = StaticBearer::new(SecretString::from("k"))
            .headers(CredentialRequest {
                run: Some("run-root-1"),
                prompt_statement: Some(&pair),
                ..call()
            })
            .await
            .unwrap();
        assert_eq!(
            header_pairs(&headers),
            vec![("authorization".to_owned(), "Bearer k".to_owned())]
        );
    }

    #[tokio::test]
    async fn a_projects_call_carries_the_owners_pledge_and_a_later_pair_does_not_inherit_it() {
        let user = adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p"));
        let pledge = adam_core::turn::testkit::prompt_signature([9; 8], Some(b"pledge"));
        let bare = PromptStatement::new(user, "hGFhYWJj").unwrap();
        let paid = bare.clone().with_pledge(pledge.clone()).unwrap();
        for (pair, wanted) in [(&paid, Some(pledge.clone())), (&bare, None)] {
            let headers = InjectedRun::new()
                .headers(CredentialRequest {
                    run: Some("run-root-1"),
                    prompt_statement: Some(pair),
                    ..call()
                })
                .await
                .unwrap();
            let sent = header_pairs(&headers)
                .into_iter()
                .find(|(name, _)| name == "Project-Pledge")
                .map(|(_, value)| value);
            assert_eq!(sent, wanted);
            assert!(!format!("{headers:?}").contains(&pledge));
        }
    }

    #[test]
    fn a_projects_refusals_park_until_its_limit_or_the_ledger_allows_it() {
        let parked =
            |status, slug: &str| InjectedRun::new().parks(&Refusal::new(status).with_slug(slug));
        for slug in [
            "project_limit_reached",
            "project_person_limit_reached",
            "project_owner_exhausted",
            "project_pledge_required",
        ] {
            assert_eq!(parked(402, slug), Park::UntilWoken, "{slug}");
        }
        for (status, slug) in [
            (429, "project_too_many_in_flight"),
            (503, "project_unavailable"),
            (503, "budget_unavailable"),
        ] {
            assert_eq!(parked(status, slug), Park::OnTimer(FIRST_PARK), "{slug}");
        }
        assert_eq!(parked(403, "project_refused"), Park::No);
    }

    #[tokio::test]
    async fn the_injector_refuses_a_call_that_names_no_run() {
        for run in [None, Some("")] {
            let err = InjectedRun::new()
                .headers(CredentialRequest { run, ..call() })
                .await
                .expect_err("no run, nothing sent");
            assert!(matches!(err, ModelError::InvalidRequest { .. }), "{err:?}");
            assert!(
                err.to_string()
                    .contains("a model call through the injector names no run"),
                "{err}"
            );
            assert!(!adam_error::Classify::is_retryable(&err));
        }
    }

    #[tokio::test]
    async fn the_injector_gives_up_after_a_rejection() {
        let after = InjectedRun::new()
            .rejected(
                CredentialRequest {
                    run: Some("run-root-1"),
                    ..call()
                },
                &Rejection {
                    status: 401,
                    ..Rejection::default()
                },
            )
            .await;
        assert_eq!(after, AfterRejection::GiveUp);
    }

    fn refusal(status: u16, slug: Option<&str>, retry_after: Option<u64>) -> Refusal {
        let refusal = Refusal::new(status).with_retry_after(retry_after.map(Duration::from_secs));
        match slug {
            Some(slug) => refusal.with_slug(slug),
            None => refusal,
        }
    }

    /// ADR 0067 decision 3, row by row.
    #[test]
    fn the_injector_parks_by_the_table() {
        let timer = |secs| Park::OnTimer(Duration::from_secs(secs));
        let table = [
            (refusal(401, Some("unauthenticated"), None), timer(30)),
            (refusal(403, Some("run_not_bound"), None), timer(30)),
            (refusal(403, Some("lease_expired"), None), timer(30)),
            // A known slug decides, whatever the status or a Retry-After with it.
            (refusal(403, Some("run_not_bound"), Some(600)), timer(30)),
            (refusal(402, Some("over_limit"), None), Park::UntilWoken),
            (
                refusal(402, Some("over_limit"), Some(600)),
                Park::UntilWoken,
            ),
            // A `402` is the person's limit reached whatever the gateway called it, and with no
            // problem document at all.
            (refusal(402, Some("model_locked"), None), Park::UntilWoken),
            (refusal(402, None, None), Park::UntilWoken),
            (refusal(429, Some("rate_limited"), None), timer(30)),
            (refusal(429, Some("rate_limited"), Some(5)), timer(30)),
            (refusal(429, Some("rate_limited"), Some(30)), timer(30)),
            (refusal(429, Some("rate_limited"), Some(120)), timer(120)),
            // Never past `MAX_PARK`, whatever the endpoint asks.
            (
                refusal(429, Some("rate_limited"), Some(86_400)),
                timer(86_400),
            ),
            (
                refusal(429, Some("rate_limited"), Some(86_401)),
                timer(86_400),
            ),
            (
                refusal(503, Some("unavailable"), Some(u64::MAX)),
                timer(86_400),
            ),
            (refusal(503, Some("unavailable"), None), timer(30)),
            (refusal(503, Some("unavailable"), Some(1)), timer(30)),
            (refusal(503, Some("unavailable"), Some(90)), timer(90)),
            (refusal(403, Some("model_locked"), None), Park::No),
            // The person's envelope (ADR 0104): an expired one waits for the next signed message; a
            // bad or missing pair is no park, whatever the status.
            (refusal(403, Some("prompt_expired"), None), Park::UntilWoken),
            (
                refusal(403, Some("prompt_expired"), Some(5)),
                Park::UntilWoken,
            ),
            (
                refusal(403, Some("prompt_signature_invalid"), None),
                Park::No,
            ),
            (
                refusal(401, Some("prompt_signature_required"), None),
                Park::No,
            ),
            (
                refusal(403, Some("prompt_signature_required"), None),
                Park::No,
            ),
            // A workload signature that is missing or refused heals as `unauthenticated` does.
            (refusal(401, Some("missing_identity"), None), timer(30)),
            (refusal(401, Some("signature_refused"), None), timer(30)),
            // A 401 or a 403 with no slug is `unauthenticated`.
            (refusal(401, None, None), timer(30)),
            (refusal(403, None, None), timer(30)),
            (refusal(403, None, Some(600)), timer(30)),
            // Anything else is no park.
            (refusal(401, Some("invalid_token"), None), Park::No),
            (refusal(400, None, None), Park::No),
            (refusal(404, None, None), Park::No),
            (refusal(429, None, Some(120)), Park::No),
            (refusal(500, None, None), Park::No),
            (refusal(503, None, Some(90)), Park::No),
        ];
        for (refusal, park) in table {
            assert_eq!(InjectedRun::new().parks(&refusal), park, "{refusal:?}");
        }
        assert_eq!(FIRST_PARK, Duration::from_secs(30));
        assert_eq!(MAX_PARK, Duration::from_secs(24 * 60 * 60));
        assert_eq!(MODEL_LOCKED_SLUG, "model_locked");
        assert_eq!(OVER_LIMIT_SLUG, "over_limit");
    }

    /// A problem type that is there but cannot be read is not "no problem type": it parks nothing,
    /// on a `401` or `403` too, where no type at all parks as `unauthenticated`.
    #[test]
    fn an_unreadable_problem_type_parks_nothing() {
        for status in [401, 402, 403, 429, 503] {
            let unreadable = Refusal::new(status)
                .with_problem(ProblemType::Unreadable)
                .with_retry_after(Some(Duration::from_secs(60)));
            assert_eq!(InjectedRun::new().parks(&unreadable), Park::No, "{status}");
            assert_eq!(unreadable.slug(), None);
        }
        assert_eq!(
            InjectedRun::new().parks(&Refusal::new(403).with_problem(ProblemType::Absent)),
            Park::OnTimer(FIRST_PARK)
        );
        assert_eq!(Refusal::new(403).problem, ProblemType::Absent);
        assert_eq!(
            Refusal::new(403).with_slug("over_limit").slug(),
            Some("over_limit")
        );
    }

    /// The default is no park: a wrong key fails as before (ADR 0058 decision 3), and an `Arc`
    /// forwards the provider's own answer.
    #[test]
    fn the_other_providers_never_park() {
        let shared: DynCredentials = Arc::new(StaticBearer::new(SecretString::from("sk-test")));
        let injected: DynCredentials = Arc::new(InjectedRun::new());
        for refusal in [
            refusal(401, Some("unauthenticated"), None),
            refusal(403, Some("run_not_bound"), None),
            refusal(402, Some("over_limit"), None),
            refusal(429, Some("rate_limited"), Some(120)),
            refusal(503, Some("unavailable"), Some(90)),
            refusal(401, None, None),
        ] {
            assert_eq!(
                StaticBearer::new(SecretString::from("sk-test")).parks(&refusal),
                Park::No
            );
            assert_eq!(RenewingCredentials::new().parks(&refusal), Park::No);
            assert_eq!(shared.parks(&refusal), Park::No);
            assert_eq!(
                Arc::new(shared.clone()).parks(&refusal),
                Park::No,
                "an Arc of an Arc"
            );
            assert_eq!(
                injected.parks(&refusal),
                InjectedRun::new().parks(&refusal),
                "an Arc forwards"
            );
        }
        assert_ne!(
            injected.parks(&refusal(401, None, None)),
            Park::No,
            "the forwarding is not the default"
        );
    }

    #[tokio::test]
    async fn static_bearer_sends_the_key_and_an_empty_one_sends_nothing() {
        let set = StaticBearer::new(SecretString::from("sk-test"))
            .headers(call())
            .await
            .unwrap();
        let got: Vec<_> = set
            .iter()
            .map(|(n, v)| (n.to_owned(), v.expose_secret().to_owned()))
            .collect();
        assert_eq!(
            got,
            vec![("authorization".to_owned(), "Bearer sk-test".to_owned())]
        );
        assert!(
            StaticBearer::new(SecretString::from(""))
                .headers(call())
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// ADR 0097: a wire that does not send `Authorization: Bearer` names its own key header and
    /// its fixed companions (Anthropic: `x-api-key`, `anthropic-version`).
    #[tokio::test]
    async fn a_key_header_of_the_wires_choice_replaces_the_bearer() {
        let provider = StaticKeyHeader::new("x-api-key", SecretString::from("sk-ant-test"))
            .with_header("anthropic-version", "2023-06-01");
        let set = provider.headers(call()).await.unwrap();
        let got: Vec<_> = set
            .iter()
            .map(|(n, v)| (n.to_owned(), v.expose_secret().to_owned()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("x-api-key".to_owned(), "sk-ant-test".to_owned()),
                ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
            ]
        );
        assert!(
            set.iter()
                .all(|(n, _)| !n.eq_ignore_ascii_case("authorization")),
            "no bearer beside it"
        );

        // A later companion of the same name replaces the earlier; an empty key sends no key
        // header and still the companions; a fixed key gives up after a rejection; no `Debug`
        // shows the key.
        let again = provider
            .clone()
            .with_header("Anthropic-Version", "2099-01-01");
        let version: Vec<_> = again
            .headers(call())
            .await
            .unwrap()
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("anthropic-version"))
            .map(|(_, v)| v.expose_secret().to_owned())
            .collect();
        assert_eq!(version, ["2099-01-01"]);
        let keyless = StaticKeyHeader::new("x-api-key", SecretString::from(""))
            .with_header("anthropic-version", "2023-06-01");
        let names: Vec<_> = keyless
            .headers(call())
            .await
            .unwrap()
            .iter()
            .map(|(n, _)| n.to_owned())
            .collect();
        assert_eq!(names, ["anthropic-version"]);
        assert_eq!(
            provider
                .rejected(
                    call(),
                    &Rejection {
                        status: 401,
                        ..Rejection::default()
                    }
                )
                .await,
            AfterRejection::GiveUp
        );
        assert!(!format!("{provider:?}").contains("sk-ant-test"));
        assert!(format!("{provider:?}").contains("x-api-key"));
    }

    #[tokio::test]
    async fn a_fixed_key_gives_up_after_a_rejection() {
        let after = StaticBearer::new(SecretString::from("sk-test"))
            .rejected(
                call(),
                &Rejection {
                    status: 401,
                    ..Rejection::default()
                },
            )
            .await;
        assert_eq!(after, AfterRejection::GiveUp);
    }

    #[test]
    fn debug_never_shows_a_value() {
        let headers = CredentialHeaders::bearer(&SecretString::from("sk-secret"))
            .with("dpop", SecretString::from("proof-secret"));
        let shown = format!(
            "{headers:?} {:?}",
            StaticBearer::new(SecretString::from("sk-secret"))
        );
        assert!(!shown.contains("secret"), "{shown}");
        assert!(
            shown.contains("authorization") && shown.contains("dpop"),
            "{shown}"
        );
    }

    #[test]
    fn a_later_header_replaces_one_of_the_same_name() {
        let headers = CredentialHeaders::bearer(&SecretString::from("a"))
            .with("Authorization", SecretString::from("Bearer b"));
        let values: Vec<_> = headers
            .iter()
            .map(|(_, v)| v.expose_secret().to_owned())
            .collect();
        assert_eq!(values, vec!["Bearer b".to_owned()]);
    }

    #[tokio::test]
    async fn the_double_renews_after_each_rejection() {
        let c = RenewingCredentials::new();
        let first = c.headers(call()).await.unwrap();
        assert_eq!(
            first.iter().next().unwrap().1.expose_secret(),
            "Bearer token-1"
        );
        let rejection = Rejection {
            status: 401,
            ..Rejection::default()
        };
        assert_eq!(c.rejected(call(), &rejection).await, AfterRejection::Retry);
        let second = c.headers(call()).await.unwrap();
        assert_eq!(
            second.iter().next().unwrap().1.expose_secret(),
            "Bearer token-2"
        );
        assert_eq!(c.issued(), 2);
        assert_eq!(c.rejections(), vec![rejection]);
    }
}
