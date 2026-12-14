//! What the model wires of adam-rs share ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)).
//!
//! A wire crate (`adam-model-openai` for chat completions, and the ones for Responses and Messages
//! after it) owns its request body, its streamed events and its reading of a response. It owns no
//! HTTP. This crate is the HTTP:
//!
//! * [`HttpEndpoint`]: the client of one endpoint (the URL, no redirect, default headers, the CA
//!   roots, the timeouts), the credentials asked for each call
//!   ([`adam_model::ModelCredentials`], so a signer, a renewing token or a fixed key plug in the
//!   same way for every wire) and the one `401` retry, the refusal of a status of 400 or above and
//!   the mapping of every other status onto a classed [`adam_model::ModelError`].
//! * [`sse`]: the framing of server-sent events under caps, and the driver that turns a body into
//!   [`adam_model::ModelDelta`]s through the wire's [`SseDecoder`].
//! * [`errors`]: the status mapping, the problem types and `Retry-After` on their own, for a wire
//!   that reads an in-band error object ([`from_error_object`]).
//! * [`HttpConfigError`], [`ExtraRoots`], [`endpoint_for_logs`] and the response caps.
//!
//! # What a wire passes in
//!
//! * the **endpoint id prefix** (`openai`, and one of its own per wire): the id of an endpoint is
//!   that prefix and a fingerprint of its base URL, so two wires on one URL never share a binding
//!   ([`endpoint_id`]);
//! * the **path** appended to the base URL (`/chat/completions`);
//! * the **user agent**;
//! * the **credentials**, a [`adam_model::ModelCredentials`]. The header is the provider's choice:
//!   [`adam_model::StaticBearer`] sends `Authorization: Bearer`, [`adam_model::StaticKeyHeader`]
//!   sends a key under the name a wire needs (`x-api-key`) with fixed companions
//!   (`anthropic-version`). [`adam_model::InjectedRun`] is a provider too: no key, the run's id and the
//!   person's envelope with its binding.
//!
//! No retries: failures are mapped onto [`adam_model::ModelError`] and returned; the runtime decides
//! ([`adam_error::Classify::is_retryable`]).

#![warn(missing_docs)]

pub mod batch;
mod client;
pub mod errors;
pub mod sse;

use std::fmt;
use std::time::Duration;

use adam_error::{BoxError, Classify, ErrorClass};
use reqwest::header::HeaderMap;

pub use client::{
    BoundedBody, HttpEndpoint, MAX_BODY_BYTES, Method, Post, Settings, read_body, transport_error,
};
pub use errors::{
    busy_wait, from_error_object, from_http, parse_retry_after, problem_type, refusal_code,
};
pub use sse::SseDecoder;

/// `url` as a log line may show it: its scheme, host and port, nothing else. A gateway's address is
/// often a secret of the deployment (an internal host, a path that names a tenant, a key in the
/// query or the user part), so no `Debug` of this crate or of a configuration built on it prints
/// more. `"<unset>"` for a blank `url` and `"<set>"` for one that is not an absolute URL with a
/// host, which says that something is configured and nothing of what.
#[must_use]
pub fn endpoint_for_logs(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return "<unset>".to_owned();
    }
    match reqwest::Url::parse(url) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => match parsed.port() {
                Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
                None => format!("{}://{host}", parsed.scheme()),
            },
            None => "<set>".to_owned(),
        },
        Err(_) => "<set>".to_owned(),
    }
}

/// The stable id of the endpoint at `base`: `prefix`, `:` and the first 16 hexadecimal digits of
/// the SHA-256 of the normalised base URL. A provider's opaque members go back only to the endpoint
/// (and model alias, and wire) that produced them, and this is how a client recognises its own.
/// Each wire passes a prefix of its own (`openai` for chat completions, which journals written
/// before the other wires bind to), so two wires on one URL never share an id. It is not a secret,
/// but a fingerprint of the base URL: it confirms a guess.
#[must_use]
pub fn endpoint_id(prefix: &str, base: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(base.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{prefix}:{}", &hex[..16])
}

/// The configuration could not be turned into a client.
///
/// Classified as [`ErrorClass::Invalid`] (the configuration is wrong), except
/// [`Client`](Self::Client), which is [`ErrorClass::Internal`]. No message carries the URL or
/// the key, which may hold credentials.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HttpConfigError {
    /// `base_url` is not an absolute http(s) URL.
    #[error("invalid base_url: {reason}")]
    InvalidBaseUrl {
        /// What is wrong with it.
        reason: String,
        /// The parser's own error, when there is one.
        #[source]
        source: Option<BoxError>,
    },
    /// An entry of `extra_headers` is not a valid HTTP header.
    #[error("invalid header `{0}`")]
    InvalidHeader(String),
    /// The API key contains characters that cannot appear in a header.
    #[error("api_key is not a valid bearer token")]
    InvalidApiKey,
    /// The extra request body sets a member the runtime owns.
    #[error("the extra request body may not set `{0}`: the runtime owns it")]
    ReservedBodyKey(String),
    /// The wire (`MODEL_WIRE`) names a protocol no client is built for yet.
    #[error("the `{0}` model wire is not built yet")]
    UnsupportedWire(String),
    /// The CA file of the model endpoint (`MODEL_CA_FILE`) cannot be used: it cannot be read, is
    /// not PEM, holds no certificate, or holds one the TLS backend refuses.
    #[error("the model endpoint's CA file cannot be used: {reason}")]
    InvalidCaFile {
        /// What is wrong with it.
        reason: String,
        /// The reader's or the TLS backend's own error, when there is one.
        #[source]
        source: Option<BoxError>,
    },
    /// The CA file of the model endpoint is larger than [`MAX_CA_FILE_BYTES`]: no bundle of
    /// roots is, so it is not one.
    #[error("the model endpoint's CA file is over {limit} bytes")]
    CaFileTooLarge {
        /// The cap, [`MAX_CA_FILE_BYTES`].
        limit: u64,
    },
    /// An entry of `extra_headers` names a header that carries a credential (`authorization`,
    /// `proxy-authorization`): credentials come from the provider alone ([ADR 0058], and ADR 0067
    /// decision 1: with an injector nothing in the process may send one).
    ///
    /// [ADR 0058]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md
    #[error("extra header `{0}` carries a credential: credentials come from the provider")]
    CredentialHeader(String),
    /// `MODEL_AUTH=leaf` and the client was asked for without the process's leaf: a call would go out
    /// unsigned, so no client is built (ADR 0109).
    #[error("MODEL_AUTH=leaf, but the process holds no leaf to sign with")]
    NoLeaf,
    /// The HTTP client could not be built (for example, no TLS backend).
    #[error("could not build the HTTP client")]
    Client(#[source] BoxError),
}

impl Classify for HttpConfigError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::InvalidBaseUrl { .. }
            | Self::InvalidHeader(_)
            | Self::InvalidApiKey
            | Self::InvalidCaFile { .. }
            | Self::CaFileTooLarge { .. }
            | Self::CredentialHeader(_)
            | Self::ReservedBodyKey(_)
            | Self::UnsupportedWire(_)
            | Self::NoLeaf => ErrorClass::Invalid,
            Self::Client(_) => ErrorClass::Internal,
        }
    }
}

/// The largest CA file [`ExtraRoots::read`] reads: 1 MiB, far above any bundle of roots.
pub const MAX_CA_FILE_BYTES: u64 = 1 << 20;

fn ca_error(reason: &str, source: Option<BoxError>) -> HttpConfigError {
    HttpConfigError::InvalidCaFile {
        reason: reason.to_owned(),
        source,
    }
}

/// Certificates trusted for the model endpoint beside the default roots: the PEM file of
/// `MODEL_CA_FILE` ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)
/// decision 9), for [`HttpEndpoint::with_extra_roots`]. Only the model endpoint's client
/// trusts them. Its `Debug` says how many.
#[derive(Clone)]
pub struct ExtraRoots(pub(crate) Vec<reqwest::Certificate>);

impl ExtraRoots {
    /// The certificates of a PEM bundle. Checked here, with the TLS backend, so a bad file fails
    /// at startup and never at the first call.
    ///
    /// # Errors
    ///
    /// [`HttpConfigError::InvalidCaFile`] when the text is not PEM, holds no certificate, or
    /// holds one the TLS backend refuses.
    pub fn from_pem(pem: &[u8]) -> Result<Self, HttpConfigError> {
        let certs = reqwest::Certificate::from_pem_bundle(pem)
            .map_err(|e| ca_error("it is not PEM", Some(Box::new(e.without_url()))))?;
        if certs.is_empty() {
            return Err(ca_error("it holds no certificate", None));
        }
        let roots = Self(certs);
        client::build_http(
            &HeaderMap::new(),
            "adam-model-http",
            Duration::from_secs(1),
            Some(&roots),
        )
        .map_err(|e| {
            ca_error(
                "it holds a certificate the TLS backend refuses",
                Some(Box::new(e)),
            )
        })?;
        Ok(roots)
    }

    /// The certificates of the PEM file at `path`.
    ///
    /// # Errors
    ///
    /// [`HttpConfigError::InvalidCaFile`] when the file cannot be read, or as
    /// [`from_pem`](Self::from_pem); [`HttpConfigError::CaFileTooLarge`] for a file over
    /// [`MAX_CA_FILE_BYTES`], which is not read past the cap.
    pub fn read(path: &std::path::Path) -> Result<Self, HttpConfigError> {
        use std::io::Read as _;
        let unreadable = |e: std::io::Error| {
            let reason = format!("it cannot be read: {e}");
            ca_error(&reason, Some(Box::new(e)))
        };
        let file = std::fs::File::open(path).map_err(unreadable)?;
        let mut pem = Vec::new();
        file.take(MAX_CA_FILE_BYTES + 1)
            .read_to_end(&mut pem)
            .map_err(unreadable)?;
        if pem.len() as u64 > MAX_CA_FILE_BYTES {
            return Err(HttpConfigError::CaFileTooLarge {
                limit: MAX_CA_FILE_BYTES,
            });
        }
        Self::from_pem(&pem)
    }

    /// How many certificates.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there is none (never, for a value [`from_pem`](Self::from_pem) gave).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ExtraRoots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ExtraRoots").field(&self.0.len()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_error_class_table() {
        #[derive(Debug, thiserror::Error)]
        #[error("build")]
        struct Build;
        // Exhaustive: a new variant forces a class decision here.
        let expected = |e: &HttpConfigError| match e {
            HttpConfigError::InvalidBaseUrl { .. } => ErrorClass::Invalid,
            HttpConfigError::InvalidHeader(_) => ErrorClass::Invalid,
            HttpConfigError::InvalidApiKey => ErrorClass::Invalid,
            HttpConfigError::ReservedBodyKey(_) => ErrorClass::Invalid,
            HttpConfigError::UnsupportedWire(_) => ErrorClass::Invalid,
            HttpConfigError::InvalidCaFile { .. } => ErrorClass::Invalid,
            HttpConfigError::CaFileTooLarge { .. } => ErrorClass::Invalid,
            HttpConfigError::CredentialHeader(_) => ErrorClass::Invalid,
            HttpConfigError::NoLeaf => ErrorClass::Invalid,
            HttpConfigError::Client(_) => ErrorClass::Internal,
        };
        for e in [
            HttpConfigError::InvalidBaseUrl {
                reason: "x".into(),
                source: None,
            },
            HttpConfigError::InvalidHeader("x".into()),
            HttpConfigError::InvalidApiKey,
            HttpConfigError::ReservedBodyKey("model".into()),
            HttpConfigError::UnsupportedWire("anthropic".into()),
            HttpConfigError::InvalidCaFile {
                reason: "x".into(),
                source: None,
            },
            HttpConfigError::CaFileTooLarge { limit: 1 },
            HttpConfigError::CredentialHeader("authorization".into()),
            HttpConfigError::NoLeaf,
            HttpConfigError::Client(Box::new(Build)),
        ] {
            assert_eq!(e.class(), expected(&e), "{e}");
            assert!(!e.is_retryable());
        }
    }

    #[test]
    fn the_endpoint_id_is_stable_short_prefixed_and_never_the_url() {
        let first = endpoint_id("openai", "https://gw.example/v1");
        assert_eq!(
            first,
            endpoint_id("openai", "https://gw.example/v1"),
            "stable"
        );
        assert!(first.starts_with("openai:"), "{first}");
        assert_eq!(first.len(), "openai:".len() + 16, "{first}");
        assert!(
            first["openai:".len()..]
                .chars()
                .all(|c| c.is_ascii_hexdigit())
        );
        assert!(!first.contains("gw.example"), "{first}");
        assert_ne!(
            first,
            endpoint_id("openai", "https://gw.example/v2"),
            "another path"
        );
        // The same URL on another wire is another endpoint: two wires never share a binding.
        let responses = endpoint_id("responses", "https://gw.example/v1");
        assert!(responses.starts_with("responses:"), "{responses}");
        assert_ne!(first, responses);
        assert_eq!(
            first["openai:".len()..],
            responses["responses:".len()..],
            "one fingerprint"
        );
    }

    /// A journal written before the other wires existed holds `openai:` plus this fingerprint of
    /// the base URL, and must still bind: the bytes of the id are part of the journal.
    #[test]
    fn the_chat_completions_id_is_what_journals_already_hold() {
        assert_eq!(
            endpoint_id("openai", "https://gw.example/v1"),
            "openai:13a002d47f94c1f2"
        );
    }

    #[test]
    fn a_gateways_address_shows_its_scheme_host_and_port_only() {
        assert_eq!(
            endpoint_for_logs("https://api.example.com/v1"),
            "https://api.example.com"
        );
        assert_eq!(
            endpoint_for_logs("http://localhost:8080/v1"),
            "http://localhost:8080"
        );
        assert_eq!(endpoint_for_logs("  "), "<unset>");
        assert_eq!(endpoint_for_logs("not a url"), "<set>");
        assert_eq!(endpoint_for_logs("mailto:someone@example.com"), "<set>");
    }
}
