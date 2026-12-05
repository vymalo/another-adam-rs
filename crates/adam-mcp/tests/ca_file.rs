//! `MCP_CA_FILE`: an `https` server whose certificate a private CA signed is reached by the thread
//! tools' client and by an MCP server of an `mcp.json` only once the policy trusts that CA beside
//! the default roots. Against a local TLS server that answers every request with a `404`: the test
//! is whether the handshake succeeds (a request arrives) or is refused (none does). The CA, the
//! server's certificate and its key are the test fixtures of `adam-model-openai`, valid until 2126,
//! which sign nothing else.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use adam_mcp::{Endpoint, ExtraRoots, MAX_CA_FILE_BYTES, McpPolicy, RootsError};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use secrecy::SecretString;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../adam-model-openai/tests/fixtures")
        .join(name)
}

/// A TLS server on the loopback that answers every request with `404`. Returns its port and how
/// many requests reached it (a refused handshake is none).
fn tls_server() -> (u16, Arc<AtomicUsize>) {
    let certs = CertificateDer::pem_file_iter(fixture("test-server.pem"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_file(fixture("test-server.key")).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(AtomicUsize::new(0));
    let count = served.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let config = config.clone();
            let count = count.clone();
            std::thread::spawn(move || {
                let _ = answer(stream, config, &count);
            });
        }
    });
    (port, served)
}

fn answer(
    stream: std::net::TcpStream,
    config: Arc<rustls::ServerConfig>,
    served: &AtomicUsize,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let conn = rustls::ServerConnection::new(config).map_err(std::io::Error::other)?;
    let mut tls = BufReader::new(rustls::StreamOwned::new(conn, stream));
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if tls.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    tls.read_exact(&mut body)?;
    served.fetch_add(1, Ordering::SeqCst);
    let tls = tls.get_mut();
    write!(
        tls,
        "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    )?;
    tls.flush()?;
    tls.conn.send_close_notify();
    tls.flush()
}

fn endpoint(port: u16, policy: &McpPolicy) -> Endpoint {
    Endpoint::new(
        &format!("https://localhost:{port}/thread-tools/t/mcp"),
        &SecretString::from("token".to_owned()),
        policy,
    )
    .unwrap()
}

#[tokio::test]
async fn the_thread_tools_endpoint_is_reached_only_with_the_ca() {
    let (port, served) = tls_server();

    let without = endpoint(port, &McpPolicy::default());
    assert!(without.list_tools().await.is_err());
    assert_eq!(
        served.load(Ordering::SeqCst),
        0,
        "the default roots refuse a certificate of a private CA: no request arrives"
    );

    let roots = ExtraRoots::read(&fixture("test-ca.pem")).unwrap();
    assert_eq!(roots.len(), 1);
    let with = endpoint(port, &McpPolicy::default().trust_roots(roots));
    // The server is not an MCP server (it answers 404), so the call fails: but it got there.
    assert!(with.list_tools().await.is_err());
    assert!(
        served.load(Ordering::SeqCst) >= 1,
        "trusting the CA, the handshake succeeds and the request arrives"
    );
}

#[test]
fn the_default_policy_trusts_no_extra_root_and_insecure_stays_off() {
    let policy = McpPolicy::default();
    assert!(policy.roots().is_empty());
    assert!(!policy.insecure_allowed());
    let roots = ExtraRoots::read(&fixture("test-ca.pem")).unwrap();
    let policy = policy.trust_roots(roots);
    assert_eq!(policy.roots().len(), 1);
    assert!(
        !policy.insecure_allowed(),
        "a CA is not a licence for plain http"
    );
    assert!(format!("{policy:?}").contains("ExtraRoots(1)"));
}

#[test]
fn a_file_that_is_no_use_is_refused_at_startup() {
    let dir = std::env::temp_dir().join(format!("adam-mcp-ca-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let missing = ExtraRoots::read(&dir.join("absent.pem")).unwrap_err();
    assert!(matches!(missing, RootsError::Unreadable(_)), "{missing}");

    let empty = dir.join("empty.pem");
    std::fs::write(&empty, "").unwrap();
    let none = ExtraRoots::read(&empty).unwrap_err();
    assert!(none.to_string().contains("no certificate"), "{none}");

    let junk = dir.join("junk.pem");
    std::fs::write(
        &junk,
        "-----BEGIN CERTIFICATE-----\n!!!not base64!!!\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    assert!(ExtraRoots::read(&junk).is_err());

    let big = dir.join("big.pem");
    std::fs::write(
        &big,
        vec![b'\n'; usize::try_from(MAX_CA_FILE_BYTES).unwrap() + 1],
    )
    .unwrap();
    assert!(matches!(
        ExtraRoots::read(&big).unwrap_err(),
        RootsError::TooLarge { limit } if limit == MAX_CA_FILE_BYTES
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
