//! The OpenBao adapter against WireMock: the per-run path (log in with the pod's identity, sign
//! this run's request), the classes of a refusal, and the token that is never rendered.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};

use adam_cell::OnceCell;
use adam_core::turn::run_cert::{CertificateRequest, RunCertError, RunCertIssuer};
use adam_run_cert_broker::{OpenBaoConfig, OpenBaoIssuer};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use url::Url;

use adam_core::turn::DynRunCertIssuer;
use adam_core::turn::run_cert::testkit::FakeRunCertIssuer;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const SENTINEL: &str = "anr1312-projected-token-SENTINEL-do-not-log";

/// The chain of the contract v1 fixture, as DER.
fn chain() -> Vec<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/run-certificate-v1/answer.v1.json");
    let answer: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    answer["chain"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| STANDARD.decode(entry.as_str().unwrap()).unwrap())
        .collect()
}

/// The same chain as OpenBao answers it: a PEM bundle, leaf first.
fn pem_bundle(chain: &[Vec<u8>]) -> String {
    let mut out = String::new();
    for der in chain {
        out.push_str("-----BEGIN CERTIFICATE-----\n");
        let encoded = STANDARD.encode(der);
        for line in encoded.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(line).unwrap());
            out.push('\n');
        }
        out.push_str("-----END CERTIFICATE-----\n");
    }
    out
}

/// A projected token under the target's temp directory.
fn token_file(name: &str, token: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("openbao-token-{name}"));
    std::fs::write(&path, format!("{token}\n")).unwrap();
    path
}

fn config(uri: &str, token_file: PathBuf) -> OpenBaoConfig {
    OpenBaoConfig {
        url: Url::parse(uri).unwrap(),
        mount: "pki".into(),
        role: "agents".into(),
        auth_mount: "kubernetes".into(),
        auth_role: "adam-worker".into(),
        token_file,
    }
}

fn request() -> CertificateRequest {
    // The port does not parse the DER: it carries a request of at most 8 KiB.
    CertificateRequest::new(vec![0x30, 0x00]).unwrap()
}

/// The per-run path: log in with the projected token, sign this run's request, return the chain
/// leaf first with the leaf's thumbprint as its `kid`.
#[tokio::test]
async fn a_run_gets_its_chain_from_openbao() {
    let server = MockServer::start().await;
    let expected = chain();
    Mock::given(method("POST"))
        .and(path("/v1/auth/kubernetes/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "auth": { "client_token": "s.openbao-session" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/pki/sign/agents"))
        .and(header("X-Vault-Token", "s.openbao-session"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "certificate": pem_bundle(&expected) }
        })))
        .mount(&server)
        .await;

    let issuer = OpenBaoIssuer::with_client(
        config(&server.uri(), token_file("ok", SENTINEL)),
        reqwest::Client::new(),
    );
    let chain = issuer.issue(&request()).await.expect("a chain");
    assert_eq!(chain.certificates(), expected.as_slice());
    assert_eq!(issuer.kind(), "openbao");
}

/// The sign request asks for a **bundle**, not the default single certificate: `format: pem_bundle`
/// is what makes OpenBao answer the leaf *and* its intermediates.
#[tokio::test]
async fn the_sign_request_asks_for_the_whole_bundle() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/auth/kubernetes/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "auth": { "client_token": "s.openbao-session" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/pki/sign/agents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "certificate": pem_bundle(&chain()) }
        })))
        .mount(&server)
        .await;
    let issuer = OpenBaoIssuer::with_client(
        config(&server.uri(), token_file("bundle", SENTINEL)),
        reqwest::Client::new(),
    );
    issuer.issue(&request()).await.expect("a chain");
    let requests = server.received_requests().await.unwrap();
    let sign = requests
        .iter()
        .find(|r| r.url.path() == "/v1/pki/sign/agents")
        .expect("the sign request");
    let body: Value = serde_json::from_slice(&sign.body).expect("JSON");
    assert_eq!(body["format"], "pem_bundle", "{body}");
}

/// A refused login is `Refused`, and its message carries neither the URL nor the token.
#[tokio::test]
async fn a_refused_login_is_refused_and_names_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/auth/kubernetes/login"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"errors": [SENTINEL]})))
        .mount(&server)
        .await;
    let issuer = OpenBaoIssuer::with_client(
        config(&server.uri(), token_file("refused", SENTINEL)),
        reqwest::Client::new(),
    );
    let error = issuer.issue(&request()).await.expect_err("refused");
    assert!(matches!(error, RunCertError::Refused(_)), "{error:?}");
    let text = format!("{error} {error:?}");
    assert!(
        !text.contains(SENTINEL),
        "the token reached an error: {text}"
    );
    assert!(
        !text.contains(&server.uri()),
        "the URL reached an error: {text}"
    );
}

/// A sign the role refuses is `Refused`; a 5xx is `Unavailable`; a body that is not a chain is
/// `Internal`. None of them echoes the peer's body.
#[tokio::test]
async fn the_status_decides_the_class_and_the_body_is_never_echoed() {
    for (status, want) in [(400u16, "invalid"), (500, "unavailable")] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/auth/kubernetes/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "auth": { "client_token": "s.openbao-session" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/pki/sign/agents"))
            .respond_with(
                ResponseTemplate::new(status).set_body_json(json!({"errors": [SENTINEL]})),
            )
            .mount(&server)
            .await;
        let issuer = OpenBaoIssuer::with_client(
            config(
                &server.uri(),
                token_file(&format!("status-{status}"), SENTINEL),
            ),
            reqwest::Client::new(),
        );
        let error = issuer.issue(&request()).await.expect_err("a refusal");
        let class = match want {
            "invalid" => matches!(error, RunCertError::Invalid(_)),
            _ => matches!(error, RunCertError::Unavailable(_)),
        };
        assert!(class, "{status} should be {want}: {error:?}");
        assert!(!format!("{error:?}").contains(SENTINEL), "{error:?}");
    }
}

/// A bundle that is not a certificate is `Internal`, never a chain.
#[tokio::test]
async fn a_body_that_is_not_a_chain_is_internal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/auth/kubernetes/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "auth": { "client_token": "s.openbao-session" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/pki/sign/agents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "certificate": "not a certificate" }
        })))
        .mount(&server)
        .await;
    let issuer = OpenBaoIssuer::with_client(
        config(&server.uri(), token_file("garbage", SENTINEL)),
        reqwest::Client::new(),
    );
    assert!(matches!(
        issuer.issue(&request()).await.expect_err("internal"),
        RunCertError::Internal(_)
    ));
}

/// The token is re-read on every call: a rotated file is what the next call presents.
#[tokio::test]
async fn the_token_is_re_read_on_every_call() {
    let server = MockServer::start().await;
    let file = token_file("rotated", "first-token");
    Mock::given(method("POST"))
        .and(path("/v1/auth/kubernetes/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "auth": { "client_token": "s.openbao-session" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/pki/sign/agents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "certificate": pem_bundle(&chain()) }
        })))
        .mount(&server)
        .await;

    let issuer =
        OpenBaoIssuer::with_client(config(&server.uri(), file.clone()), reqwest::Client::new());
    issuer.issue(&request()).await.expect("the first call");
    std::fs::write(&file, "second-token\n").unwrap();
    issuer
        .issue(&request())
        .await
        .expect("the rotated token works");

    let requests = server.received_requests().await.unwrap();
    let bodies: Vec<String> = requests
        .iter()
        .filter(|r| r.url.path() == "/v1/auth/kubernetes/login")
        .map(|r| String::from_utf8(r.body.clone()).unwrap())
        .collect();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].contains("first-token"), "{}", bodies[0]);
    assert!(bodies[1].contains("second-token"), "{}", bodies[1]);
}

// --- the A1 conformance suite, against a faithful fake OpenBao -------------------------------

/// The suite's fake: it logs in anyone and mints a **real leaf for the CSR it receives**, so two
/// requests get two chains (a fixed answer cannot pass `two_requests_get_two_chains`).
struct DynamicOpenBao;

impl Respond for DynamicOpenBao {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).expect("the request is JSON");
        let Some(csr) = body["csr"].as_str() else {
            return ResponseTemplate::new(400);
        };
        let Ok(csr) = STANDARD.decode(csr) else {
            return ResponseTemplate::new(400);
        };
        let Ok(request) = CertificateRequest::new(csr) else {
            return ResponseTemplate::new(400);
        };
        let chain = futures::executor::block_on(FakeRunCertIssuer::new().issue(&request))
            .expect("the fake CA issues");
        ResponseTemplate::new(200).set_body_json(json!({
            "data": { "certificate": pem_bundle(chain.certificates()) }
        }))
    }
}

fn conformance_server() -> &'static MockServer {
    static SERVER: OnceCell<MockServer> = OnceCell::const_new();
    adam_cell::get_or_init(&SERVER, || {
        // A thread of its own: `make()` runs inside the suite's `#[tokio::test]`, and blocking a
        // runtime from within one is a panic.
        std::thread::spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a test runtime");
            let server = runtime.block_on(MockServer::start());
            runtime.block_on(async {
                Mock::given(method("POST"))
                    .and(path("/v1/auth/kubernetes/login"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                        "auth": { "client_token": "s.conformance" }
                    })))
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .and(path("/v1/pki/sign/agents"))
                    .respond_with(DynamicOpenBao)
                    .mount(&server)
                    .await;
            });
            server
        })
        .join()
        .expect("the conformance server starts")
    })
}

fn make() -> DynRunCertIssuer {
    // A token file per run: the cases run in parallel, and one file rewritten by each would be read
    // empty between the truncate and the write.
    let run = adam_core::RunId::new();
    std::sync::Arc::new(OpenBaoIssuer::with_client(
        config(
            &conformance_server().uri(),
            token_file(&format!("conformance-{run}"), "conformance-token"),
        ),
        reqwest::Client::new(),
    ))
}

adam_core::run_cert_issuer_conformance!(make);
