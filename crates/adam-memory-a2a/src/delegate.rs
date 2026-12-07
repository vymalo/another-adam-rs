//! The connection to the delegate: where it may be, the token, the card, and one task.
//!
//! Everything that is a fact about the deployment (the URL and the token) is decided in
//! [`Delegate::new`], so a pass cannot be built without them. The token is a [`SecretString`]:
//! it is exposed once, to the interceptor that adds `Authorization: Bearer`, and never appears in a
//! log line, an error, a `Debug` or the request.

use std::time::Duration;

use a2a::{
    A2AError, AgentCard, CancelTaskRequest, GetTaskRequest, Message, Part, PartContent, Role,
    SendMessageConfiguration, SendMessageRequest, SendMessageResponse, Task, TaskState, error_code,
};
use a2a_client::auth::AuthInterceptor;
use a2a_client::jsonrpc::JsonRpcTransportFactory;
use a2a_client::rest::RestTransportFactory;
use a2a_client::{A2AClient, A2AClientFactory, Transport};
use adam_error::{Classify, ErrorClass};
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;
use tokio::time::Instant;
use url::{Host, Url};

use crate::wire::{
    MAX_ANSWER_BYTES, MEDIA_TYPE, PROMOTION_EXTENSION, PromotionRequest, PromotionVerdicts,
};

const MAX_CARD_BYTES: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ERROR_TEXT: usize = 200;

/// The code the adam A2A server answers a missing or wrong bearer token with (A2A has no code of
/// its own for it).
const UNAUTHORIZED_CODE: i32 = -32000;

/// Why a delegate cannot be configured. Raised before anything connects: no URL or token, no pass.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The URL does not parse.
    #[error("the delegate's URL is not a URL")]
    NotAUrl,
    /// The URL is not `http` or `https`, or has no host.
    #[error("the delegate's URL must be https (or http on a loopback host)")]
    NotHttp,
    /// The URL carries a user name or password.
    #[error("the delegate's URL must not carry credentials")]
    Credentials,
    /// Plain `http` to a host that is not this machine.
    #[error("the delegate's URL is plain http to a host that is not loopback")]
    Insecure,
    /// The token is empty after trimming.
    #[error("the delegate's token is empty")]
    EmptyToken,
    /// The token holds a byte that cannot be in a bearer token.
    #[error("the delegate's token is not a bearer token")]
    NotAToken,
}

impl Classify for ConfigError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}

/// Why a delegated pass failed. The class says what the schedule does next; no variant holds the
/// token, and a delegate's own words are cut and never fill a field the pass writes.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum DelegateError {
    /// The card does not declare the extension: nothing was sent.
    #[error("the delegate's card does not declare the promotion/v1 extension")]
    NotSupported,
    /// No answer within the deadline; the task was cancelled, best effort.
    #[error("the delegate did not answer within {0:?}")]
    Timeout(Duration),
    /// The delegate could not be reached, or refused or failed the task.
    #[error("{what}")]
    Failed {
        /// What to do about it.
        class: ErrorClass,
        /// What happened, without the token.
        what: String,
    },
    /// The delegate answered, and the answer is not a valid `verdicts/v1` for this request.
    #[error("the delegate's answer is not valid: {0}")]
    Answer(String),
}

impl DelegateError {
    fn failed(class: ErrorClass, what: impl Into<String>) -> Self {
        Self::Failed {
            class,
            what: what.into(),
        }
    }

    fn a2a(action: &str, error: &A2AError) -> Self {
        let class = class_of(error.code);
        Self::failed(
            class,
            format!(
                "cannot {action} the delegate: error {} {}",
                error.code,
                cut(&error.message, MAX_ERROR_TEXT)
            ),
        )
    }
}

impl Classify for DelegateError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::NotSupported => ErrorClass::Unsupported,
            Self::Timeout(_) => ErrorClass::Transient,
            Self::Failed { class, .. } => *class,
            Self::Answer(_) => ErrorClass::Invalid,
        }
    }
}

/// The class of an A2A error code: a transport failure or a fault on the delegate's side may heal;
/// what it answered on purpose does not.
fn class_of(code: i32) -> ErrorClass {
    match code {
        UNAUTHORIZED_CODE => ErrorClass::Unauthenticated,
        error_code::UNSUPPORTED_OPERATION
        | error_code::METHOD_NOT_FOUND
        | error_code::EXTENSION_SUPPORT_REQUIRED
        | error_code::VERSION_NOT_SUPPORTED
        | error_code::CONTENT_TYPE_NOT_SUPPORTED => ErrorClass::Unsupported,
        error_code::INVALID_PARAMS | error_code::INVALID_REQUEST | error_code::PARSE_ERROR => {
            ErrorClass::Invalid
        }
        _ => ErrorClass::Transient,
    }
}

fn cut(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Whether `url` points at this machine.
fn is_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Where the delegate is, how to authenticate to it and how long a pass may wait for it.
///
/// Built by [`Delegate::new`], which refuses a URL that is not `https` (or `http` on loopback), that
/// carries credentials, and a token that is empty or could not be sent as a bearer token.
#[derive(Clone)]
pub struct Delegate {
    base: Url,
    token: SecretString,
    timeout: Duration,
    poll_first: Duration,
    poll_max: Duration,
}

impl std::fmt::Debug for Delegate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delegate")
            .field("url", &self.shown())
            .field("token", &"[REDACTED]")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Delegate {
    /// A delegate at `url` (its A2A endpoint: the agent card is read from
    /// `<url>/.well-known/agent-card.json`) authenticated by the bearer `token`.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for a URL that is not `https` (or loopback `http`) or holds credentials, and
    /// for a token that is empty or not printable ASCII.
    pub fn new(url: &str, token: SecretString) -> Result<Self, ConfigError> {
        let base = Url::parse(url.trim()).map_err(|_| ConfigError::NotAUrl)?;
        if !matches!(base.scheme(), "http" | "https") || base.host().is_none() {
            return Err(ConfigError::NotHttp);
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(ConfigError::Credentials);
        }
        if base.scheme() == "http" && !is_local(&base) {
            return Err(ConfigError::Insecure);
        }
        let trimmed = token.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(ConfigError::EmptyToken);
        }
        if !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ConfigError::NotAToken);
        }
        let token = SecretString::from(trimmed.to_owned());
        Ok(Self {
            base,
            token,
            timeout: Duration::from_secs(600),
            poll_first: Duration::from_millis(500),
            poll_max: Duration::from_secs(10),
        })
    }

    /// How long one exchange may take, the card and the task together (default 10 minutes).
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The pause before the first look at a working task and the longest pause between looks
    /// (defaults 500 ms and 10 s; each pause is one and a half times the last).
    #[must_use]
    pub fn poll(mut self, first: Duration, max: Duration) -> Self {
        self.poll_first = first;
        self.poll_max = max.max(first);
        self
    }

    /// The URL as it can be shown: no query, no fragment.
    fn shown(&self) -> String {
        let mut url = self.base.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.to_string()
    }

    fn card_url(&self) -> String {
        format!(
            "{}/.well-known/agent-card.json",
            self.base.as_str().trim_end_matches('/')
        )
    }

    /// One exchange: read the card, check the extension, send `request`, and wait for the answer.
    ///
    /// # Errors
    ///
    /// [`DelegateError`]; nothing was written anywhere, so the caller keeps its watermark.
    pub(crate) async fn exchange(
        &self,
        request: &PromotionRequest,
    ) -> Result<PromotionVerdicts, DelegateError> {
        let deadline = Instant::now() + self.timeout;
        let timed_out = || DelegateError::Timeout(self.timeout);
        let client = tokio::time::timeout_at(deadline, self.connect())
            .await
            .map_err(|_| timed_out())??;
        let mut task: Option<String> = None;
        let outcome =
            tokio::time::timeout_at(deadline, self.converse(&client, request, &mut task)).await;
        match outcome {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(error)) => {
                if let Some(id) = &task {
                    cancel(&client, id).await;
                }
                Err(error)
            }
            Err(_) => {
                if let Some(id) = &task {
                    cancel(&client, id).await;
                }
                Err(timed_out())
            }
        }
    }

    async fn connect(&self) -> Result<A2AClient<Box<dyn Transport>>, DelegateError> {
        let http = reqwest::Client::builder()
            // A redirect could carry the request, and the token, somewhere nobody named.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("adam-memory-a2a/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| {
                DelegateError::failed(
                    ErrorClass::Internal,
                    format!("cannot build an HTTP client: {}", e.without_url()),
                )
            })?;
        let mut card = self.fetch_card(&http).await?;
        if !declares(&card) {
            return Err(DelegateError::NotSupported);
        }
        let offered = card.supported_interfaces.len();
        // The token goes only where the operator configured it: another origin is never called.
        card.supported_interfaces
            .retain(|interface| self.same_origin(&interface.url));
        if card.supported_interfaces.is_empty() {
            return Err(DelegateError::failed(
                ErrorClass::Unsupported,
                format!(
                    "the delegate's card offers no interface on the configured origin \
                     ({offered} offered)"
                ),
            ));
        }
        A2AClientFactory::builder()
            .no_defaults()
            .register(std::sync::Arc::new(JsonRpcTransportFactory::new(Some(
                http.clone(),
            ))))
            .register(std::sync::Arc::new(RestTransportFactory::new(Some(http))))
            .with_interceptor(std::sync::Arc::new(AuthInterceptor::bearer(
                self.token.expose_secret().to_owned(),
            )))
            .with_interceptor(std::sync::Arc::new(AuthInterceptor::custom(
                "A2A-Extensions",
                PROMOTION_EXTENSION,
            )))
            .build()
            .create_from_card(&card)
            .await
            .map_err(|e| DelegateError::a2a("connect to", &e))
    }

    fn same_origin(&self, url: &str) -> bool {
        Url::parse(url).is_ok_and(|url| {
            url.username().is_empty()
                && url.password().is_none()
                && url.origin() == self.base.origin()
        })
    }

    async fn fetch_card(&self, http: &reqwest::Client) -> Result<AgentCard, DelegateError> {
        let mut response = http
            .get(self.card_url())
            .header(reqwest::header::ACCEPT, "application/json")
            .bearer_auth(self.token.expose_secret())
            .send()
            .await
            .map_err(|e| {
                DelegateError::failed(
                    ErrorClass::Transient,
                    format!("cannot fetch the delegate's card: {}", e.without_url()),
                )
            })?;
        let status = response.status();
        if !status.is_success() {
            let class = if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                ErrorClass::Unauthenticated
            } else {
                ErrorClass::Transient
            };
            return Err(DelegateError::failed(
                class,
                format!("the delegate's card answered HTTP {status}"),
            ));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| {
            DelegateError::failed(
                ErrorClass::Transient,
                format!("cannot read the delegate's card: {}", e.without_url()),
            )
        })? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_CARD_BYTES {
                return Err(DelegateError::failed(
                    ErrorClass::Invalid,
                    format!("the delegate's card is over {MAX_CARD_BYTES} bytes"),
                ));
            }
        }
        serde_json::from_slice(&body).map_err(|_| {
            DelegateError::failed(
                ErrorClass::Invalid,
                "the delegate's card is not a valid card",
            )
        })
    }

    async fn converse(
        &self,
        client: &A2AClient<Box<dyn Transport>>,
        request: &PromotionRequest,
        task_id: &mut Option<String>,
    ) -> Result<PromotionVerdicts, DelegateError> {
        let data = serde_json::to_value(request).map_err(|e| {
            DelegateError::failed(
                ErrorClass::Internal,
                format!("cannot encode the request: {e}"),
            )
        })?;
        let mut message = Message::new(
            Role::User,
            vec![Part::data(data).with_media_type(MEDIA_TYPE)],
        );
        // Derived from the pass id: a retry of one pass is one task at a delegate that deduplicates.
        message.message_id = format!("promo:{}", request.pass_id);
        message.extensions = Some(vec![PROMOTION_EXTENSION.to_owned()]);
        let send = SendMessageRequest {
            message,
            configuration: Some(SendMessageConfiguration {
                accepted_output_modes: None,
                task_push_notification_config: None,
                history_length: Some(0),
                return_immediately: Some(true),
            }),
            metadata: None,
            tenant: None,
        };
        let sent = client
            .send_message(&send)
            .await
            .map_err(|e| DelegateError::a2a("send the candidates to", &e))?;
        let mut task = match sent {
            SendMessageResponse::Task(task) => task,
            SendMessageResponse::Message(_) => {
                return Err(DelegateError::Answer(
                    "the delegate answered with a message, not a task".to_owned(),
                ));
            }
        };
        *task_id = Some(task.id.clone());
        let mut pause = self.poll_first;
        loop {
            match &task.status.state {
                TaskState::Completed => return answer_of(&task),
                TaskState::Unspecified | TaskState::Submitted | TaskState::Working => {}
                TaskState::Failed => {
                    return Err(DelegateError::failed(
                        ErrorClass::Transient,
                        "the delegate's task failed",
                    ));
                }
                TaskState::Canceled => {
                    return Err(DelegateError::failed(
                        ErrorClass::Transient,
                        "the delegate's task was cancelled",
                    ));
                }
                TaskState::Rejected => {
                    return Err(DelegateError::failed(
                        ErrorClass::Rejected,
                        "the delegate rejected the task",
                    ));
                }
                // A delegate that asks for something cannot judge: nobody is there to answer.
                TaskState::InputRequired | TaskState::AuthRequired => {
                    return Err(DelegateError::failed(
                        ErrorClass::Rejected,
                        "the delegate asked for input or authorization the pass cannot give",
                    ));
                }
            }
            tokio::time::sleep(pause).await;
            pause = (pause + pause / 2).min(self.poll_max);
            task = client
                .get_task(&GetTaskRequest {
                    id: task.id.clone(),
                    history_length: Some(0),
                    tenant: None,
                })
                .await
                .map_err(|e| DelegateError::a2a("look at the task on", &e))?;
        }
    }
}

/// Whether the card lists the extension.
fn declares(card: &AgentCard) -> bool {
    card.capabilities
        .extensions
        .iter()
        .flatten()
        .any(|extension| extension.uri == PROMOTION_EXTENSION)
}

/// The answer of a completed task: one artifact holding one `DataPart`, parsed whole.
fn answer_of(task: &Task) -> Result<PromotionVerdicts, DelegateError> {
    let bad = |why: &str| DelegateError::Answer(why.to_owned());
    let artifacts = task.artifacts.as_deref().unwrap_or_default();
    let [artifact] = artifacts else {
        return Err(bad("expected exactly one artifact"));
    };
    let [part] = artifact.parts.as_slice() else {
        return Err(bad("expected exactly one part in the artifact"));
    };
    let PartContent::Data(value) = &part.content else {
        return Err(bad("the part is not a DataPart"));
    };
    let size = serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_ANSWER_BYTES {
        return Err(bad("the answer is over the size bound"));
    }
    serde_json::from_value(value.clone())
        .map_err(|e| DelegateError::Answer(format!("not a verdicts/v1 document: {e}")))
}

/// Ask the delegate to stop `task`: best effort, bounded, and said in the log either way.
async fn cancel(client: &A2AClient<Box<dyn Transport>>, task: &str) {
    let request = CancelTaskRequest {
        id: task.to_owned(),
        metadata: None,
        tenant: None,
    };
    let attempt = client.cancel_task(&request);
    match tokio::time::timeout(CANCEL_TIMEOUT, attempt).await {
        Ok(Ok(_)) => tracing::info!("cancelled the delegate's task"),
        Ok(Err(error)) => {
            tracing::warn!(code = error.code, "could not cancel the delegate's task");
        }
        Err(_) => tracing::warn!("cancelling the delegate's task timed out"),
    }
}
