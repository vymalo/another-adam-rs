//! Every model request signed: [`SignedRequests`] wraps the credentials of a model client and adds
//! adam's request signature ([`TURN_SIGNATURE_HEADER`], a detached `COSE_Sign1`) to each call
//! ([ADR 0068], *Amended 2026-12-01 (the request signature as COSE)*).
//!
//! [ADR 0068]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md

use std::fmt;
use std::sync::Arc;

use adam_core::turn::{
    CurrentKey, DynRunKeys, DynTurnKeys, KeyId, KeySet, ModelCall, Signature, TurnKeyError,
    TurnKeys, sign_request,
};
use async_trait::async_trait;
use secrecy::SecretString;

pub use adam_core::turn::TURN_SIGNATURE_HEADER;

use crate::credentials::with_prompt;
use crate::{
    AfterRejection, CredentialHeaders, CredentialRequest, DynCredentials, ModelCredentials,
    ModelError, Park, RUN_HEADER, Refusal, Rejection,
};

/// The credentials of `inner`, and on **every** call the headers a verifier in front of the model
/// checks it with:
///
/// | Header | Value |
/// |---|---|
/// | `X-Run-Id` | the call's root run ([`CredentialRequest::run`]) |
/// | `Prompt-Statement`, `Prompt-User-Signature` | the run's values, when it has them, byte for byte ([`PromptStatement`](crate::PromptStatement)) |
/// | `Turn-Signature` | adam's signature of this request: a detached `COSE_Sign1` over its run, method, path, query, the SHA-256 of its exact body and the prompt's 8-byte nonce, with the time and a nonce in its header, signed by the [`KeySource`] ([`adam_core::turn::sign_request`]) |
///
/// Each call and each attempt is signed anew, so a retry after a `401` carries a new signature. The
/// key is named by its 8-byte id ([`KeyIdentity::cose_kid`](adam_core::turn::KeyIdentity::cose_kid)):
/// for a key a certificate names, the first 8 bytes of the SHA-256 of the leaf. No chain travels
/// with the call.
///
/// **It fails closed**: a call it cannot sign is not sent. A call that names no run, a URL with no
/// request target, a prompt statement with no 8-byte nonce (a JWS, [`PromptStatement::prompt_nonce`](crate::PromptStatement::prompt_nonce))
/// is [`ModelError::InvalidRequest`]; keys that cannot be reached are a transient error (the call is
/// retried as a model outage is); keys that refuse are [`ModelError::Auth`]. A run with no prompt
/// statement is signed with the prompt's nonce `null`.
///
/// Refusals and parks are `inner`'s. Its `Debug` names the source and the keys' kind, nothing else.
pub struct SignedRequests {
    inner: DynCredentials,
    source: KeySource,
}

/// Which key signs a model request ([ADR 0086] decision 4).
///
/// Closed on purpose: the request path handles each source, and a new one must fail to compile.
/// [`new`](SignedRequests::new) takes [`Process`](Self::Process), the process's turn keys, so a
/// host that gives none signs exactly as it did before a run had a certificate.
///
/// [ADR 0086]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0086-a-run-signs-its-model-requests-with-a-certificate.md
#[derive(Clone, Debug)]
pub enum KeySource {
    /// The process's turn keys ([ADR 0068]): one key for every run the process steps.
    ///
    /// [ADR 0068]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md
    Process(DynTurnKeys),
    /// The run's own key, named by a certificate a CA issued for it ([ADR 0086]).
    ///
    /// [ADR 0086]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0086-a-run-signs-its-model-requests-with-a-certificate.md
    Run(DynRunKeys),
}

#[async_trait]
impl TurnKeys for KeySource {
    async fn current(&self) -> Result<CurrentKey, TurnKeyError> {
        match self {
            Self::Process(keys) => keys.current().await,
            Self::Run(keys) => keys.current().await,
        }
    }

    async fn sign(&self, kid: &KeyId, input: &[u8]) -> Result<Signature, TurnKeyError> {
        match self {
            Self::Process(keys) => keys.sign(kid, input).await,
            Self::Run(keys) => keys.sign(kid, input).await,
        }
    }

    async fn key_set(&self) -> Result<Arc<KeySet>, TurnKeyError> {
        match self {
            Self::Process(keys) => keys.key_set().await,
            Self::Run(keys) => keys.key_set().await,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Process(keys) => keys.kind(),
            Self::Run(keys) => keys.kind(),
        }
    }
}

impl SignedRequests {
    /// The credentials of `inner`, each call signed with the process's turn keys `keys`.
    #[must_use]
    pub fn new(inner: DynCredentials, keys: DynTurnKeys) -> Self {
        Self::with_key_source(inner, KeySource::Process(keys))
    }

    /// The credentials of `inner`, each call signed by `source`: the process's turn keys, or the
    /// run's certified key ([`KeySource`]).
    #[must_use]
    pub fn with_key_source(inner: DynCredentials, source: KeySource) -> Self {
        Self { inner, source }
    }
}

impl fmt::Debug for SignedRequests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedRequests")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl ModelCredentials for SignedRequests {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        let Some(run) = call.run.filter(|run| !run.is_empty()) else {
            return Err(ModelError::invalid_request(
                "a signed model call names no run",
            ));
        };
        let Some(target) = request_target(call.url) else {
            return Err(ModelError::invalid_request(
                "a signed model call has no request target",
            ));
        };
        let (path, query) = split_target(&target);
        let prompt_nonce = match call.prompt_statement {
            None => None,
            Some(prompt) => Some(
                prompt
                    .prompt_nonce()
                    .map_err(|why| ModelError::invalid_request(why.to_string()))?,
            ),
        };
        let mut headers = self
            .inner
            .headers(call)
            .await?
            .with(RUN_HEADER, SecretString::from(run.to_owned()));
        if let Some(prompt) = call.prompt_statement {
            headers = with_prompt(headers, prompt);
        }
        let request = ModelCall {
            run,
            method: call.method,
            path,
            query,
            body: call.body,
            prompt_nonce,
        };
        let signature = match sign_request(&self.source, &request).await {
            // The key was renewed between naming it and signing: name the current one again, once.
            Err(TurnKeyError::NotSigning { .. }) => sign_request(&self.source, &request).await,
            signed => signed,
        }
        .map_err(key_error)?;
        Ok(headers.with(TURN_SIGNATURE_HEADER, SecretString::from(signature)))
    }

    async fn rejected(&self, call: CredentialRequest<'_>, rejection: &Rejection) -> AfterRejection {
        self.inner.rejected(call, rejection).await
    }

    fn parks(&self, refusal: &Refusal) -> Park {
        self.inner.parks(refusal)
    }
}

/// A [`TurnKeyError`] as the model call's error. Its text names no key and no input.
fn key_error(err: TurnKeyError) -> ModelError {
    match err {
        TurnKeyError::Refused(_) => {
            ModelError::Auth("the turn keys refuse to sign the model request".to_owned())
        }
        other => ModelError::transient("the turn keys could not sign the model request")
            .with_source(other),
    }
}

/// The path and the query of a request target: what comes before the first `?`, and what comes
/// after it (`Some("")` for a bare `?`), or `None` when there is no `?`.
pub fn split_target(target: &str) -> (&str, Option<&str>) {
    match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    }
}

/// The request target of `url` as an HTTP client sends it (RFC 9112 §3.2.1, origin form): the path
/// and the query, `/` for an empty path, never the fragment. `None` when `url` has no scheme.
///
/// `url` is expected in the form a URL parser writes (`adam-model-openai` keeps it so): this does
/// not normalise percent-encoding or dot segments.
pub fn request_target(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let rest = rest.split('#').next().unwrap_or_default();
    Some(match rest.find(['/', '?']) {
        Some(at) if rest[at..].starts_with('?') => format!("/{}", &rest[at..]),
        Some(at) => rest[at..].to_owned(),
        None => "/".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::Arc;

    use adam_core::turn::{KeySet, TurnKeys, TurnSignatureError, verify_request};
    use secrecy::ExposeSecret as _;

    use super::*;
    use crate::{InjectedRun, PromptStatement, StaticBearer};

    /// A COSE prompt signature whose header carries `nonce`: shape only, no real signature.
    fn cose_prompt(nonce: [u8; 8]) -> String {
        adam_core::turn::testkit::prompt_signature(nonce, Some(b"facts"))
    }

    fn call<'a>(prompt: Option<&'a PromptStatement>, body: &'a [u8]) -> CredentialRequest<'a> {
        CredentialRequest {
            method: "POST",
            url: "https://models.example.test/v1/chat/completions",
            attempt: 0,
            run: Some("run-root-1"),
            prompt_statement: prompt,
            thread_token: None,
            body,
        }
    }

    fn pairs(headers: &CredentialHeaders) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(n, v)| (n.to_owned(), v.expose_secret().to_owned()))
            .collect()
    }

    fn header(headers: &CredentialHeaders, name: &str) -> Option<String> {
        pairs(headers)
            .into_iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }

    async fn keys() -> (DynTurnKeys, Arc<KeySet>) {
        let keys = <dyn TurnKeys>::ephemeral().unwrap();
        let set = keys.key_set().await.unwrap();
        (keys, set)
    }

    fn now() -> i64 {
        jiff::Timestamp::now().as_second()
    }

    #[test]
    fn a_target_splits_at_its_first_question_mark() {
        assert_eq!(split_target("/v1/responses"), ("/v1/responses", None));
        assert_eq!(split_target("/v1/c?x=1&y=2"), ("/v1/c", Some("x=1&y=2")));
        assert_eq!(split_target("/a?"), ("/a", Some("")));
        assert_eq!(split_target("/a?b?c"), ("/a", Some("b?c")));
    }

    #[test]
    fn the_request_target_is_the_path_and_query() {
        for (url, target) in [
            ("https://h.test/v1/chat/completions", "/v1/chat/completions"),
            ("https://h.test:8443/v1/c?x=1&y=2", "/v1/c?x=1&y=2"),
            ("http://h.test", "/"),
            ("http://h.test?q", "/?q"),
            ("http://h.test/a#frag", "/a"),
        ] {
            assert_eq!(request_target(url).as_deref(), Some(target), "{url}");
        }
        assert_eq!(request_target("/relative"), None);
    }

    /// Cloud: the injector's headers, and the signature binds the statement's `jti`.
    #[tokio::test]
    async fn a_cloud_call_is_signed_over_its_run_body_and_statement() {
        let (keys, set) = keys().await;
        let signed = SignedRequests::new(Arc::new(InjectedRun::new()), keys);
        let prompt = PromptStatement::new(cose_prompt([1; 8]), Some(cose_prompt([9; 8]))).unwrap();
        let body = br#"{"model":"m","messages":[]}"#;
        let headers = signed.headers(call(Some(&prompt), body)).await.unwrap();
        let names: Vec<String> = pairs(&headers).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            [
                "X-Run-Id",
                "Prompt-Statement",
                "Prompt-User-Signature",
                "Turn-Signature"
            ]
        );
        let jws = header(&headers, TURN_SIGNATURE_HEADER).unwrap();
        let request = ModelCall {
            run: "run-root-1",
            method: "POST",
            path: "/v1/chat/completions",
            query: None,
            body,
            prompt_nonce: Some([1; 8]),
        };
        let verified = verify_request(&set, &jws, &request, now()).unwrap();
        assert!(matches!(
            verify_request(
                &set,
                &jws,
                &ModelCall {
                    body: b"{}",
                    ..request
                },
                now()
            ),
            Err(TurnSignatureError::Invalid { kid }) if kid == verified.kid
        ));
        let again = signed.headers(call(Some(&prompt), body)).await.unwrap();
        assert_ne!(header(&again, TURN_SIGNATURE_HEADER).unwrap(), jws);
    }

    /// Device: a bearer of the host, the run named, the envelope sent and its nonce bound.
    #[tokio::test]
    async fn a_device_call_names_its_run_and_binds_the_envelope_nonce() {
        let (keys, set) = keys().await;
        let bearer = Arc::new(StaticBearer::new(SecretString::from("device-token")));
        let signed = SignedRequests::new(bearer, keys);
        let prompt = PromptStatement::envelope(cose_prompt([7; 8])).unwrap();
        let headers = signed.headers(call(Some(&prompt), b"{}")).await.unwrap();
        assert_eq!(
            header(&headers, "authorization").as_deref(),
            Some("Bearer device-token")
        );
        assert_eq!(header(&headers, RUN_HEADER).as_deref(), Some("run-root-1"));
        assert_eq!(header(&headers, "Prompt-Statement"), None);
        assert_eq!(
            header(&headers, "Prompt-User-Signature"),
            Some(cose_prompt([7; 8]))
        );
        let jws = header(&headers, TURN_SIGNATURE_HEADER).unwrap();
        verify_request(
            &set,
            &jws,
            &ModelCall {
                run: "run-root-1",
                method: "POST",
                path: "/v1/chat/completions",
                query: None,
                body: b"{}",
                prompt_nonce: Some([7; 8]),
            },
            now(),
        )
        .unwrap();
    }

    /// No prompt: signed, the prompt's nonce null. No run, a JWS prompt (no 8-byte nonce): nothing
    /// is signed and the call is refused before it is sent.
    #[tokio::test]
    async fn it_fails_closed_on_what_it_cannot_sign() {
        let (keys, set) = keys().await;
        let signed = SignedRequests::new(Arc::new(StaticBearer::new(SecretString::from(""))), keys);
        let headers = signed.headers(call(None, b"{}")).await.unwrap();
        let jws = header(&headers, TURN_SIGNATURE_HEADER).unwrap();
        verify_request(
            &set,
            &jws,
            &ModelCall {
                run: "run-root-1",
                method: "POST",
                path: "/v1/chat/completions",
                query: None,
                body: b"{}",
                prompt_nonce: None,
            },
            now(),
        )
        .unwrap();

        let err = signed
            .headers(CredentialRequest {
                run: None,
                ..call(None, b"{}")
            })
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::InvalidRequest { .. }), "{err:?}");

        // A JWS statement carries no 8-byte nonce to bind.
        let opaque = PromptStatement::new("eyJh.eyJw.c2ln", None).unwrap();
        let err = signed
            .headers(call(Some(&opaque), b"{}"))
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::InvalidRequest { .. }), "{err:?}");
        assert!(!err.to_string().contains("eyJ"), "{err}");
    }

    /// Keys that cannot sign: the call is not sent, with the class of the keys' failure.
    #[tokio::test]
    async fn keys_that_cannot_sign_send_nothing() {
        struct Down(bool);
        #[async_trait]
        impl TurnKeys for Down {
            async fn current(&self) -> Result<adam_core::turn::CurrentKey, TurnKeyError> {
                if self.0 {
                    Err(TurnKeyError::Refused("locked".into()))
                } else {
                    Err(TurnKeyError::Unavailable("down".into()))
                }
            }
            async fn sign(
                &self,
                kid: &adam_core::turn::KeyId,
                _input: &[u8],
            ) -> Result<adam_core::turn::Signature, TurnKeyError> {
                Err(TurnKeyError::NotSigning { kid: kid.clone() })
            }
            async fn key_set(&self) -> Result<Arc<KeySet>, TurnKeyError> {
                Ok(Arc::new(KeySet::new()))
            }
        }
        let bearer: DynCredentials = Arc::new(StaticBearer::new(SecretString::from("")));
        let down = SignedRequests::new(bearer.clone(), Arc::new(Down(false)));
        let err = down.headers(call(None, b"{}")).await.unwrap_err();
        assert!(adam_error::Classify::is_retryable(&err), "{err:?}");
        let locked = SignedRequests::new(bearer, Arc::new(Down(true)));
        let err = locked.headers(call(None, b"{}")).await.unwrap_err();
        assert!(matches!(err, ModelError::Auth(_)), "{err:?}");
        assert_eq!(
            format!("{locked:?}"),
            "SignedRequests { source: Process(TurnKeys(host)), .. }"
        );
    }

    /// A run's key: the signature names the leaf by its 8-byte id, carries no chain, and verifies
    /// with the run's key set. The process source is the default; a run source is chosen by name.
    #[tokio::test]
    async fn a_run_key_signs_with_its_certificate_chain() {
        use adam_core::turn::run_cert::testkit::{FakeRunCertIssuer, request_for};
        use adam_core::turn::testkit::Certified;
        use adam_core::turn::{Ed25519TurnKeys, RunCertIssuer};

        let issuer = FakeRunCertIssuer::new();
        // A real request: the fake parses a PKCS#10 CSR since A2, so hand-written bytes are
        // refused before a leaf is minted.
        let chain = issuer.issue(&request_for("run-root-1")).await.unwrap();
        let run = Certified::new(Ed25519TurnKeys::ephemeral().unwrap(), chain.clone());
        let set = run.key_set().await.unwrap();
        let signed = SignedRequests::with_key_source(
            Arc::new(StaticBearer::new(SecretString::from(""))),
            KeySource::Run(Arc::new(run)),
        );
        let headers = signed.headers(call(None, b"{}")).await.unwrap();
        let jws = header(&headers, TURN_SIGNATURE_HEADER).unwrap();
        verify_request(
            &set,
            &jws,
            &ModelCall {
                run: "run-root-1",
                method: "POST",
                path: "/v1/chat/completions",
                query: None,
                body: b"{}",
                prompt_nonce: None,
            },
            now(),
        )
        .unwrap();
        assert_eq!(
            adam_core::turn::cose_header(&jws).unwrap().kid,
            chain.cose_kid(),
            "the run key's signature names its leaf"
        );
        assert_eq!(
            format!("{signed:?}"),
            "SignedRequests { source: Run(RunKeys(certificate)), .. }"
        );
    }
}
