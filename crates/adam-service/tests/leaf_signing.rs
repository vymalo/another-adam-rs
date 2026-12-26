//! The process's own leaf (ADR 0109, slices L3 and L4): readiness follows it, no key is on disk or in the
//! environment, and `MODEL_AUTH=leaf` signs the model call in process. Every case runs without a database server and
//! without a real issuer: the leaf comes from the `files` adapter (a test key and a certificate written by hand), or
//! from a source in memory.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support {
    pub mod leaf;
}

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use adam_a2a::AgentCardConfig;
use adam_cose_stream::{Expect, Incoming, StreamBody, Verified};
use adam_leaf::{Leaf, LeafFuture, LeafSource, SigningKey};
use adam_model::{Message, ModelClient, ModelRequest};
use adam_service::leaf::{CALL_TTL, MESSAGE_MAX, STREAM_HEADER};
use adam_service::{
    Agents, ConfigError, LeafConfig, ModelConfig, RuntimeOptions, ServeError, ServiceConfig,
    Signing,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use support::leaf::{TestLeaf, certificate, private_key_header, spki};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn vars_of(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    move |name| map.get(name).cloned()
}

fn model_pairs(
    base: &str,
    chain: &std::path::Path,
    key: &std::path::Path,
) -> Vec<(&'static str, String)> {
    vec![
        ("MODEL_BASE_URL", base.to_owned()),
        ("MODEL", "m".to_owned()),
        ("MODEL_WIRE", "responses".to_owned()),
        ("MODEL_AUTH", "leaf".to_owned()),
        ("LEAF_SOURCE", "files".to_owned()),
        ("LEAF_CHAIN_FILE", chain.display().to_string()),
        ("LEAF_KEY_FILE", key.display().to_string()),
    ]
}

async fn until_ready(signing: &Signing) {
    for _ in 0..200 {
        if signing.ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no leaf arrived");
}

/// One raw HTTP/1.1 GET: the status.
async fn status_of(addr: SocketAddr, path: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(addr).await.ok()?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .ok()?;
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .ok()?
        .ok()?;
    response.split_whitespace().nth(1)?.parse().ok()
}

async fn until_status(addr: SocketAddr, path: &str, want: u16, within: Duration) {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let got = status_of(addr, path).await;
        if got == Some(want) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{path} answered {got:?}, not {want}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---- the settings ----

fn leaf_of(pairs: &[(&str, &str)]) -> (LeafConfig, Vec<String>) {
    let owned: Vec<(&str, String)> = pairs.iter().map(|(k, v)| (*k, (*v).to_owned())).collect();
    let mut problems = Vec::new();
    let config = LeafConfig::parse(&vars_of(&owned), &mut problems);
    (config, problems)
}

#[test]
fn the_default_is_no_leaf_and_the_issuer_has_its_defaults() {
    assert_eq!(leaf_of(&[]), (LeafConfig::None, vec![]));
    let (config, problems) = leaf_of(&[
        ("LEAF_SOURCE", "issuer"),
        ("LEAF_ISSUER_URL", "http://issuer.test:8091"),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    let LeafConfig::Issuer {
        url,
        audience,
        token_path,
    } = config
    else {
        panic!("an issuer");
    };
    assert_eq!(url, "http://issuer.test:8091");
    assert_eq!(audience, "another-idp");
    assert_eq!(
        token_path,
        std::path::Path::new(adam_leaf::DEFAULT_TOKEN_PATH)
    );
    // The table's defaults are the parser's.
    for (var, want) in [
        ("LEAF_SOURCE", "none"),
        ("LEAF_ISSUER_AUDIENCE", "another-idp"),
        ("LEAF_TOKEN_PATH", adam_leaf::DEFAULT_TOKEN_PATH),
    ] {
        let key = adam_service::KEYS.iter().find(|k| k.var == var).unwrap();
        assert_eq!(key.default, Some(want), "{var}");
    }
}

#[test]
fn a_missing_required_setting_is_a_problem_for_each() {
    let (_, problems) = leaf_of(&[("LEAF_SOURCE", "issuer")]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("LEAF_ISSUER_URL is required"),
        "{problems:?}"
    );
    let (_, problems) = leaf_of(&[("LEAF_SOURCE", "files")]);
    assert_eq!(problems.len(), 2, "{problems:?}");
    let (_, problems) = leaf_of(&[("LEAF_SOURCE", "pki")]);
    assert!(
        problems[0].starts_with("LEAF_SOURCE must be"),
        "{problems:?}"
    );
    let (_, problems) = leaf_of(&[("LEAF_SOURCE", "issuer"), ("LEAF_ISSUER_URL", "not a url")]);
    assert!(problems[0].starts_with("LEAF_ISSUER_URL"), "{problems:?}");
    // A setting of another source is never ignored.
    let (_, problems) = leaf_of(&[("LEAF_KEY_FILE", "/k")]);
    assert!(
        problems[0].starts_with("LEAF_KEY_FILE does not fit"),
        "{problems:?}"
    );
}

#[test]
fn model_auth_is_leaf_by_default_with_a_leaf_source_and_leaf_needs_one() {
    let parse = |extra: &[(&str, &str)]| {
        let mut pairs: Vec<(&str, String)> = vec![
            ("MODEL_BASE_URL", "https://gw.example/v1".to_owned()),
            ("MODEL", "m".to_owned()),
        ];
        pairs.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
        let mut problems = Vec::new();
        let config = ModelConfig::parse(&vars_of(&pairs), &mut problems);
        (config, problems)
    };
    // A leaf source and no MODEL_AUTH: the leaf, and no key is needed.
    let (config, problems) = parse(&[("LEAF_SOURCE", "issuer")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(config.leaf_signed && !config.injected_run);
    // With no leaf source and no word: the key, as before.
    let (config, problems) = parse(&[("MODEL_API_KEY", "sk")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!config.leaf_signed);
    // `leaf` without a source is a startup problem: exit 78.
    let (_, problems) = parse(&[("MODEL_AUTH", "leaf")]);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("MODEL_AUTH=leaf needs a leaf")),
        "{problems:?}"
    );
    let (_, problems) = parse(&[("MODEL_AUTH", "leaf"), ("LEAF_SOURCE", "none")]);
    assert!(!problems.is_empty());
    // A key beside the leaf is a contradiction; `key` is still there for deployments that want it.
    let (_, problems) = parse(&[("LEAF_SOURCE", "issuer"), ("MODEL_API_KEY", "sk")]);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("MODEL_API_KEY and MODEL_AUTH=leaf are exclusive")),
        "{problems:?}"
    );
    let (config, problems) = parse(&[
        ("LEAF_SOURCE", "issuer"),
        ("MODEL_AUTH", "key"),
        ("MODEL_API_KEY", "sk"),
    ]);
    assert!(problems.is_empty() && !config.leaf_signed, "{problems:?}");
    // A client for `leaf` is never built without the process's leaf: a call would go out unsigned.
    let (config, _) = parse(&[("LEAF_SOURCE", "issuer")]);
    assert!(config.client().is_err());
}

// ---- readiness ----

fn service_config(database: &str, role: &str, port: u16, leaf: &[(&str, String)]) -> ServiceConfig {
    let mut pairs = vec![
        ("DATABASE_URL", database.to_owned()),
        ("ROLE", role.to_owned()),
        ("A2A_BEARER_TOKENS", "leaf-test-token".to_owned()),
        ("PUBLIC_URL", "http://agent.test:8080/".to_owned()),
        ("LISTEN_ADDR", format!("127.0.0.1:{port}")),
    ];
    pairs.extend(leaf.iter().cloned());
    let mut problems = Vec::new();
    let config = ServiceConfig::parse(&vars_of(&pairs), &mut problems);
    ConfigError::check(problems).expect("a valid configuration");
    config
}

/// `/readyz` is 503 before the first leaf and 200 after, on the A2A listener (public, behind a bearer for the
/// rest) and on a worker's probe listener, and `/healthz` is 200 throughout.
#[tokio::test]
async fn readiness_is_503_before_the_first_leaf_and_200_after() {
    // `all` runs over SQLite. A worker's probe listener needs the Postgres of `ADAM_TEST_POSTGRES_URL` (SQLite refuses a
    // split role); without it only `all` is covered, and CI sets the variable.
    let postgres = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL");
    let mut roles = vec![("all", None)];
    roles.extend(postgres.map(|url| ("worker", Some(url))));
    for (role, postgres) in roles {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let chain = dir.path().join("chain.pem");
        let key = dir.path().join("key.pem");
        let leaf = vec![
            ("LEAF_SOURCE", "files".to_owned()),
            ("LEAF_CHAIN_FILE", chain.display().to_string()),
            ("LEAF_KEY_FILE", key.display().to_string()),
        ];
        let database = postgres
            .unwrap_or_else(|| format!("sqlite://{}", dir.path().join("adam.sqlite").display()));
        let config = service_config(&database, role, addr.port(), &leaf);
        // The files are not there yet: the first ask fails, and the process is not ready.
        let signing = Signing::start(&config.leaf)
            .unwrap()
            .expect("a leaf source");
        let agents = Agents::new("leaf-ready", |b| b)
            .card_if(config.role.runs_control_plane().then(|| {
                AgentCardConfig::new(
                    "leaf-ready",
                    "A test agent.",
                    "http://agent.test:8080/".parse().unwrap(),
                    "0.0.1",
                )
            }))
            .options(RuntimeOptions::default())
            .signing(Some(signing.clone()));
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let handle: tokio::task::JoinHandle<Result<(), ServeError>> = tokio::spawn(async move {
            adam_service::serve_on(&config, agents, listener, async {
                let _ = rx.await;
            })
            .await
        });
        for _ in 0..600 {
            assert!(
                !handle.is_finished(),
                "{role}: serve ended: {:?}",
                handle.await
            );
            if status_of(addr, "/healthz").await == Some(200) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            status_of(addr, "/readyz").await,
            Some(503),
            "{role}: before the first leaf"
        );
        assert!(!signing.ready());
        // The leaf arrives (the holder asks again after its first backoff).
        TestLeaf::new().write(dir.path(), -60, 3600);
        until_status(addr, "/readyz", 200, Duration::from_secs(15)).await;
        assert!(signing.ready(), "{role}");
        assert_eq!(
            status_of(addr, "/healthz").await,
            Some(200),
            "{role}: liveness is unchanged"
        );
        let _ = stop.send(());
        tokio::time::timeout(Duration::from_secs(30), handle)
            .await
            .expect("serve stops")
            .expect("serve does not panic")
            .expect("serve stops cleanly");
    }
}

#[tokio::test]
async fn with_no_leaf_source_readiness_depends_on_no_leaf() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = adam_service::leaf::readiness(None);
    tokio::spawn(async move { axum::serve(listener, app).await });
    assert_eq!(status_of(addr, "/readyz").await, Some(200));
}

// ---- no key on disk or in the environment ----

/// A source in memory: a new key and a certificate for it at each ask. Nothing here is written anywhere.
struct InMemory;

impl LeafSource for InMemory {
    fn leaf(&self) -> LeafFuture<'_> {
        Box::pin(async {
            let key = SigningKey::generate().unwrap();
            let signer =
                ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
                    .unwrap();
            let signer = ring::signature::Ed25519KeyPair::from_pkcs8(signer.as_ref()).unwrap();
            let now = jiff::Timestamp::now();
            let cert = certificate(
                &signer,
                &key.spki(),
                now - jiff::SignedDuration::from_secs(60),
                now + jiff::SignedDuration::from_secs(3600),
            );
            Leaf::new(key, vec![cert])
        })
    }
}

fn files_holding_a_private_key(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let needle = private_key_header();
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.len() < (4 << 20)
                && std::fs::read(&path).is_ok_and(|b| String::from_utf8_lossy(&b).contains(&needle))
            {
                found.push(path);
            }
        }
    }
    found
}

#[tokio::test]
async fn no_key_file_and_no_key_variable_exist_after_start() {
    let work = tempfile::tempdir().unwrap();
    let signing = Signing::with_source(Arc::new(InMemory));
    until_ready(&signing).await;
    // It signs: there is a key, and it is in memory.
    let signer = signing.signer().unwrap();
    assert!(signer.sign(b"x").is_ok());
    // The environment holds no PEM private key and no variable that names one.
    for (name, value) in std::env::vars() {
        assert!(
            !value.contains(&private_key_header()) && !value.contains("PRIVATE KEY"),
            "{name} holds a private key"
        );
        assert!(
            !["LEAF_KEY", "PRIVATE_KEY", "SIGNING_KEY"]
                .iter()
                .any(|part| name.contains(part)),
            "{name} names a key"
        );
    }
    // Neither the work directory nor the crate's own directory (the process's working directory) holds one.
    assert!(files_holding_a_private_key(work.path()).is_empty());
    let cwd = std::env::current_dir().unwrap();
    assert!(
        files_holding_a_private_key(&cwd).is_empty(),
        "a private key is on disk under {}",
        cwd.display()
    );
    // And the Debug of what the process holds shows none of it.
    assert!(!format!("{signing:?} {signer:?}").contains("PRIVATE"));
}

// ---- a model call under MODEL_AUTH=leaf ----

const RESPONSE: &str = r#"{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hi"}]}],"usage":{"input_tokens":1,"output_tokens":1}}"#;

async fn gateway() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/v1/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(RESPONSE, "application/json"))
        .mount(&server)
        .await;
    server
}

fn request_of(text: &str) -> ModelRequest {
    let mut request = ModelRequest::new("m");
    Arc::make_mut(&mut request.messages).push(Message::user_text(text));
    request.run = Some("run-root-1".into());
    let binding = "hGFhYWJj";
    request.prompt_statement = Some(
        adam_model::PromptStatement::new(
            adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p")),
            binding,
        )
        .unwrap(),
    );
    request
}

/// The client `MODEL_AUTH=leaf` builds, over the leaf in `dir`, towards `server`.
async fn leaf_client(
    server: &MockServer,
    dir: &std::path::Path,
) -> (adam_model::DynModel, Signing) {
    let (chain, key) = (dir.join("chain.pem"), dir.join("key.pem"));
    let pairs = model_pairs(&format!("{}/openai/v1", server.uri()), &chain, &key);
    let mut problems = Vec::new();
    let model = ModelConfig::parse(&vars_of(&pairs), &mut problems);
    let leaf = LeafConfig::parse(&vars_of(&pairs), &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.leaf_signed);
    let signing = Signing::start(&leaf).unwrap().expect("a leaf source");
    let client = model.with_signing(Some(signing.clone())).client().unwrap();
    (client, signing)
}

fn header(request: &wiremock::Request, name: &str) -> Option<String> {
    request
        .headers
        .get(name)
        .map(|v| v.to_str().unwrap().to_owned())
}

const MEDIA: &str = "application/vnd.another.cose+cbor-seq; v=1";

fn expect<'a>() -> Expect<'a> {
    Expect {
        media_type: MEDIA,
        method: "POST",
        path: "/openai/v1/responses",
        now: jiff::Timestamp::now().as_second(),
        max_lifetime: 900,
        max_total: 1 << 20,
    }
}

#[tokio::test]
async fn a_small_body_reaches_the_gateway_as_a_signed_message() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = TestLeaf::new();
    leaf.write(dir.path(), -60, 3600);
    let server = gateway().await;
    let (client, signing) = leaf_client(&server, dir.path()).await;
    until_ready(&signing).await;

    let mut request = request_of("hello");
    let pledge = adam_core::turn::testkit::prompt_signature([9; 8], Some(b"pledge"));
    request.prompt_statement = request
        .prompt_statement
        .map(|pair| pair.with_pledge(pledge.clone()).unwrap());
    client.complete(request).await.unwrap();

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let sent = &received[0];
    assert_eq!(sent.url.path(), "/openai/v1/responses");
    assert_eq!(header(sent, "content-type").as_deref(), Some(MEDIA));
    // No key, no bearer: the signature is the credential.
    assert!(header(sent, "authorization").is_none());
    assert!(
        header(sent, STREAM_HEADER).is_none(),
        "a single message has no Stream-Header"
    );
    assert_eq!(header(sent, "x-run-id").as_deref(), Some("run-root-1"));
    assert!(header(sent, "prompt-user-signature").is_some());
    assert_eq!(header(sent, "prompt-binding").as_deref(), Some("hGFhYWJj"));
    assert_eq!(header(sent, "project-pledge"), Some(pledge));
    assert!(sent.body.len() < MESSAGE_MAX + 512);

    let incoming = Incoming::parse(&sent.body).unwrap();
    assert_eq!(incoming.kid(), signing.signer().unwrap().kid());
    let Verified::Message(message) = incoming.verify(&leaf.verifying(), &expect()).unwrap() else {
        panic!("a single message");
    };
    assert_eq!(message.content_type, "application/json");
    assert!(
        message.exp - jiff::Timestamp::now().as_second()
            <= i64::try_from(CALL_TTL.as_secs()).unwrap()
    );
    let body: serde_json::Value = serde_json::from_slice(&message.body).unwrap();
    assert!(body.to_string().contains("hello"), "{body}");
    // Verified against the wrong method or path, it is refused.
    let wrong = Expect {
        path: "/other",
        ..expect()
    };
    assert!(incoming.verify(&leaf.verifying(), &wrong).is_err());
    let wrong = Expect {
        method: "GET",
        ..expect()
    };
    assert!(incoming.verify(&leaf.verifying(), &wrong).is_err());
}

#[tokio::test]
async fn a_large_body_reaches_the_gateway_as_a_signed_stream_with_its_header() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = TestLeaf::new();
    leaf.write(dir.path(), -60, 3600);
    let server = gateway().await;
    let (client, signing) = leaf_client(&server, dir.path()).await;
    until_ready(&signing).await;

    let big = "x".repeat(3 * MESSAGE_MAX);
    client.complete(request_of(&big)).await.unwrap();

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let sent = &received[0];
    assert_eq!(header(sent, "content-type").as_deref(), Some(MEDIA));
    assert!(header(sent, "authorization").is_none());
    assert_eq!(header(sent, "x-run-id").as_deref(), Some("run-root-1"));
    let stream_header = header(sent, STREAM_HEADER).expect("a Stream-Header");
    let head = URL_SAFE_NO_PAD.decode(stream_header).unwrap();
    // The body begins with the same two items.
    assert!(sent.body.starts_with(&head));

    let incoming = Incoming::parse(&head).unwrap();
    assert_eq!(incoming.kid(), signing.signer().unwrap().kid());
    let Verified::Stream(header) = incoming.verify(&leaf.verifying(), &expect()).unwrap() else {
        panic!("a stream");
    };
    assert_eq!(header.content_type, "application/json");
    let mut stream = StreamBody::new(header, leaf.verifying(), 1 << 20);
    let chunks = stream.push(&sent.body).unwrap();
    stream.finish().unwrap();
    let body: Vec<u8> = chunks.concat();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(body.to_string().contains(&big));
    let wrong = Expect {
        path: "/openai/v1/chat/completions",
        ..expect()
    };
    assert!(incoming.verify(&leaf.verifying(), &wrong).is_err());
}

#[tokio::test]
async fn with_the_leaf_expired_the_call_fails_and_nothing_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    // A leaf that ended a second ago: held, but never ready, and never used to sign.
    TestLeaf::new().write(dir.path(), -3600, -1);
    let server = gateway().await;
    let (client, signing) = leaf_client(&server, dir.path()).await;
    // Give the holder time to read the files.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!signing.ready());
    assert!(signing.signer().is_err());

    let error = client.complete(request_of("hello")).await.unwrap_err();
    assert!(
        error.to_string().contains("not sent unsigned"),
        "a typed error naming why: {error}"
    );
    assert!(
        server.received_requests().await.unwrap().is_empty(),
        "nothing was sent"
    );
}

#[tokio::test]
async fn a_client_for_leaf_is_not_built_without_the_leaf() {
    let server = gateway().await;
    let dir = tempfile::tempdir().unwrap();
    let pairs = model_pairs(
        &format!("{}/openai/v1", server.uri()),
        &dir.path().join("c"),
        &dir.path().join("k"),
    );
    let mut problems = Vec::new();
    let model = ModelConfig::parse(&vars_of(&pairs), &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    let error = model.client().err().expect("no client without a leaf");
    assert!(error.to_string().contains("MODEL_AUTH=leaf"), "{error}");
}

#[tokio::test]
async fn a_call_is_signed_again_with_a_fresh_nonce() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = TestLeaf::new();
    leaf.write(dir.path(), -60, 3600);
    let server = gateway().await;
    let (client, signing) = leaf_client(&server, dir.path()).await;
    until_ready(&signing).await;
    client.complete(request_of("hello")).await.unwrap();
    client.complete(request_of("hello")).await.unwrap();
    let received = server.received_requests().await.unwrap();
    let nonce = |r: &wiremock::Request| {
        let Incoming::Message(m) = Incoming::parse(&r.body).unwrap() else {
            panic!("a message");
        };
        let Verified::Message(m) = Incoming::Message(m)
            .verify(&leaf.verifying(), &expect())
            .unwrap()
        else {
            panic!("a message");
        };
        m.nonce
    };
    assert_ne!(nonce(&received[0]), nonce(&received[1]));
    let _ = spki;
}
