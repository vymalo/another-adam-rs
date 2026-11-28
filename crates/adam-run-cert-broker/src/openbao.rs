//! The **OpenBao** adapter of [`RunCertIssuer`](adam_core::turn::RunCertIssuer): a run's
//! certificate straight from an OpenBao PKI mount, for a deployment that has no broker
//! (ADR 0101, A6).
//!
//! The per-run path of ADR 0101, not the per-process one: the run makes its key and its PKCS#10
//! request inside the run, and this adapter has them signed for **that run**. It logs in with the
//! pod's projected service-account token (OpenBao's Kubernetes auth), then posts the request to the
//! agents intermediate's sign endpoint and returns the chain, leaf first, root omitted.
//!
//! * **The token is re-read on every call**, like the broker adapter: a projected token is rotated
//!   in place. It is never logged, never in `Debug` and never in an error.
//! * **No secret in an error.** An error carries a class and, at most, a status: never the URL, the
//!   token, the login body or the CSR. The peer's body is not echoed.
//! * **Trust anchors.** [`OpenBaoIssuer::new`] trusts the system roots;
//!   [`OpenBaoIssuer::trusting`] also trusts the PEM of `RUN_CERT_CA_FILE`, through the same
//!   [`http_client`](crate::http_client) the broker uses, so a bad file fails at startup.
//!
//! **The trade-off, and it is the deployment's to accept.** ADR 0101 rejected letting a pod hold
//! signing authority, which is why the broker exists. This adapter exists only for deployments
//! without one, and it is safe only when the OpenBao role it signs with **pins the SAN to the
//! caller** — a role that signs any request the pod presents turns a compromised pod into a
//! certificate authority for its own identity. That property is the deployment's to enforce and to
//! prove; adam cannot check it from here (*unverified* against OpenBao's documentation, which is
//! the honest state of this note until someone checks it).
//!
//! [ADR 0101]: https://github.com/vymalo/another-adam-rs/blob/main/docs/decisions/0101-a-run-gets-its-certificate-from-a-broker-not-a-signing-pod.md

use std::fmt;
use std::path::{Path, PathBuf};

use adam_core::turn::CertificateChain;
use adam_core::turn::run_cert::{CertificateRequest, RunCertError, RunCertIssuer};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;

/// The OpenBao settings this adapter needs, named by the `RUN_CERT_OPENBAO_*` family.
#[derive(Clone)]
pub struct OpenBaoConfig {
    /// `RUN_CERT_ISSUER_URL`: the OpenBao address (scheme, host and optional base path).
    pub url: Url,
    /// `RUN_CERT_OPENBAO_MOUNT`: the PKI secrets engine's mount, `pki` by default.
    pub mount: String,
    /// `RUN_CERT_OPENBAO_ROLE`: the PKI role the run's certificate is signed by.
    pub role: String,
    /// `RUN_CERT_OPENBAO_AUTH_MOUNT`: the auth method's mount, `kubernetes` by default.
    pub auth_mount: String,
    /// `RUN_CERT_OPENBAO_AUTH_ROLE`: the Kubernetes-auth role the pod logs in as.
    pub auth_role: String,
    /// `RUN_CERT_TOKEN_FILE`: the projected service-account token, re-read on every call.
    pub token_file: PathBuf,
}

impl fmt::Debug for OpenBaoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The token file's path is not a secret; its contents are, and the URL may carry a path.
        f.debug_struct("OpenBaoConfig")
            .field("mount", &self.mount)
            .field("role", &self.role)
            .field("auth_mount", &self.auth_mount)
            .field("auth_role", &self.auth_role)
            .finish_non_exhaustive()
    }
}

/// The OpenBao adapter.
pub struct OpenBaoIssuer {
    client: reqwest::Client,
    base: Url,
    mount: String,
    role: String,
    auth_mount: String,
    auth_role: String,
    token_file: PathBuf,
}

impl fmt::Debug for OpenBaoIssuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OpenBaoIssuer(openbao)")
    }
}

impl OpenBaoIssuer {
    /// An issuer that trusts the system roots.
    ///
    /// # Errors
    ///
    /// [`BrokerError::Client`](crate::BrokerError::Client) when the HTTP client cannot be built.
    pub fn new(config: OpenBaoConfig) -> Result<Self, crate::BrokerError> {
        Ok(Self::with_client(config, crate::http_client(None)?))
    }

    /// An issuer over `client` (a test's, or one built with `RUN_CERT_CA_FILE`).
    #[must_use]
    pub fn with_client(config: OpenBaoConfig, client: reqwest::Client) -> Self {
        Self {
            client,
            base: config.url,
            mount: config.mount,
            role: config.role,
            auth_mount: config.auth_mount,
            auth_role: config.auth_role,
            token_file: config.token_file,
        }
    }

    /// An issuer trusting the system roots and the PEM in `ca_file`.
    ///
    /// # Errors
    ///
    /// [`std::io::Error`] when the file cannot be read, and the client's own error when the PEM
    /// holds no certificate.
    pub fn trusting(
        config: OpenBaoConfig,
        ca_file: &Path,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let pem = std::fs::read(ca_file)?;
        let client = crate::http_client(Some(&pem))?;
        Ok(Self::with_client(config, client))
    }

    fn endpoint(&self, path: &str) -> Result<Url, RunCertError> {
        let mut base = self.base.clone();
        let joined = format!(
            "{}/v1/{}",
            base.path().trim_end_matches('/'),
            path.trim_start_matches('/')
        );
        base.set_path(&joined);
        base.set_query(None);
        Ok(base)
    }

    /// The pod's token, read now: a projected token is rotated in place.
    fn token(&self) -> Result<String, RunCertError> {
        let token = std::fs::read_to_string(&self.token_file)
            .map_err(|e| RunCertError::Unavailable(Box::new(e)))?;
        let token = token.trim();
        if token.is_empty() {
            return Err(RunCertError::Unavailable(Box::new(NoToken)));
        }
        Ok(token.to_owned())
    }
}

#[derive(Deserialize)]
struct LoginAnswer {
    auth: Option<LoginAuth>,
}

#[derive(Deserialize)]
struct LoginAuth {
    client_token: Option<String>,
}

#[derive(Deserialize)]
struct SignAnswer {
    data: Option<SignData>,
}

#[derive(Deserialize)]
struct SignData {
    certificate: Option<String>,
}

#[async_trait]
impl RunCertIssuer for OpenBaoIssuer {
    async fn issue(&self, request: &CertificateRequest) -> Result<CertificateChain, RunCertError> {
        let token = self.token()?;
        // 1. Log in with the pod's own identity (Kubernetes auth).
        let login = self.endpoint(&format!("auth/{}/login", self.auth_mount))?;
        let answer = self
            .client
            .post(login)
            .json(&serde_json::json!({"jwt": token, "role": self.auth_role}))
            .send()
            .await
            .map_err(|e| RunCertError::Unavailable(Box::new(e)))?;
        let status = answer.status();
        if !status.is_success() {
            return Err(classify(status));
        }
        let login: LoginAnswer = answer
            .json()
            .await
            .map_err(|e| RunCertError::Internal(Box::new(e)))?;
        let client_token = login
            .auth
            .and_then(|auth| auth.client_token)
            .ok_or_else(|| RunCertError::Internal(Box::new(NoAnswer)))?;

        // 2. Sign this run's request with the agents intermediate's role.
        let sign = self.endpoint(&format!("{}/sign/{}", self.mount, self.role))?;
        let answer = self
            .client
            .post(sign)
            .header("X-Vault-Token", client_token)
            // `pem_bundle` is what makes OpenBao answer the leaf **and** its intermediates: the
            // default (`pem`) is the leaf alone, which is not a chain a verifier can build on.
            .json(&serde_json::json!({
                "csr": STANDARD.encode(request.der()),
                "format": "pem_bundle",
            }))
            .send()
            .await
            .map_err(|e| RunCertError::Unavailable(Box::new(e)))?;
        let status = answer.status();
        if !status.is_success() {
            return Err(classify(status));
        }
        let sign: SignAnswer = answer
            .json()
            .await
            .map_err(|e| RunCertError::Internal(Box::new(e)))?;
        let pem = sign
            .data
            .and_then(|data| data.certificate)
            .ok_or_else(|| RunCertError::Internal(Box::new(NoAnswer)))?;
        let der = pem_chain(&pem).ok_or_else(|| RunCertError::Internal(Box::new(NoAnswer)))?;
        CertificateChain::new(der).map_err(|e| RunCertError::Internal(Box::new(e)))
    }

    fn kind(&self) -> &'static str {
        "openbao"
    }
}

/// The status decides the class, never the body (which is the peer's and may echo a token).
fn classify(status: StatusCode) -> RunCertError {
    let status = Status(status.as_u16());
    match status.0 {
        400 | 422 => RunCertError::Invalid(Box::new(status)),
        401 | 403 => RunCertError::Refused(Box::new(status)),
        429 | 500..=599 => RunCertError::Unavailable(Box::new(status)),
        _ => RunCertError::Internal(Box::new(status)),
    }
}

/// An OpenBao answer's status, as an error's source: the class is the point, the body is not.
#[derive(Debug, thiserror::Error)]
#[error("OpenBao answered {0}")]
struct Status(u16);

/// The token file was empty.
#[derive(Debug, thiserror::Error)]
#[error("the projected token file is empty")]
struct NoToken;

/// An OpenBao answer did not carry what it must.
#[derive(Debug, thiserror::Error)]
#[error("the OpenBao answer is not one this adapter can use")]
struct NoAnswer;

/// The certificates of a PEM bundle, in order, as DER.
///
/// OpenBao answers `pem_bundle`: the leaf first, then the issuing intermediates, the root last (or
/// omitted by the role). adam carries at most `CertificateChain::MAX_CERTIFICATES`, and the root is
/// not part of the chain a verifier is given, so a bundle that carries it is cut to its last
/// certificate only when the port would refuse it.
fn pem_chain(pem: &str) -> Option<Vec<Vec<u8>>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut out = Vec::new();
    let mut rest = pem;
    while let Some(start) = rest.find(BEGIN) {
        let body = &rest[start + BEGIN.len()..];
        let end = body.find(END)?;
        let encoded: String = body[..end].chars().filter(|c| !c.is_whitespace()).collect();
        out.push(STANDARD.decode(encoded).ok()?);
        rest = &body[end + END.len()..];
    }
    if out.is_empty() { None } else { Some(out) }
}
