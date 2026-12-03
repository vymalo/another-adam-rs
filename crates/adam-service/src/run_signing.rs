//! A run signs its model calls with its own certified key, in this process (`signing` feature;
//! ADR 0086, the in-process request path).
//!
//! [`RunCertSigned`] is the [`ModelCredentials`] a worker uses when `RUN_CERT_*` is configured:
//! for each call it finds the run's [`RunKeyring`] (made on the run's first call, which is when the
//! CA is asked for a leaf), adds the headers of the call, and signs the request as
//! [`adam_model::SignedRequests`] does for the process key, with the run's key.
//!
//! * **The person comes from the prompt statement.** The leaf names the person and the run
//!   (`urn:another:person:<sub>:agent:<run>`), and `sub` is read from a JWS statement
//!   ([`PromptStatement::person`]). A call with no statement, or a COSE statement (which carries no
//!   person), is refused before anything is signed or sent: **fail closed**.
//! * **A run keeps its person.** A second call of a run that names another person is refused, never
//!   re-keyed: a re-key would certify the second person's key under the first person's run.
//! * **The registry is bounded** ([`MAX_RUNS`]): beyond it the least recently used run is dropped
//!   and gets a new key on its next call.
//! * **The prompt's nonce is optional here**, as in the `run-signer` sidecar this replaces: a JWS
//!   statement has none and the request is signed with `null`; a statement that has one binds it.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use adam_cell::Cell;

use adam_core::RunId;
use adam_core::turn::{
    ModelCall, RunKeyring, RunSubject, TURN_SIGNATURE_HEADER, TurnKeyError, sign_request,
};
use adam_model::{
    AfterRejection, CredentialHeaders, CredentialRequest, DynCredentials, ModelCredentials,
    ModelError, PROMPT_STATEMENT_HEADER, PROMPT_USER_SIGNATURE_HEADER, Park, PromptStatement,
    RUN_HEADER, Refusal, Rejection, request_target, split_target,
};
use async_trait::async_trait;
use secrecy::SecretString;

use adam_run_cert_broker::RunCertSettings;

/// The most runs whose keyring is kept: 1024, as the sidecar's registry.
pub const MAX_RUNS: usize = 1024;

/// Makes the keyring of a subject: the settings' issuer for the run, at the configured renewal.
type KeyringFactory = dyn Fn(RunSubject) -> Result<RunKeyring, String> + Send + Sync;

/// The credentials of `inner`, and on every call the run's headers and the signature of the
/// request by the run's own key (see the module).
pub struct RunCertSigned {
    inner: DynCredentials,
    factory: Arc<KeyringFactory>,
    state: Cell<Registry>,
    max_runs: usize,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<RunId, (String, Arc<RunKeyring>)>,
    /// Least recently used first.
    order: VecDeque<RunId>,
}

impl RunCertSigned {
    /// The credentials of `inner`, signing with a keyring of `settings` for each run.
    pub fn new(inner: DynCredentials, settings: RunCertSettings) -> Self {
        Self::with_factory(
            inner,
            Arc::new(move |subject| settings.keyring(subject).map_err(|e| e.to_string())),
            MAX_RUNS,
        )
    }

    /// The same over any keyring factory, at most `max_runs` kept (at least one): what a test uses
    /// with a fake issuer.
    pub fn with_factory(
        inner: DynCredentials,
        factory: Arc<KeyringFactory>,
        max_runs: usize,
    ) -> Self {
        Self {
            inner,
            factory,
            state: Cell::new(Registry::default()),
            max_runs: max_runs.max(1),
        }
    }

    /// The run's keyring, made on its first call. The registry's cell is held for the whole step,
    /// so "check the person, then insert" is one step, and the factory only builds an issuer (the
    /// key and the certificate are made lazily, by the keyring, on its first signature).
    fn keyring(&self, run: RunId, person: &str) -> Result<Arc<RunKeyring>, ModelError> {
        self.state.with(|state| {
            if let Some((bound, keyring)) = state.entries.get(&run) {
                if bound != person {
                    return Err(ModelError::invalid_request(
                        "the run already belongs to another person: a run's key is never re-keyed",
                    ));
                }
                let keyring = Arc::clone(keyring);
                state.order.retain(|id| *id != run);
                state.order.push_back(run);
                return Ok(keyring);
            }
            let subject = RunSubject::new(person, run).map_err(|_| {
                ModelError::invalid_request(
                    "the prompt statement's person is not one a run certificate can carry",
                )
            })?;
            let keyring = Arc::new((self.factory)(subject).map_err(|why| {
                ModelError::transient("the run's key cannot be issued now")
                    .with_source(std::io::Error::other(why))
            })?);
            while state.entries.len() >= self.max_runs {
                match state.order.pop_front() {
                    Some(oldest) => {
                        state.entries.remove(&oldest);
                    }
                    None => break,
                }
            }
            state
                .entries
                .insert(run, (person.to_owned(), Arc::clone(&keyring)));
            state.order.push_back(run);
            Ok(keyring)
        })
    }
}

impl fmt::Debug for RunCertSigned {
    /// Says what it is, never a run, a person or a key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunCertSigned")
            .field("max_runs", &self.max_runs)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl ModelCredentials for RunCertSigned {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        let Some(run_text) = call.run.filter(|run| !run.is_empty()) else {
            return Err(ModelError::invalid_request(
                "a signed model call names no run",
            ));
        };
        let Ok(run) = uuid::Uuid::parse_str(run_text) else {
            return Err(ModelError::invalid_request(
                "a signed model call's run is not a run id",
            ));
        };
        let Some(prompt) = call.prompt_statement else {
            return Err(ModelError::invalid_request(
                "a run-certificate signed call needs the run's prompt statement: it names the person",
            ));
        };
        let person = prompt.person().map_err(|_| {
            ModelError::invalid_request(
                "the prompt statement names no person (a JWS statement's `sub`): no run certificate can be made",
            )
        })?;
        if person.len() > RunSubject::MAX_PERSON_LEN {
            return Err(ModelError::invalid_request(
                "the prompt statement's person is too long for a run certificate",
            ));
        }
        let Some(target) = request_target(call.url) else {
            return Err(ModelError::invalid_request(
                "a signed model call has no request target",
            ));
        };
        let (path, query) = split_target(&target);
        let keyring = self.keyring(RunId::from(run), &person)?;

        let headers = self
            .inner
            .headers(call)
            .await?
            .with(RUN_HEADER, SecretString::from(run_text.to_owned()));
        let headers = with_prompt(headers, prompt);
        let request = ModelCall {
            run: run_text,
            method: call.method,
            path,
            query,
            body: call.body,
            prompt_nonce: prompt.prompt_nonce().ok(),
        };
        let signature = match sign_request(&*keyring, &request).await {
            // The key was renewed between naming it and signing: name the current one again, once.
            Err(TurnKeyError::NotSigning { .. }) => sign_request(&*keyring, &request).await,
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

/// `headers` and the values of `prompt`, each byte for byte.
fn with_prompt(mut headers: CredentialHeaders, prompt: &PromptStatement) -> CredentialHeaders {
    if let Some(statement) = prompt.statement() {
        headers = headers.with(
            PROMPT_STATEMENT_HEADER,
            SecretString::from(statement.to_owned()),
        );
    }
    if let Some(user) = prompt.user() {
        headers = headers.with(
            PROMPT_USER_SIGNATURE_HEADER,
            SecretString::from(user.to_owned()),
        );
    }
    headers
}

/// A [`TurnKeyError`] as the model call's error. Its text names no key and no input.
fn key_error(err: TurnKeyError) -> ModelError {
    match err {
        TurnKeyError::Refused(_) => {
            ModelError::Auth("the run's key refuses to sign the model request".to_owned())
        }
        other => ModelError::transient("the run's key could not sign the model request")
            .with_source(other),
    }
}

#[cfg(test)]
mod tests {
    use adam_core::turn::run_cert::testkit::FakeRunCertIssuer;
    use adam_model::StaticBearer;
    use base64::Engine as _;

    use super::*;

    fn statement(sub: &str) -> PromptStatement {
        let enc = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let jws = format!(
            "{}.{}.{}",
            enc(br#"{"alg":"EdDSA"}"#),
            enc(format!(r#"{{"sub":"{sub}"}}"#).as_bytes()),
            enc(b"signature")
        );
        PromptStatement::new(jws, None).expect("a statement")
    }

    fn signer(max_runs: usize) -> RunCertSigned {
        let issuer = Arc::new(FakeRunCertIssuer::new());
        let inner: DynCredentials = Arc::new(StaticBearer::new(SecretString::from("key")));
        RunCertSigned::with_factory(
            inner,
            Arc::new(move |subject| Ok(RunKeyring::new(issuer.clone(), subject))),
            max_runs,
        )
    }

    async fn call(
        signer: &RunCertSigned,
        run: &str,
        prompt: Option<&PromptStatement>,
    ) -> Result<CredentialHeaders, ModelError> {
        signer
            .headers(CredentialRequest {
                method: "POST",
                url: "https://gateway.example/v1/responses",
                attempt: 0,
                run: Some(run),
                prompt_statement: prompt,
                thread_token: None,
                body: b"{}",
            })
            .await
    }

    #[tokio::test]
    async fn a_run_with_a_person_is_signed_by_its_own_key() {
        let signer = signer(4);
        let run = RunId::new().to_string();
        let prompt = statement("person-1");
        let headers = call(&signer, &run, Some(&prompt)).await.expect("signed");
        let names: Vec<String> = headers
            .iter()
            .map(|(n, _)| n.to_ascii_lowercase())
            .collect();
        for want in [
            "authorization",
            "x-run-id",
            "prompt-statement",
            "turn-signature",
        ] {
            assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
        }
        // A second call of the run reuses its keyring.
        call(&signer, &run, Some(&prompt)).await.expect("signed");
        assert_eq!(signer.state.read(|s| s.entries.len()), 1);
    }

    #[tokio::test]
    async fn a_call_that_cannot_name_its_run_and_person_is_refused_unsigned() {
        let signer = signer(4);
        let run = RunId::new().to_string();
        let prompt = statement("person-1");
        assert!(call(&signer, "", Some(&prompt)).await.is_err(), "no run");
        assert!(
            call(&signer, "not-a-uuid", Some(&prompt)).await.is_err(),
            "not a run id"
        );
        assert!(call(&signer, &run, None).await.is_err(), "no statement");
        let device = PromptStatement::envelope("a.b.c").expect("an envelope");
        assert!(
            call(&signer, &run, Some(&device)).await.is_err(),
            "an envelope alone names no person"
        );
        let bad = statement("with space");
        assert!(
            call(&signer, &run, Some(&bad)).await.is_err(),
            "a person a certificate cannot name"
        );
        assert!(signer.state.read(|s| s.entries.is_empty()));
    }

    #[tokio::test]
    async fn a_run_is_never_re_keyed_for_another_person() {
        let signer = signer(4);
        let run = RunId::new().to_string();
        call(&signer, &run, Some(&statement("person-1")))
            .await
            .expect("signed");
        let refused = call(&signer, &run, Some(&statement("person-2"))).await;
        assert!(refused.is_err());
        assert!(
            call(&signer, &run, Some(&statement("person-1")))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn the_registry_is_bounded() {
        let signer = signer(2);
        let prompt = statement("person-1");
        for _ in 0..3 {
            call(&signer, &RunId::new().to_string(), Some(&prompt))
                .await
                .expect("signed");
        }
        assert_eq!(signer.state.read(|s| s.entries.len()), 2);
    }

    #[tokio::test]
    async fn an_issuer_that_fails_is_a_transient_error_and_nothing_is_kept() {
        let inner: DynCredentials = Arc::new(StaticBearer::new(SecretString::from("key")));
        let signer = RunCertSigned::with_factory(inner, Arc::new(|_| Err("no CA".to_owned())), 4);
        let prompt = statement("person-1");
        let err = call(&signer, &RunId::new().to_string(), Some(&prompt))
            .await
            .unwrap_err();
        assert_eq!(
            adam_model::Classify::class(&err),
            adam_model::ErrorClass::Transient
        );
        assert!(signer.state.read(|s| s.entries.is_empty()));
    }
}
