//! Faults on the wire (ADR 0095, T3b, layer 2): a [toxiproxy](https://github.com/Shopify/toxiproxy) between a store and its
//! real server, driven over its HTTP API.
//!
//! * a **request cut** ([`Wire::Requests`]): a `reset_peer` toxic on the way to the server. The request never arrives, so the
//!   call was **not** performed.
//! * a **reply cut** ([`Wire::Replies`]): a `limit_data` toxic on the way back. The request arrives and the server performs it,
//!   and the caller sees a connection that dies after `after_bytes` bytes of the answer: a **lost acknowledgement**. With
//!   `after_bytes` between two commands of one store operation (MongoDB writes the rows, the references and then the head, as
//!   commands), it lands **between** them.
//! * a **stall** ([`Wire::Latency`], [`Wire::Hang`]): the reply is held for longer than the caller's deadline, or held and the
//!   connection then closed. The stores have no deadline of their own on the wire, so the call is given one
//!   ([`Cut::deadline`]) and dropped when it passes.
//!
//! The suite needs a toxiproxy server: `ADAM_TEST_TOXIPROXY_URL` (`http://127.0.0.1:8474`, the `faults` profile of
//! `compose.yaml`). Without it a test skips, and under `ADAM_TEST_REQUIRE_TOXIPROXY=1` it fails.
//!
//! No HTTP client is a dependency of this crate: the API is a handful of small JSON requests, spoken over a `tokio` socket.

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_cell::Cell;
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::fault::{Cut, Mode};

/// The variable that names the toxiproxy API (`http://host:port`).
pub const URL_VAR: &str = "ADAM_TEST_TOXIPROXY_URL";
/// When `1` or `true`, a test that would skip for want of toxiproxy (or of a container to kill) fails instead.
pub const REQUIRE_VAR: &str = "ADAM_TEST_REQUIRE_TOXIPROXY";

/// Whether [`REQUIRE_VAR`] forbids skipping.
pub fn require() -> bool {
    matches!(
        std::env::var(REQUIRE_VAR).ok().as_deref(),
        Some("1" | "true")
    )
}

/// Report a test skipped for want of toxiproxy, or of what the kills need.
///
/// # Panics
///
/// When [`REQUIRE_VAR`] is `1` or `true`.
#[track_caller]
pub fn skipped(reason: &str) {
    assert!(
        !require(),
        "test would be skipped ({reason}) but {REQUIRE_VAR}=1 forbids skipping"
    );
    eprintln!("skipped: {reason}");
}

/// The process-wide turn of the tests that use one proxy: a toxic cuts every connection of its proxy, so two tests of one process must
/// not hold it at once (nextest runs each test in its own process and serialises them with a test group instead).
pub async fn proxy_lock() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}

/// A toxiproxy server.
#[derive(Clone, Debug)]
pub struct Toxiproxy {
    addr: String,
}

impl Toxiproxy {
    /// The server named by [`URL_VAR`], or `None` (a skip, or a failure under [`REQUIRE_VAR`]).
    pub fn from_env() -> Option<Self> {
        match std::env::var(URL_VAR) {
            Ok(url) if !url.is_empty() => Some(Self::new(&url)),
            _ => {
                skipped(&format!("{URL_VAR} is not set"));
                None
            }
        }
    }

    /// A client of the server at `url` (`http://host:port`; the scheme and a trailing `/` are optional).
    pub fn new(url: &str) -> Self {
        let addr = url
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        Self { addr }
    }

    /// One request and its answer: the status and the body. Panics are the caller's: a test cannot go on without the server.
    async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, String) {
        let payload = body.map(Value::to_string).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            self.addr,
            payload.len()
        );
        let mut stream =
            tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&self.addr))
                .await
                .unwrap_or_else(|_| panic!("toxiproxy at {} did not answer in 5 s", self.addr))
                .unwrap_or_else(|e| panic!("toxiproxy at {}: {e}", self.addr));
        stream.write_all(request.as_bytes()).await.expect("send");
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
            .await
            .expect("toxiproxy answered within 10 s")
            .expect("read");
        parse_response(&raw)
    }

    async fn ok(&self, method: &str, path: &str, body: Option<&Value>) -> String {
        let (status, text) = self.call(method, path, body).await;
        assert!(
            (200..300).contains(&status),
            "toxiproxy {method} {path} answered {status}: {text}"
        );
        text
    }

    /// Make the proxy `name`: it listens on `listen` (`host:port`, on the toxiproxy host) and forwards to `upstream`. One of
    /// that name that exists is deleted first, so a test starts from a proxy with no toxic and no stale connection.
    pub async fn proxy(&self, name: &str, listen: &str, upstream: &str) -> Arc<Proxy> {
        let (status, _) = self.call("DELETE", &format!("/proxies/{name}"), None).await;
        assert!(
            status == 204 || status == 404,
            "toxiproxy: deleting proxy {name} answered {status}"
        );
        self.ok(
            "POST",
            "/proxies",
            Some(&json!({ "name": name, "listen": listen, "upstream": upstream, "enabled": true })),
        )
        .await;
        Arc::new(Proxy {
            api: self.clone(),
            name: name.to_owned(),
        })
    }
}

/// One proxy of a toxiproxy server.
#[derive(Debug)]
pub struct Proxy {
    api: Toxiproxy,
    name: String,
}

impl Proxy {
    /// Add the toxic `kind` named `name` on `stream` (`upstream`: the way to the server, `downstream`: the way back).
    pub async fn add_toxic(&self, name: &str, kind: &str, stream: &str, attributes: Value) {
        self.api
            .ok(
                "POST",
                &format!("/proxies/{}/toxics", self.name),
                Some(&json!({
                    "name": name, "type": kind, "stream": stream, "toxicity": 1.0, "attributes": attributes
                })),
            )
            .await;
    }

    /// Remove every toxic: the wire is clean again.
    pub async fn clear(&self) {
        let list = self
            .api
            .ok("GET", &format!("/proxies/{}/toxics", self.name), None)
            .await;
        let toxics: Vec<Value> = serde_json::from_str(&list).unwrap_or_default();
        for toxic in toxics {
            if let Some(name) = toxic.get("name").and_then(Value::as_str) {
                self.api
                    .ok(
                        "DELETE",
                        &format!("/proxies/{}/toxics/{name}", self.name),
                        None,
                    )
                    .await;
            }
        }
    }

    /// Stop the proxy from accepting and drop its connections (`enabled: false`); [`enable`](Self::enable) undoes it.
    pub async fn disable(&self) {
        self.api
            .ok(
                "POST",
                &format!("/proxies/{}", self.name),
                Some(&json!({ "enabled": false })),
            )
            .await;
    }

    /// Accept again after [`disable`](Self::disable).
    pub async fn enable(&self) {
        self.api
            .ok(
                "POST",
                &format!("/proxies/{}", self.name),
                Some(&json!({ "enabled": true })),
            )
            .await;
    }
}

fn parse_response(raw: &[u8]) -> (u16, String) {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let chunked = head
        .lines()
        .any(|l| l.eq_ignore_ascii_case("transfer-encoding: chunked"));
    if !chunked {
        return (status, body.to_owned());
    }
    // chunked: `<hex size>\r\n<bytes>\r\n` ... `0\r\n\r\n`
    let mut out = String::new();
    let mut rest = body;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after.get(n + 2..).unwrap_or("");
    }
    (status, out)
}

/// Where a fault sits on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// Reset the connection on the way to the server: the request is lost, the call was not performed.
    Requests,
    /// Cut the connection on the way back after `after_bytes` bytes of the server's answers: the request arrived and was
    /// performed, the acknowledgement is lost. `0` loses the whole answer.
    Replies { after_bytes: u64 },
    /// Hold every answer for `delay`, longer than the `deadline` the call is given. The answer is delivered when the cut
    /// is lifted, so the connection is intact afterwards.
    Latency { delay: Duration, deadline: Duration },
    /// Swallow every answer, close the connection after `close_after`, and give the call a `deadline` shorter than that.
    /// What the server did stays; the answer never arrives, and the connection that was waiting for it is gone.
    Hang {
        close_after: Duration,
        deadline: Duration,
    },
}

/// A [`Cut`] that sets one [`Wire`] fault on a [`Proxy`].
pub struct ProxyCut {
    proxy: Arc<Proxy>,
    wire: Wire,
    armed_at: Cell<Option<Instant>>,
}

impl ProxyCut {
    /// A cut of `wire` on `proxy`.
    pub fn new(proxy: Arc<Proxy>, wire: Wire) -> Arc<Self> {
        Arc::new(Self {
            proxy,
            wire,
            armed_at: Cell::new(None),
        })
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[async_trait]
impl Cut for ProxyCut {
    async fn arm(&self) {
        self.armed_at.with(|at| *at = Some(Instant::now()));
        match self.wire {
            Wire::Requests => {
                self.proxy
                    .add_toxic(
                        "cut-requests",
                        "reset_peer",
                        "upstream",
                        json!({ "timeout": 0 }),
                    )
                    .await;
            }
            Wire::Replies { after_bytes } => {
                self.proxy
                    .add_toxic(
                        "cut-replies",
                        "limit_data",
                        "downstream",
                        json!({ "bytes": after_bytes }),
                    )
                    .await;
            }
            Wire::Latency { delay, .. } => {
                self.proxy
                    .add_toxic(
                        "hold-replies",
                        "latency",
                        "downstream",
                        json!({ "latency": ms(delay), "jitter": 0 }),
                    )
                    .await;
            }
            Wire::Hang { close_after, .. } => {
                self.proxy
                    .add_toxic(
                        "swallow-replies",
                        "timeout",
                        "downstream",
                        json!({ "timeout": ms(close_after) }),
                    )
                    .await;
            }
        }
    }

    async fn disarm(&self) {
        if let Wire::Hang { close_after, .. } = self.wire {
            // The toxic closes the connection that waits for the swallowed answer; lift it only after that, or the
            // connection would stay open and wedged, waiting for an answer that will never come.
            let armed = self.armed_at.with(|at| *at).unwrap_or_else(Instant::now);
            let due = armed + close_after + Duration::from_millis(250);
            tokio::time::sleep_until(tokio::time::Instant::from_std(due)).await;
        }
        self.proxy.clear().await;
    }

    fn lands(&self) -> Option<Mode> {
        match self.wire {
            Wire::Requests => Some(Mode::Before),
            _ => None,
        }
    }

    fn deadline(&self) -> Option<Duration> {
        match self.wire {
            Wire::Latency { deadline, .. } | Wire::Hang { deadline, .. } => Some(deadline),
            _ => None,
        }
    }
}

/// A store reached through a proxy: the one that is cut.
pub struct Wired {
    /// The store that talks to the server through the proxy.
    pub through: adam_core::DynStore,
    /// The proxy.
    pub proxy: Arc<Proxy>,
}

/// The proxy of a test: where the stores of an adapter connect to reach the database through toxiproxy.
pub struct Route {
    /// The proxy.
    pub proxy: Arc<Proxy>,
    /// The database's URL with its host and port replaced by the proxy's.
    pub url: String,
}

/// Make the proxy of one database for a test.
///
/// * `name`: the proxy's name on the toxiproxy server (and the lowercase tag in the variables below).
/// * `direct`: the URL the test uses to reach the database directly (`ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_MONGODB_URI`).
/// * the proxy listens on `0.0.0.0:<port>` where the port is `ADAM_TEST_<NAME>_PROXY_PORT` (default `default_port`), and the
///   stores connect to `direct`'s host on that port;
/// * it forwards to `ADAM_TEST_<NAME>_UPSTREAM` (`host:port` as the **toxiproxy server** sees the database), by default the
///   host and port of `direct` (right when toxiproxy shares the network of the test, as in CI; the compose stack sets the
///   service name).
///
/// `None` skips (no toxiproxy, no database) or fails under the two `REQUIRE` variables.
///
/// # Panics
///
/// When `direct` is not a URL with a host.
pub async fn route(name: &str, direct_var: &str, default_port: u16) -> Option<Route> {
    let api = Toxiproxy::from_env()?;
    let direct = adam_core::testing::test_env(direct_var)?;
    let tag = name.to_ascii_uppercase();
    let mut url = url::Url::parse(&direct).unwrap_or_else(|e| panic!("{direct_var}: {e}"));
    let host = url
        .host_str()
        .unwrap_or_else(|| panic!("{direct_var} has no host"))
        .to_owned();
    let direct_port = url.port().unwrap_or(match url.scheme() {
        "postgres" | "postgresql" => 5432,
        "mongodb" => 27017,
        _ => 0,
    });
    let port: u16 = std::env::var(format!("ADAM_TEST_{tag}_PROXY_PORT"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default_port);
    let upstream = std::env::var(format!("ADAM_TEST_{tag}_UPSTREAM"))
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{host}:{direct_port}"));
    let proxy = api
        .proxy(
            &format!("adam-test-{name}"),
            &format!("0.0.0.0:{port}"),
            &upstream,
        )
        .await;
    url.set_port(Some(port))
        .expect("a URL with a host takes a port");
    Some(Route {
        proxy,
        url: url.to_string(),
    })
}

/// How a stall test cuts: the call's deadline, and how long the reply is held (or the connection is held before it is closed).
pub const STALL_DEADLINE: Duration = Duration::from_millis(300);

/// The offsets (bytes of the server's answers) at which [`store_proxy_faults!`](crate::store_proxy_faults) cuts the reply of one commit, in steps, until the
/// commit comes back whole. A step of 8 bytes is narrower than any answer of the adapters, so every boundary between two commands
/// of the commit falls in some step.
pub const OFFSET_STEP: u64 = 8;

/// The most offsets tried: past it the commit's answers are longer than anything the adapters send, and the test fails.
pub const OFFSET_LIMIT: u64 = 16_384;

/// Cut the reply of the last call of a commit script at every offset, and report how many offsets left the state before and after.
///
/// # Panics
///
/// When a state is not allowed, or the cut never lets the commit through.
pub async fn replies_at_every_offset(
    wired: &Wired,
    caps: crate::model::Caps,
    name: &str,
) -> (u64, u64) {
    use crate::properties::faults::{CutLanded, run_cut_last};
    let (mut before, mut after) = (0_u64, 0_u64);
    let mut offset = 0;
    loop {
        let cut = ProxyCut::new(
            wired.proxy.clone(),
            Wire::Replies {
                after_bytes: offset,
            },
        );
        match run_cut_last(&wired.through, caps, name, cut).await {
            CutLanded::NotCut => break,
            CutLanded::NotPerformed => before += 1,
            CutLanded::Performed => after += 1,
        }
        offset += OFFSET_STEP;
        assert!(
            offset <= OFFSET_LIMIT,
            "{name}: the commit's reply was still cut at {OFFSET_LIMIT} bytes"
        );
    }
    eprintln!(
        "{name}: the reply of the commit cut at {} offsets of {OFFSET_STEP} bytes: {before} left the state before it, {after} the state after it, and the commit then came back whole",
        before + after
    );
    (before, after)
}

/// Cut the reply of a `journal_put` for a run that **does not exist** at every offset, until the call comes back whole (with
/// `NotFound`). A store that writes the entry and then checks the run, as MongoDB does, is cut between the two: the entry must not
/// stay (a journal entry without its run), and the retry must answer `NotFound` and not the recorded entry of a run that is gone.
///
/// # Panics
///
/// When a cut leaves an entry, or the retry answers anything but `NotFound`.
pub async fn journal_put_of_a_missing_run_at_every_offset(wired: &Wired, name: &str) -> u64 {
    use adam_core::{JournalEntry, RunId, StoreError};
    use adam_error::Classify;
    wired.through.migrate().await.expect("migrate");
    let mut offset = 0;
    let mut cut_calls = 0_u64;
    loop {
        let ghost = RunId(uuid::Uuid::new_v4());
        let entry = JournalEntry::ok(0, "step", json!({ "offset": offset }));
        let cut = ProxyCut::new(
            wired.proxy.clone(),
            Wire::Replies {
                after_bytes: offset,
            },
        );
        cut.arm().await;
        let answer = wired.through.journal_put(ghost, entry.clone()).await;
        cut.disarm().await;
        match answer {
            Err(StoreError::NotFound(id)) => {
                assert_eq!(id, ghost);
                break;
            }
            Err(e) if e.is_retryable() => {
                cut_calls += 1;
                let left = wired
                    .through
                    .journal_get(ghost, 0)
                    .await
                    .expect("journal_get");
                assert!(
                    left.is_none(),
                    "{name}: a journal_put of a run that does not exist, with its reply cut after {offset} bytes, left the entry {left:?}: a journal entry without its run"
                );
                let retry = wired.through.journal_put(ghost, entry).await;
                assert!(
                    matches!(retry, Err(StoreError::NotFound(_))),
                    "{name}: the retry of a journal_put of a run that does not exist (cut after {offset} bytes) answered {retry:?}, not NotFound"
                );
            }
            other => panic!(
                "{name}: journal_put of a run that does not exist, cut after {offset} bytes, answered {other:?}"
            ),
        }
        offset += OFFSET_STEP;
        assert!(
            offset <= OFFSET_LIMIT,
            "{name}: still cut at {OFFSET_LIMIT} bytes"
        );
    }
    eprintln!("{name}: {cut_calls} cut offsets, none left an entry, every retry answered NotFound");
    cut_calls
}

/// Generate the wire-fault tests of a store behind a toxiproxy (ADR 0095, T3b, layer 2).
///
/// `between_commands = true` (MongoDB: the commit is the rows, the references, then the head, as separate commands) makes the
/// offset test demand that some offset left the state before the commit, which only a cut between two commands can do.
///
/// `$make` is an `async fn() -> Option<`[`Wired`]`>`: the store that talks to its database **through** a proxy ([`route`] makes the
/// proxy and the URL), and `None` skips (no toxiproxy, no database), or fails under `ADAM_TEST_REQUIRE_TOXIPROXY=1`. Seven tests; each
/// takes the process-wide turn of the proxy ([`proxy_lock`]); the nextest group of the database (`store-faults-<database>`) runs them one at a time.
///
/// * `a_request_cut_loses_the_call_and_the_next_call_works`: a [`Wire::Requests`] cut at every call of the scripts. The state is the one
///   before the call, always; the retry applies once.
/// * `a_reply_cut_loses_the_acknowledgement_and_the_retry_changes_nothing`: a [`Wire::Replies`] cut at 0 bytes at every call. The state
///   is the one before or the one after, never a third; some calls were performed; a retry with the write key answers the recorded
///   result (K1).
/// * `a_reply_cut_at_every_offset_of_a_commit_leaves_the_state_before_or_after`: the cut sweeps the offset through the
///   answers of one commit with a body and a blob, so it lands between the commands of the commit.
/// * `a_journal_put_cut_at_every_offset_for_a_run_that_does_not_exist_leaves_no_entry`: a store that writes the entry and then
///   checks the run is cut between the two; no entry may stay, and the retry answers `NotFound`.
/// * `a_stall_past_the_deadline_leaves_the_state_before_or_after_and_the_pool_recovers` ([`Wire::Latency`]) and
///   `a_hung_connection_...` ([`Wire::Hang`]): the call is dropped at a deadline; the script goes on.
#[macro_export]
macro_rules! store_proxy_faults {
    ($make:path) => {
        $crate::store_proxy_faults!($make, release_worker_leases = false, between_commands = false);
    };
    ($make:path, between_commands = $between:expr) => {
        $crate::store_proxy_faults!($make, release_worker_leases = false, between_commands = $between);
    };
    ($make:path, release_worker_leases = $leases:expr, between_commands = $between:expr) => {
        $crate::store_proxy_faults!(@sweep $make, $leases;
            a_request_cut_loses_the_call_and_the_next_call_works = $crate::proxy::Wire::Requests, "requests";
            a_reply_cut_loses_the_acknowledgement_and_the_retry_changes_nothing = $crate::proxy::Wire::Replies { after_bytes: 0 }, "replies";
            a_stall_past_the_deadline_leaves_the_state_before_or_after_and_the_pool_recovers = $crate::proxy::Wire::Latency {
                delay: ::std::time::Duration::from_secs(5),
                deadline: $crate::proxy::STALL_DEADLINE,
            }, "stall";
            a_hung_connection_leaves_the_state_before_or_after_and_the_pool_recovers = $crate::proxy::Wire::Hang {
                close_after: ::std::time::Duration::from_millis(600),
                deadline: $crate::proxy::STALL_DEADLINE,
            }, "hang";
        );

        #[tokio::test]
        async fn a_journal_put_cut_at_every_offset_for_a_run_that_does_not_exist_leaves_no_entry() {
            let _turn = $crate::proxy::proxy_lock().await;
            let Some(wired) = $make().await else { return };
            let cuts = $crate::proxy::journal_put_of_a_missing_run_at_every_offset(
                &wired,
                "a_journal_put_cut_at_every_offset_for_a_run_that_does_not_exist_leaves_no_entry",
            )
            .await;
            assert!(cuts > 0, "no offset cut the call");
        }

        #[tokio::test]
        async fn a_reply_cut_at_every_offset_of_a_commit_leaves_the_state_before_or_after() {
            let _turn = $crate::proxy::proxy_lock().await;
            let _sweep = $crate::properties::sweep_lock().await;
            let Some(wired) = $make().await else { return };
            let caps = $crate::properties::caps_of(&wired.through, $leases);
            let (before, after) = $crate::proxy::replies_at_every_offset(
                &wired,
                caps,
                "a_reply_cut_at_every_offset_of_a_commit_leaves_the_state_before_or_after",
            )
            .await;
            assert!(after > 0, "no cut offset lost only the acknowledgement: {before} before, {after} after");
            // A store that writes a commit as several commands is cut between them: the state is then the one before it.
            assert!(
                !$between || before > 0,
                "no cut offset landed between the commands of the commit: {before} before, {after} after"
            );
        }
    };
    (@sweep $make:path, $leases:expr; $($name:ident = $wire:expr, $kind:literal;)*) => {
        $(
            #[tokio::test]
            async fn $name() {
                let _turn = $crate::proxy::proxy_lock().await;
                let Some(wired) = $make().await else { return };
                let caps = $crate::properties::caps_of(&wired.through, $leases);
                let cut = $crate::proxy::ProxyCut::new(wired.proxy.clone(), $wire);
                let report = $crate::properties::faults::run_cut(
                    wired.through.clone(),
                    caps,
                    $crate::properties::Mode::Main,
                    stringify!($name),
                    cut,
                )
                .await;
                assert!(report.cuts > 0, "the cut struck no call");
                match $kind {
                    "requests" => assert_eq!(
                        report.performed, 0,
                        "a request cut can never be performed: {report:?}"
                    ),
                    "replies" => assert!(
                        report.performed > 0,
                        "no cut reply was a performed call, so no acknowledgement was lost: {report:?}"
                    ),
                    _ => {}
                }
                // Every cut left a clean wire: the next call goes through.
                wired.proxy.clear().await;
            }
        )*
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_response_is_split_into_status_and_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]";
        assert_eq!(parse_response(raw), (200, "[]".to_owned()));
        assert_eq!(parse_response(b"HTTP/1.1 204 No Content\r\n\r\n").0, 204);
    }

    #[test]
    fn a_chunked_response_is_joined() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n[{\"a\"\r\n3\r\n:1}\r\n1\r\n]\r\n0\r\n\r\n";
        assert_eq!(parse_response(raw), (200, "[{\"a\":1}]".to_owned()));
    }

    #[test]
    fn the_url_of_the_server_is_an_address() {
        assert_eq!(
            Toxiproxy::new("http://127.0.0.1:8474/").addr,
            "127.0.0.1:8474"
        );
        assert_eq!(Toxiproxy::new("localhost:8474").addr, "localhost:8474");
    }
}
