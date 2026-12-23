//! The `adam-agent` binary with `ADAM_PROFILE=coder` as a process: configuration errors, the roles, an unreachable
//! Postgres, serving and SIGTERM. Offline, except that the cases which need a
//! database use `ADAM_TEST_POSTGRES_URL` (and skip without it).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

// The coder's helpers, shared with the tests of the `adam-coder` crate.
#[path = "../../../crates/adam-coder/tests/common/mod.rs"]
mod common;

use adam_cell::Cell;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use a2a::{Message, Part, Role, SendMessageRequest, StreamResponse, TaskState};
use adam_core::{RunId, RunStatus};
use common::pg::TestDb;
// A folder here is the shipped agent without its `mcp.json` (the shipped one names the GitHub
// server's sidecar, which a test would have to run: see `common::plain_folder`); the tests of
// `mcp.json` write their own.
use common::{edit_instructions, model_response, plain_folder as folder, text_reply, tool_reply};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const PUBLIC_URL: &str = "http://coder.test:8080/";
const A2A_TOKEN: &str = "binary-test-token";
const GITHUB_TOKEN: &str = common::GITHUB_TOKEN;

/// A running `adam-agent` (profile `coder`) and what it wrote.
struct Proc {
    child: Child,
    stdout: Arc<Cell<String>>,
    stderr: Arc<Cell<String>>,
    readers: Vec<tokio::task::JoinHandle<()>>,
    /// The process's working directory: L1 is on by default, in `.adam` of it when no variable names a
    /// state directory, so a test never leaves one in the source tree.
    _cwd: tempfile::TempDir,
}

/// One folder for every test of this file that needs the shipped agent's files and no server of
/// its `mcp.json`: made once, kept until the process ends.
fn plain_agent_dir() -> &'static Path {
    static DIR: adam_cell::OnceCell<tempfile::TempDir> = adam_cell::OnceCell::const_new();
    adam_cell::get_or_init(&DIR, folder).path()
}

/// The environment of a valid configuration, over an empty environment (plus
/// `PATH` and `HOME`, which git and the shell need), so nothing of the
/// developer's shell leaks in.
///
/// The server binds port 0 (the operating system picks a free one, so parallel
/// tests never collide) and logs the address it got; [`Proc::ready`] reads it.
///
/// The agent files are a folder: the shipped `agent/` without its `mcp.json` ([`plain_agent_dir`]),
/// because the shipped file names the GitHub MCP server's sidecar (127.0.0.1:8082), which has to be
/// running. A test of the embedded copy removes `ADAM_AGENT_DIR`;
/// [`the_embedded_agent_connects_the_real_github_mcp_server`] runs the real server and a folder
/// with the shipped file and its port.
fn valid_env(database_url: &str, workspace: &Path) -> Vec<(String, String)> {
    let env = |k: &str, v: String| (k.to_owned(), v);
    vec![
        env(
            "ADAM_AGENT_DIR",
            plain_agent_dir().to_string_lossy().into_owned(),
        ),
        env("DATABASE_URL", database_url.to_owned()),
        env("MODEL_BASE_URL", "http://127.0.0.1:9/v1".to_owned()),
        env("MODEL_API_KEY", String::new()),
        env("MODEL", "test-model".to_owned()),
        // The fakes of these tests answer Chat Completions; the default wire is Responses (ADR 0097).
        env("GITHUB_TOKEN", GITHUB_TOKEN.to_owned()),
        env("A2A_BEARER_TOKENS", A2A_TOKEN.to_owned()),
        // The tests talk the standard bindings with the SDK client; they are an opt-in (ADR 0108).
        env("A2A_BINDINGS", "standard".to_owned()),
        env("PUBLIC_URL", PUBLIC_URL.to_owned()),
        env("LISTEN_ADDR", "127.0.0.1:0".to_owned()),
        env("WORKSPACE_ROOT", workspace.to_string_lossy().into_owned()),
    ]
}

/// `valid_env` for `role`, with only the variables the role reads: without the front's variables
/// when the role serves no A2A, and without the model, GitHub and workspace variables when it runs
/// no workers, so a test proves that the process starts without them.
fn role_env(role: &str, database_url: &str, workspace: &Path) -> Vec<(String, String)> {
    let mut env = valid_env(database_url, workspace);
    env.push(("ROLE".to_owned(), role.to_owned()));
    if role == "worker" {
        env.retain(|(k, _)| k != "A2A_BEARER_TOKENS" && k != "PUBLIC_URL");
    }
    if role == "control-plane" {
        env.retain(|(k, _)| {
            !matches!(
                k.as_str(),
                "MODEL_BASE_URL" | "MODEL_API_KEY" | "MODEL" | "GITHUB_TOKEN" | "WORKSPACE_ROOT"
            )
        });
    }
    env
}

impl Proc {
    fn spawn(env: &[(String, String)]) -> Self {
        let cwd = tempfile::tempdir().expect("a working directory");
        let mut command = Command::new(env!("CARGO_BIN_EXE_adam-agent"));
        command
            .current_dir(cwd.path())
            .env_clear()
            .env("ADAM_PROFILE", "coder")
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", std::env::var("HOME").unwrap_or_default())
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn().expect("adam-agent starts");
        let mut readers = Vec::new();
        let mut capture = |stream: Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>| {
            let text = Arc::new(Cell::new(String::new()));
            let sink = text.clone();
            if let Some(stream) = stream {
                readers.push(tokio::spawn(async move {
                    let mut lines = BufReader::new(stream).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        sink.with(|text| {
                            text.push_str(&line);
                            text.push('\n');
                        })
                    }
                }));
            }
            text
        };
        let stdout = capture(child.stdout.take().map(|s| Box::new(s) as _));
        let stderr = capture(child.stderr.take().map(|s| Box::new(s) as _));
        Self {
            child,
            stdout,
            stderr,
            readers,
            _cwd: cwd,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id().expect("the process is running")
    }

    fn stdout(&self) -> String {
        self.stdout.get()
    }

    fn stderr(&self) -> String {
        self.stderr.get()
    }

    /// Everything it printed, for failure messages.
    fn logs(&self) -> String {
        format!("stdout:\n{}\nstderr:\n{}", self.stdout(), self.stderr())
    }

    async fn sigterm(&self) {
        let status = Command::new("kill")
            .args(["-TERM", &self.pid().to_string()])
            .status()
            .await
            .expect("kill runs");
        assert!(status.success());
    }

    /// Wait for the process to exit on its own.
    async fn exit_within(&mut self, limit: Duration) -> ExitStatus {
        let status = match tokio::time::timeout(limit, self.child.wait()).await {
            Ok(status) => status.expect("wait"),
            Err(_) => panic!("still running after {limit:?}\n{}", self.logs()),
        };
        // Everything it wrote is in the pipes now; let the readers drain them.
        for reader in self.readers.drain(..) {
            let _ = reader.await;
        }
        status
    }

    fn still_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The address from the `listening` log line, once there is one.
    fn bound_addr(&self) -> Option<SocketAddr> {
        self.stdout().lines().find_map(|line| {
            let log: Value = serde_json::from_str(line).ok()?;
            (log["fields"]["message"] == "listening")
                .then(|| log["fields"]["addr"].as_str()?.parse().ok())
                .flatten()
        })
    }

    /// Wait until the process logged that `LISTEN` is active, so it hears other processes.
    async fn notifying(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.stdout().contains("listening for notifications") {
            assert!(self.still_running(), "exited early\n{}", self.logs());
            assert!(
                Instant::now() < deadline,
                "never listened for notifications\n{}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the server logged its address and `/healthz` answers 200;
    /// returns the address.
    async fn ready(&mut self) -> SocketAddr {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(
                self.still_running(),
                "exited before serving\n{}",
                self.logs()
            );
            let Some(addr) = self.bound_addr() else {
                assert!(
                    Instant::now() < deadline,
                    "never started listening\n{}",
                    self.logs()
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let probe = tokio::time::timeout(
                Duration::from_secs(2),
                common::try_raw(addr, "GET", "/healthz", None),
            )
            .await;
            if matches!(probe, Ok(Ok((200, _)))) {
                return addr;
            }
            assert!(
                Instant::now() < deadline,
                "never became ready\n{}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

// ------------------------------------------------------------------- offline

/// The failure the process logged, as one structured line: the `fields` of the
/// `adam-agent failed` event on stdout (the JSON logger's stream). A failure is
/// exactly one such line, and nothing goes to stderr.
fn failure(p: &Proc) -> Value {
    let out = p.stdout();
    let lines: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["fields"]["message"] == "adam-agent failed")
        .collect();
    assert_eq!(lines.len(), 1, "exactly one failure line:\n{}", p.logs());
    assert_eq!(lines[0]["level"], "ERROR", "{}", p.logs());
    assert!(
        p.stderr().trim().is_empty(),
        "no Debug dump outside the logger:\n{}",
        p.stderr()
    );
    lines[0]["fields"].clone()
}

/// `MODEL_WIRE` (ADR 0097): a word that is no wire exits 78 naming the variable, and so does a
/// setting of another wire (`MODEL_ANTHROPIC_*` off the Messages wire, a chat-only one on it, or on
/// the default).
#[tokio::test]
async fn an_unbuilt_or_unknown_model_wire_exits_78() {
    let tmp = tempfile::tempdir().unwrap();
    let refused = |extra: Vec<(&str, &str)>| {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        env.extend(extra.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())));
        async move {
            let mut p = Proc::spawn(&env);
            let status = p.exit_within(Duration::from_secs(30)).await;
            assert_eq!(status.code(), Some(78), "{}", p.logs());
            failure(&p)["error"].as_str().unwrap().to_owned()
        }
    };
    for (word, says) in [("grpc", "must be")] {
        let err = refused(vec![("MODEL_WIRE", word)]).await;
        assert!(err.contains("MODEL_WIRE") && err.contains(says), "{err}");
    }
    for (wire, name, value, says) in [
        ("anthropic", "MODEL_ANTHROPIC_AUTH", "basic", "must be"),
        (
            "anthropic",
            "MODEL_ECHO_REASONING",
            "reasoning",
            "MODEL_WIRE=chat",
        ),
        (
            "chat",
            "MODEL_ANTHROPIC_AUTH",
            "bearer",
            "only fits MODEL_WIRE=anthropic",
        ),
    ] {
        let err = refused(vec![("MODEL_WIRE", wire), (name, value)]).await;
        assert!(
            err.contains(name) && err.contains(says),
            "{wire} {name}: {err}"
        );
    }
    let err = refused(vec![("MODEL_ECHO_REASONING", "reasoning")]).await;
    assert!(
        err.contains("MODEL_ECHO_REASONING") && err.contains("MODEL_WIRE=chat"),
        "{err}"
    );
}

/// The process starts on each wire, and on none (which is `responses`).
#[tokio::test]
async fn the_process_starts_on_each_model_wire_and_on_none() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    for wire in [Some("responses"), Some("chat"), Some("anthropic"), None] {
        let mut env = valid_env(&db.url(), tmp.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        if let Some(wire) = wire {
            env.push(("MODEL_WIRE".to_owned(), wire.to_owned()));
        }
        let mut p = Proc::spawn(&env);
        p.ready().await;
        p.sigterm().await;
        let status = p.exit_within(Duration::from_secs(15)).await;
        assert_eq!(status.code(), Some(0), "{wire:?}: {}", p.logs());
    }
    db.finish().await;
}

/// A misconfigured deployment must be fixed in one round trip: every problem
/// is listed, the exit code is 78 (`EX_CONFIG`, so a supervisor does not
/// restart it), and nothing is started.
#[tokio::test]
async fn missing_and_bad_variables_are_reported_together_and_exit_78() {
    // Nothing set.
    let mut p = Proc::spawn(&[]);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let fields = failure(&p);
    assert_eq!(fields["code"], 78);
    let err = fields["error"].as_str().unwrap().to_owned();
    assert!(err.contains("reading the configuration"), "{err}");
    for name in [
        "DATABASE_URL",
        "MODEL_BASE_URL",
        "MODEL_API_KEY",
        "MODEL",
        "GITHUB_TOKEN",
        "PUBLIC_URL",
        "A2A_BEARER_TOKENS",
    ] {
        assert!(err.contains(name), "{name} missing from:\n{err}");
    }

    // Set, but wrong in the new variables too.
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.push(("ALLOWED_REPO_HOSTS".into(), "https://github.com/x".into()));
    env.push(("ALLOW_LOCAL_REPOS".into(), "sure".into()));
    env.push(("GITHUB_API_URL".into(), "ftp://api.example".into()));
    env.push(("WORKERS".into(), "0".into()));
    env.push(("WORKSPACE_SWEEP_SECS".into(), "often".into()));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    for name in [
        "ALLOWED_REPO_HOSTS",
        "ALLOW_LOCAL_REPOS",
        "GITHUB_API_URL",
        "WORKERS",
        "WORKSPACE_SWEEP_SECS",
    ] {
        assert!(err.contains(name), "{name} missing from:\n{err}");
    }
    assert!(
        !err.contains("connecting to Postgres"),
        "a bad configuration must stop before anything connects:\n{err}"
    );
    assert!(!err.contains(GITHUB_TOKEN), "{err}");
}

/// `ROLE` is one of `all`, `control-plane` and `worker`. Anything else is a configuration
/// error (exit 78) that names the variable and the accepted values, and nothing is started.
#[tokio::test]
async fn an_unknown_role_is_a_configuration_error_naming_the_accepted_values() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.push(("ROLE".into(), "boss".into()));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let fields = failure(&p);
    assert_eq!(fields["code"], 78);
    let err = fields["error"].as_str().unwrap().to_owned();
    assert!(err.contains("ROLE"), "{err}");
    assert!(err.contains("\"boss\""), "{err}");
    for accepted in ["all", "control-plane", "worker"] {
        assert!(err.contains(accepted), "{accepted} missing from:\n{err}");
    }
    assert!(
        !err.contains("connecting to Postgres"),
        "a bad role must stop before anything connects:\n{err}"
    );
}

/// `WORKSPACE_PLACEMENT` and `WORKER_ID`: a placement that pins runs needs a stable worker id,
/// the coder's tools need a workspace, and every such mistake is exit 78 naming the variable,
/// with nothing connected or started.
#[tokio::test]
async fn a_bad_placement_is_a_configuration_error_naming_the_variable() {
    let tmp = tempfile::tempdir().unwrap();
    let cases: [(&str, Option<&str>, &str); 4] = [
        ("affinity", None, "WORKER_ID is required"),
        ("isolated", None, "WORKER_ID is required"),
        ("a2a-only", Some("coder-0"), "a2a-only"),
        ("pinned", None, "\"pinned\""),
    ];
    for (placement, worker_id, wants) in cases {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.push(("WORKSPACE_PLACEMENT".into(), placement.into()));
        if let Some(id) = worker_id {
            env.push(("WORKER_ID".into(), id.into()));
        }
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(30)).await;
        assert_eq!(status.code(), Some(78), "{placement}: {}", p.logs());
        let fields = failure(&p);
        assert_eq!(fields["code"], 78);
        let err = fields["error"].as_str().unwrap().to_owned();
        assert!(
            err.contains("WORKSPACE_PLACEMENT") || err.contains("WORKER_ID"),
            "{err}"
        );
        assert!(
            err.contains(wants),
            "{placement}: {wants:?} missing from:\n{err}"
        );
        assert!(
            !err.contains("connecting to Postgres"),
            "a bad placement must stop before anything connects:\n{err}"
        );
    }
}

/// What each role requires. The model and GitHub variables belong to the roles that run workers
/// (`all`, `worker`); a control plane starts without them (`a_control_plane_serves_a2a_...`). A
/// missing front variable is one only for the roles that serve A2A. (That a worker *starts*
/// without them is `a_worker_serves_only_healthz_...`.)
#[tokio::test]
async fn each_role_reports_the_variables_it_is_missing_and_exits_78() {
    let tmp = tempfile::tempdir().unwrap();
    for (role, remove, reported) in [
        ("control-plane", "A2A_BEARER_TOKENS", "A2A_BEARER_TOKENS"),
        ("control-plane", "PUBLIC_URL", "PUBLIC_URL"),
        ("control-plane", "DATABASE_URL", "DATABASE_URL"),
        ("all", "A2A_BEARER_TOKENS", "A2A_BEARER_TOKENS"),
        ("all", "GITHUB_TOKEN", "GITHUB_TOKEN"),
        ("worker", "GITHUB_TOKEN", "GITHUB_TOKEN"),
        ("worker", "MODEL", "MODEL"),
        ("worker", "MODEL_API_KEY", "MODEL_API_KEY"),
    ] {
        let mut env = role_env(role, "postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.retain(|(k, _)| k != remove);
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(30)).await;
        assert_eq!(
            status.code(),
            Some(78),
            "{role} without {remove}\n{}",
            p.logs()
        );
        let err = failure(&p)["error"].as_str().unwrap().to_owned();
        assert!(
            err.contains(reported),
            "{role}: {reported} missing from:\n{err}"
        );
        assert!(!err.contains("connecting to Postgres"), "{role}: {err}");
    }
}

/// Postgres unreachable at boot: a clear error, exit code 69 (`EX_UNAVAILABLE`, so
/// a supervisor retries later), no panic, no password in the output, and no
/// waiting around.
#[tokio::test]
async fn boot_fails_fast_when_postgres_is_unreachable() {
    let tmp = tempfile::tempdir().unwrap();
    let env = valid_env(
        "postgres://adam:s3cr3tpassw0rd@127.0.0.1:1/adam",
        tmp.path(),
    );
    let started = Instant::now();
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(45)).await;
    assert_eq!(
        status.code(),
        Some(69),
        "an unreachable dependency, not a signal, a panic or a generic failure:\n{}",
        p.logs()
    );
    let fields = failure(&p);
    assert_eq!(fields["code"], 69);
    let (out, err) = (p.stdout(), p.stderr());
    let chain = fields["error"].as_str().unwrap();
    assert!(chain.starts_with("connecting to Postgres: "), "{chain}");
    assert!(
        !out.contains("panicked") && !err.contains("panicked"),
        "{out}"
    );
    for text in [&out, &err] {
        assert!(!text.contains("s3cr3tpassw0rd"), "password leaked:\n{text}");
        assert!(!text.contains(GITHUB_TOKEN), "token leaked:\n{text}");
    }
    assert!(
        out.contains("starting adam-agent") && !out.contains("listening"),
        "it starts, logs its configuration, never serves:\n{out}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(45),
        "failed within the bound"
    );
}

/// ADR 0038: `OPENCODE_MODEL`, `OPENCODE_COMMAND` and `OPENCODE_BINARY` are ignored, not refused, and
/// each one that is set is said once at startup, by name and never by value. (The Postgres address is
/// unreachable: the warnings come before anything connects.)
#[tokio::test]
async fn a_removed_variable_is_logged_once_at_startup() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://adam:p@127.0.0.1:1/adam", tmp.path());
    env.extend([
        ("OPENCODE_MODEL".to_owned(), "VALUE-NOT-LOGGED-1".to_owned()),
        (
            "OPENCODE_COMMAND".to_owned(),
            "VALUE-NOT-LOGGED-2 acp".to_owned(),
        ),
        (
            "OPENCODE_BINARY".to_owned(),
            "/VALUE-NOT-LOGGED-3".to_owned(),
        ),
    ]);
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(45)).await;
    assert_eq!(
        status.code(),
        Some(69),
        "the removed variables are no configuration error; only Postgres is unreachable:\n{}",
        p.logs()
    );
    let out = p.stdout();
    for name in ["OPENCODE_MODEL", "OPENCODE_COMMAND", "OPENCODE_BINARY"] {
        let warned: Vec<Value> = out
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|log| {
                log["fields"]["message"] == "a variable is set and ignored"
                    && log["fields"]["variable"] == name
            })
            .collect();
        assert_eq!(warned.len(), 1, "{name}: one line:\n{out}");
        assert_eq!(warned[0]["level"], "WARN", "{name}");
        assert_eq!(warned[0]["fields"]["variable"], name);
    }
    assert!(
        !out.contains("VALUE-NOT-LOGGED"),
        "no value is logged:\n{out}"
    );
    assert!(!p.stderr().contains("VALUE-NOT-LOGGED"), "{}", p.stderr());
}

// ------------------------------------------------------------ with a database

/// The params of the `child-sessions/v1` entry of a served card, if it lists one.
fn child_sessions_entry(card: &Value) -> Option<Value> {
    card["capabilities"]["extensions"]
        .as_array()?
        .iter()
        .find(|e| e["uri"] == adam_a2a::CHILD_SESSIONS_EXTENSION)
        .map(|e| e["params"].clone())
}

/// What the card lists for the coder's two helpers, from their files' descriptions.
fn helpers_entry(max_open: u32) -> Value {
    let described = |name: &str| {
        let file = plain_agent_dir().join(format!("agent/subagents/{name}.md"));
        let text = std::fs::read_to_string(&file).unwrap();
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("description:"))
            .unwrap();
        // The files quote the description.
        serde_json::from_str::<String>(line.trim()).unwrap()
    };
    json!({
        "agents": [
            {"name": "explorer", "description": described("explorer")},
            {"name": "reviewer", "description": described("reviewer")},
        ],
        "maxOpen": max_open,
    })
}

/// `entry` without each helper's `config`, which is the helper's own limits rather than the
/// deployment's `maxOpen` this file is about (`crates/adam-a2a-runtime` makes it, ANR-227).
fn without_configs(entry: &Value) -> Value {
    let mut entry = entry.clone();
    if let Some(agents) = entry["agents"].as_array_mut() {
        for agent in agents {
            if let Some(object) = agent.as_object_mut() {
                object.remove("config");
            }
        }
    }
    entry
}

/// Each helper of `entry` says which options it takes and their bounds (the contract's
/// `agents[].config`), so a client can draw a form from it.
fn assert_helpers_say_their_options(entry: &Value) {
    for agent in entry["agents"].as_array().expect("the helpers") {
        let config = &agent["config"];
        assert!(
            config.is_object(),
            "{} takes no config: {agent}",
            agent["name"]
        );
        assert!(
            config["maxTurns"]["min"].is_u64() && config["maxRounds"]["min"].is_u64(),
            "{}: {config}",
            agent["name"]
        );
    }
}

/// `SESSION_MAX_OPEN` is the card's `maxOpen`, on the roles that serve the card.
#[tokio::test]
async fn session_max_open_is_what_the_card_offers() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    for role in ["all", "control-plane"] {
        let mut env = role_env(role, &db.url(), tmp.path());
        env.push(("SESSION_MAX_OPEN".to_owned(), "8".to_owned()));
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
        let entry = child_sessions_entry(&common::json_of(&card));
        assert_eq!(
            entry.as_ref().map(without_configs),
            Some(helpers_entry(8)),
            "{role}: {card}"
        );
        assert_helpers_say_their_options(&entry.expect("the entry"));
        p.sigterm().await;
        let status = p.exit_within(Duration::from_secs(15)).await;
        assert_eq!(status.code(), Some(0), "{role}: {}", p.logs());
    }
    db.finish().await;
}

/// The process serves the card (URL from `PUBLIC_URL`) and `/healthz`, refuses
/// unauthenticated calls, and stops on SIGTERM with exit code 0.
#[tokio::test]
async fn serves_card_and_healthz_then_stops_cleanly_on_sigterm() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut p = Proc::spawn(&valid_env(&db.url(), tmp.path()));
    let addr = p.ready().await;
    p.notifying().await;

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    assert!(card.contains(PUBLIC_URL), "{card}");
    assert_eq!(common::json_of(&card)["name"], "Adam", "{card}");
    // The helpers of the root (`explorer`, `reviewer`) are offered to a person as sessions, with the
    // deployment's default `maxOpen`.
    let entry = child_sessions_entry(&common::json_of(&card));
    assert_eq!(
        entry.as_ref().map(without_configs),
        Some(helpers_entry(16)),
        "{card}"
    );
    assert_helpers_say_their_options(&entry.expect("the entry"));
    let (status, _) = common::raw(addr, "POST", "/", None).await;
    assert_eq!(status, 401, "an unauthenticated call is refused");
    assert!(
        p.stdout().contains("listening"),
        "the bound address is logged:\n{}",
        p.stdout()
    );

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    let out = p.stdout();
    assert!(
        out.contains("shutdown requested") && out.contains("stopped"),
        "{out}"
    );
    assert!(!p.stderr().contains("panicked"), "{}", p.logs());
    db.finish().await;
}

/// Answers every `POST /responses` with a text, and keeps the requests it got.
struct Recording {
    seen: Arc<Cell<Vec<Value>>>,
}

impl Respond for Recording {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.seen.with(|v| v.push(body));
        model_response(request, &text_reply("Hello."))
    }
}

/// `MAX_PARALLEL_TOOL_CALLS` reaches the coder's agent: at 1 the model is told nothing about
/// `after_previous` (no property in a schema, no sentence in the instructions), and at 2 every
/// schema has the property and the system prompt has the sentence.
#[tokio::test]
async fn max_parallel_tool_calls_reaches_the_coders_agent() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    for (value, told) in [("1", false), ("2", true)] {
        let tmp = tempfile::tempdir().unwrap();
        let model = MockServer::start().await;
        let seen = Arc::new(Cell::new(Vec::new()));
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(Recording { seen: seen.clone() })
            .mount(&model)
            .await;
        let mut env = valid_env(&db.url(), tmp.path());
        env.retain(|(k, _)| k != "MODEL_BASE_URL");
        env.push(("MODEL_BASE_URL".to_owned(), model.uri()));
        env.push(("MAX_PARALLEL_TOOL_CALLS".to_owned(), value.to_owned()));
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        let client = common::a2a_client(addr, A2A_TOKEN).await;
        let mut stream = client
            .send_streaming_message(&SendMessageRequest {
                message: Message::new(Role::User, vec![Part::text("hi")]),
                configuration: None,
                metadata: None,
                tenant: None,
            })
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let state = match tokio::time::timeout_at(deadline, stream.next()).await {
                Ok(Some(Ok(StreamResponse::Task(task)))) => task.status.state,
                Ok(Some(Ok(StreamResponse::StatusUpdate(u)))) => u.status.state,
                Ok(Some(Ok(_))) => continue,
                other => panic!(
                    "the stream ended before the task did: {other:?}\n{}",
                    p.logs()
                ),
            };
            if state.is_terminal() {
                assert_eq!(state, TaskState::Completed, "{}", p.logs());
                break;
            }
        }
        {
            let seen = seen.get();
            let request = &seen[0];
            let tools = request["tools"].as_array().unwrap();
            assert!(!tools.is_empty());
            for tool in tools {
                assert_eq!(
                    tool["parameters"]["properties"]
                        .get(adam_llm_agent::AFTER_PREVIOUS)
                        .is_some(),
                    told,
                    "{value}: {tool}"
                );
            }
            let system = request["instructions"].as_str().unwrap();
            assert_eq!(
                system.contains(adam_llm_agent::AFTER_PREVIOUS_INSTRUCTION),
                told,
                "{value}"
            );
        }
        p.sigterm().await;
        let status = p.exit_within(Duration::from_secs(15)).await;
        assert_eq!(status.code(), Some(0), "{}", p.logs());
    }
    db.finish().await;
}

/// The stack, in bytes, a worker thread of the coder is given in the test below: 1.625 MiB, under
/// the 2 MiB default. In a **debug** build every `await` of an `async fn` has a slot of the callee's
/// whole future in the caller's frame, and a run's callers nest (the step, the turn, the journaled
/// call, the model's client): a round needed 1.8 to 1.9 MiB before it had made its first model call
/// (measured 2026-12-03 with `RUST_MIN_STACK`), and the CI job that runs the real GitHub MCP server,
/// whose round is longer, aborted with `has overflowed its stack`. The turn's and the step's work
/// after the call are their own functions and the long futures are boxed, which takes about 400 KiB
/// off the chain (1.4 to 1.5 MiB). The budget is that, with 128 KiB to spare.
const WORKER_STACK_BUDGET: usize = 1664 * 1024;

/// A round that calls the tool of an MCP server twice, then answers, runs on worker threads of
/// [`WORKER_STACK_BUDGET`] bytes of stack and completes: the call chain of a run does not outgrow
/// it. The server is the testkit's `echo`; the real GitHub MCP server needs a binary this test
/// does not have ([`the_embedded_agent_connects_the_real_github_mcp_server`]).
#[tokio::test]
async fn a_round_that_calls_an_mcp_tool_fits_a_small_worker_stack() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let server = adam_mcp_testkit::TestHttpServer::start(Some("mcp-secret-token")).await;
    let agent = folder();
    write_mcp_json(&agent, &server.url());
    let model = MockServer::start().await;
    let asked = Arc::new(Cell::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Script {
            replies: vec![
                tool_reply("e1", "test__echo", json!({"text": "one"})),
                tool_reply("e2", "test__echo", json!({"text": "two"})),
                text_reply("Echoed twice."),
            ],
            asked,
        })
        .mount(&model)
        .await;
    let mut env = valid_env(&db.url(), tmp.path());
    env.retain(|(k, _)| k != "MODEL_BASE_URL" && k != "ADAM_AGENT_DIR");
    env.extend([
        (
            "ADAM_AGENT_DIR".to_owned(),
            agent.path().to_string_lossy().into_owned(),
        ),
        ("MODEL_BASE_URL".to_owned(), model.uri()),
        ("TEST_MCP_TOKEN".to_owned(), "mcp-secret-token".to_owned()),
        // Rust's std reads it for the threads it spawns, tokio's workers among them.
        ("RUST_MIN_STACK".to_owned(), WORKER_STACK_BUDGET.to_string()),
    ]);
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(Role::User, vec![Part::text("Echo twice.")]),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let state = match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(StreamResponse::Task(task)))) => task.status.state,
            Ok(Some(Ok(StreamResponse::StatusUpdate(u)))) => u.status.state,
            Ok(Some(Ok(_))) => continue,
            other => panic!(
                "the stream ended before the task did: {other:?}\n{}",
                p.logs()
            ),
        };
        if state.is_terminal() {
            assert_eq!(state, TaskState::Completed, "{}", p.logs());
            break;
        }
    }
    assert!(
        !p.logs().contains("overflowed its stack"),
        "a worker overflowed its stack:\n{}",
        p.logs()
    );
    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    db.finish().await;
}

/// A person's round of the coder's `explorer`, started on a control plane and worked by a worker in
/// another process: the front registers only the helpers' starters, the worker has the model. The
/// round has no workspace (slice 7 of ADR 0045 binds it to the parent's), so the model answers in
/// text.
#[tokio::test]
async fn a_persons_explorer_round_started_on_a_control_plane_completes_on_the_worker() {
    use a2a::{GetTaskRequest, SendMessageResponse};
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let model = MockServer::start().await;
    let seen = Arc::new(Cell::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Recording { seen: seen.clone() })
        .mount(&model)
        .await;

    let mut front = Proc::spawn(&role_env(
        "control-plane",
        &db.url(),
        &tmp.path().join("front"),
    ));
    let addr = front.ready().await;
    front.notifying().await;
    let mut worker_env = role_env("worker", &db.url(), &tmp.path().join("worker"));
    worker_env.retain(|(k, _)| k != "MODEL_BASE_URL");
    worker_env.push(("MODEL_BASE_URL".to_owned(), model.uri()));
    let mut worker = Proc::spawn(&worker_env);
    worker.ready().await;
    worker.notifying().await;

    let uri = adam_a2a::CHILD_SESSIONS_EXTENSION;
    let client = common::a2a_client_activating(addr, A2A_TOKEN, uri).await;
    let mut message = Message::new(Role::User, vec![Part::text("where is the config read?")]);
    message.context_id = Some("ctx-1".to_owned());
    message.metadata = Some(std::collections::HashMap::from([(
        uri.to_owned(),
        json!({"start": {"agent": "explorer", "description": "Find it", "keepOpen": false}}),
    )]));
    let sent = client
        .send_message(&SendMessageRequest {
            message,
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap_or_else(|e| panic!("the start is served: {e}\n{}", front.logs()));
    let SendMessageResponse::Task(round) = sent else {
        panic!("a task was expected")
    };
    assert!(
        round.context_id.starts_with("ctx-1/s/"),
        "{}",
        round.context_id
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let done = loop {
        let task = client
            .get_task(&GetTaskRequest {
                id: round.id.clone(),
                history_length: None,
                tenant: None,
            })
            .await
            .unwrap();
        if task.status.state == TaskState::Completed {
            break task;
        }
        assert!(
            Instant::now() < deadline,
            "the round did not complete: {task:?}\n{}\n{}",
            front.logs(),
            worker.logs()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(
        done.metadata
            .as_ref()
            .and_then(|m| m.get(uri))
            .map(|o| o["state"].clone()),
        Some(json!("closed")),
        "a round that was not kept open closes its session"
    );
    let first = seen.with(|state| state[0].clone());
    assert!(
        first.to_string().contains("where is the config read?"),
        "{first}"
    );
    let system = first["instructions"].as_str().unwrap();
    assert!(
        system.contains("explor"),
        "the helper's own instructions: {system}"
    );

    worker.sigterm().await;
    front.sigterm().await;
    assert_eq!(
        worker.exit_within(Duration::from_secs(15)).await.code(),
        Some(0)
    );
    assert_eq!(
        front.exit_within(Duration::from_secs(15)).await.code(),
        Some(0)
    );
    db.finish().await;
}

/// A worker serves no A2A: its listener answers `/healthz` (so probes work) and nothing else, it
/// starts without `A2A_BEARER_TOKENS` and `PUBLIC_URL`, it creates its workspace root, and it
/// stops on SIGTERM with exit code 0.
#[tokio::test]
async fn a_worker_serves_only_healthz_needs_no_front_variables_and_stops_on_sigterm() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("work");
    let mut p = Proc::spawn(&role_env("worker", &db.url(), &workspace));
    let addr = p.ready().await;

    for (method, path) in [
        ("GET", "/.well-known/agent-card.json"),
        ("POST", "/"),
        ("GET", "/"),
    ] {
        let (status, body) = common::raw(addr, method, path, None).await;
        assert_eq!(status, 404, "a worker has no A2A: {method} {path}: {body}");
    }
    assert!(workspace.is_dir(), "a worker creates its workspace root");
    let out = p.stdout();
    assert!(
        out.contains("\"role\":\"worker\"") || out.contains("role=worker"),
        "the role is logged:\n{out}"
    );

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    let out = p.stdout();
    assert!(
        out.contains("shutdown requested") && out.contains("stopped"),
        "{out}"
    );
    assert!(!p.stderr().contains("panicked"), "{}", p.logs());
    db.finish().await;
}

/// The `affinity` placement makes the worker keep its files in `WORKSPACE_ROOT/<WORKER_ID>`,
/// and it logs the placement and the worker id it runs with.
#[tokio::test]
async fn an_affinity_worker_works_in_a_folder_named_after_its_id() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("work");
    let mut env = role_env("worker", &db.url(), &workspace);
    env.push(("WORKSPACE_PLACEMENT".into(), "affinity".into()));
    env.push(("WORKER_ID".into(), "coder-7".into()));
    let mut p = Proc::spawn(&env);
    let _addr = p.ready().await;

    assert!(
        workspace.join("coder-7").is_dir(),
        "the worker's own folder"
    );
    let out = p.stdout();
    assert!(out.contains("affinity") && out.contains("coder-7"), "{out}");

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    db.finish().await;
}

// ------------------------------------------------------------------- agent folders

/// `ADAM_AGENT_DIR` names a folder that must exist: a missing one is a configuration error (exit
/// 78) that names the variable, and nothing is started (no database is needed to see it).
#[tokio::test]
async fn a_missing_agent_folder_is_a_configuration_error_naming_the_variable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.push(("ADAM_AGENT_DIR".into(), "/nonexistent/agent".into()));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(err.contains("ADAM_AGENT_DIR"), "{err}");
    assert!(err.contains("/nonexistent/agent"), "{err}");
    assert!(!err.contains("connecting to Postgres"), "{err}");
}

/// A folder with mistakes in its files stops every role before anything connects, with exit 78
/// and every finding as `path:line: error: ...` in the one failure line, so one round trip fixes
/// them all.
#[tokio::test]
async fn a_folder_with_errors_exits_78_with_every_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    let agent = folder();
    // Two subagents whose frontmatter is not YAML: both are found in one load.
    std::fs::create_dir_all(agent.path().join("agent/subagents")).unwrap();
    for name in ["broken", "worse"] {
        std::fs::write(
            agent.path().join(format!("agent/subagents/{name}.md")),
            "---\n: : [\n---\nSub.\n",
        )
        .unwrap();
    }
    for role in ["all", "control-plane", "worker"] {
        let mut env = role_env(role, "postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.push((
            "ADAM_AGENT_DIR".into(),
            agent.path().to_string_lossy().into_owned(),
        ));
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(30)).await;
        assert_eq!(status.code(), Some(78), "{role}: {}", p.logs());
        let fields = failure(&p);
        assert_eq!(fields["code"], 78);
        let err = fields["error"].as_str().unwrap().to_owned();
        assert!(err.contains("reading the agent files"), "{role}: {err}");
        for file in ["broken", "worse"] {
            let at = format!("agent/subagents/{file}.md:");
            assert!(err.contains(&at), "{role}: {at} missing from {err}");
        }
        assert!(err.contains(": error: "), "{role}: {err}");
        assert!(
            !err.contains("connecting to Postgres"),
            "files are read before anything connects: {err}"
        );
    }
}

/// A folder of another agent is refused naming `name`: the runs of the coder are stored under it.
#[tokio::test]
async fn a_folder_for_another_agent_exits_78_naming_the_field() {
    let tmp = tempfile::tempdir().unwrap();
    let agent = folder();
    edit_instructions(&agent, |text| {
        text.replacen("name: coder", "name: other", 1)
    });
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        agent.path().to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(
        err.contains("name: coder") && err.contains("`other`"),
        "{err}"
    );
}

/// The control plane serves the card of the folder (no model variables needed), and logs which
/// files it runs: the source, the path, the digest and the agent, then a warning for what the
/// loader found that does not stop it.
#[tokio::test]
async fn a_control_plane_serves_the_card_of_its_agent_folder() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let agent = folder();
    edit_instructions(&agent, |text| {
        text.replacen("  name: Adam", "  name: Cody", 1).replacen(
            "limits:",
            "favourite_colour: green\nlimits:",
            1,
        )
    });
    let mut env = role_env("control-plane", &db.url(), tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        agent.path().to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(common::json_of(&card)["name"], "Cody", "{card}");
    assert!(card.contains(PUBLIC_URL), "{card}");
    let entry = child_sessions_entry(&common::json_of(&card));
    assert_eq!(
        entry.as_ref().map(without_configs),
        Some(helpers_entry(16)),
        "a control plane lists the sessions too: {card}"
    );
    assert_helpers_say_their_options(&entry.expect("the entry"));

    let line = p
        .stdout()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["fields"]["message"] == "agent files")
        .unwrap_or_else(|| panic!("no `agent files` line:\n{}", p.logs()));
    let fields = &line["fields"];
    assert_eq!(fields["source"], "folder", "{line}");
    assert_eq!(fields["agent"], "coder", "{line}");
    assert_eq!(fields["warnings"], 1, "{line}");
    assert!(
        fields["path"]
            .as_str()
            .unwrap()
            .contains(agent.path().to_str().unwrap()),
        "{line}"
    );
    assert!(
        fields["digest"].as_str().unwrap().starts_with("sha256:"),
        "{line}"
    );
    let out = p.stdout();
    assert!(
        out.contains("instructions.md") && out.contains("favourite_colour"),
        "the warning is logged as path and message:\n{out}"
    );

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    db.finish().await;
}

/// Without `ADAM_AGENT_DIR` the embedded copy is used, and says so.
#[tokio::test]
async fn without_an_agent_folder_the_embedded_copy_is_served_and_logged() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut env = role_env("control-plane", &db.url(), tmp.path());
    env.retain(|(k, _)| k != "ADAM_AGENT_DIR");
    let mut p = Proc::spawn(&env);
    p.ready().await;
    let line = p
        .stdout()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["fields"]["message"] == "agent files")
        .unwrap_or_else(|| panic!("no `agent files` line:\n{}", p.logs()));
    assert_eq!(line["fields"]["source"], "embedded", "{line}");
    assert_eq!(line["fields"]["warnings"], 0, "{line}");
    p.sigterm().await;
    p.exit_within(Duration::from_secs(15)).await;
    db.finish().await;
}

/// A worker whose folder disagrees with the code (here: no `max_check_cycles` var, which the
/// process supplies) fails at startup, naming the var, with exit 78: not in the middle of a run.
#[tokio::test]
async fn a_worker_whose_folder_cannot_be_assembled_exits_78_naming_the_problem() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let agent = folder();
    edit_instructions(&agent, |text| {
        text.replacen("  max_check_cycles: 3\n", "", 1)
            .replace("{{max_check_cycles}}", "three")
    });
    let mut env = role_env("worker", &db.url(), tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        agent.path().to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(err.contains("assembling the coder agent"), "{err}");
    assert!(err.contains("max_check_cycles"), "{err}");
    db.finish().await;
}

/// `ADAM_REFERENCES_FILE` is the deployment's file: one that is not a file of references, or one
/// that names an address the workspaces' policy refuses (a host nobody allowed), stops a worker at
/// startup with exit 78 naming the variable or the reference, and not at the first read of a run.
#[tokio::test]
async fn a_references_file_a_worker_cannot_use_exits_78_naming_it() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let cases: [(&str, &str, &[&str]); 2] = [
        ("[]", "is not usable", &["ADAM_REFERENCES_FILE"]),
        (
            r#"{"references": [{"name": "elsewhere", "url": "https://evil.example/acme/x", "description": "a host nobody allowed"}]}"#,
            "cannot be read by this deployment",
            &["`elsewhere`"],
        ),
    ];
    for (text, wants, names) in cases {
        let file = tmp.path().join("references.json");
        std::fs::write(&file, text).unwrap();
        let mut env = role_env("worker", &db.url(), tmp.path());
        env.push((
            "ADAM_REFERENCES_FILE".into(),
            file.to_string_lossy().into_owned(),
        ));
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(60)).await;
        assert_eq!(status.code(), Some(78), "{text}: {}", p.logs());
        let err = failure(&p)["error"].as_str().unwrap().to_owned();
        assert!(err.contains(wants), "{wants:?} missing from:\n{err}");
        for name in names {
            assert!(err.contains(name), "{name} missing from:\n{err}");
        }
    }
    db.finish().await;
}

/// `mcp.json` in the folder: a worker connects the servers it names at startup (with the token
/// from the environment in the header), serves, and stops on SIGTERM with exit code 0. A control
/// plane steps no run, so it connects none of them (the server it names is down and it starts).
#[tokio::test]
async fn a_worker_connects_the_mcp_servers_of_its_folder_and_a_control_plane_does_not() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let server = adam_mcp_testkit::TestHttpServer::start(Some("mcp-secret-token")).await;
    let agent = folder();
    write_mcp_json(&agent, &server.url());

    let mut env = role_env("worker", &db.url(), tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        agent.path().to_string_lossy().into_owned(),
    ));
    env.push(("TEST_MCP_TOKEN".into(), "mcp-secret-token".into()));
    let mut p = Proc::spawn(&env);
    p.ready().await;
    assert!(
        server.initializations() >= 1,
        "the worker connected the server before it served:\n{}",
        p.logs()
    );
    assert!(
        server
            .authorizations()
            .iter()
            .all(|a| a == "Bearer mcp-secret-token"),
        "{:?}",
        server.authorizations()
    );
    assert!(
        !p.logs().contains("mcp-secret-token"),
        "the token is not logged:\n{}",
        p.logs()
    );
    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());

    // The same folder, the server down, a control plane: it needs no tools, so it starts.
    let down = folder();
    write_mcp_json(&down, "http://127.0.0.1:1/mcp");
    let mut env = role_env("control-plane", &db.url(), tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        down.path().to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    p.ready().await;
    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    db.finish().await;
}

/// What a worker cannot connect stops it at startup, with the exit code of the cause: a server
/// that is down is 69 (a supervisor retries), a local process the deployment does not allow, a
/// variable nobody set and a `${VAR}` in a URL are 78 (the files and the deployment disagree). The
/// failure line names the file and which variables decide, and never the value of a variable.
#[tokio::test]
async fn an_mcp_server_that_cannot_be_connected_stops_the_worker_with_the_code_of_the_cause() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let cases: [(&str, &str, u8, &str); 4] = [
        (
            r#"{"mcpServers": {"down": {"type": "http", "url": "http://127.0.0.1:1/mcp"}}}"#,
            "",
            69,
            "down",
        ),
        (
            r#"{"mcpServers": {"local": {"command": "adam-mcp-test-server"}}}"#,
            "",
            78,
            "MCP_ALLOW_STDIO",
        ),
        (
            r#"{"mcpServers": {"x": {"type": "http", "url": "http://127.0.0.1:1/mcp",
                "headers": {"Authorization": "Bearer ${TEST_MCP_TOKEN_NOBODY_SET}"}}}}"#,
            "",
            78,
            "TEST_MCP_TOKEN_NOBODY_SET",
        ),
        (
            r#"{"mcpServers": {"x": {"type": "http", "url": "${TEST_MCP_URL}"}}}"#,
            "http://127.0.0.1:1/mcp",
            78,
            "TEST_MCP_URL",
        ),
    ];
    for (mcp_json, url, code, wants) in cases {
        let agent = folder();
        std::fs::write(agent.path().join("agent/mcp.json"), mcp_json).unwrap();
        let mut env = role_env("worker", &db.url(), tmp.path());
        env.push((
            "ADAM_AGENT_DIR".into(),
            agent.path().to_string_lossy().into_owned(),
        ));
        if !url.is_empty() {
            env.push(("TEST_MCP_URL".into(), url.into()));
        }
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(60)).await;
        assert_eq!(
            status.code(),
            Some(i32::from(code)),
            "{wants}: {}",
            p.logs()
        );
        let err = failure(&p)["error"].as_str().unwrap().to_owned();
        assert!(err.contains("connecting the MCP servers"), "{err}");
        assert!(err.contains(wants), "{wants} missing from:\n{err}");
        assert!(
            err.contains("mcp.json"),
            "the failure names the file:\n{err}"
        );
        assert!(
            url.is_empty() || !err.contains(url),
            "the value of a variable is not in the failure:\n{err}"
        );
    }
    db.finish().await;
}

/// The shipped agent names the GitHub MCP server's sidecar over http (127.0.0.1:8082) and the
/// deployment binds that server to the coder's credentials at `GITHUB_MCP_URL`, so a worker on the
/// embedded copy stops at startup unless the sidecar is there: 69 when nothing answers (a supervisor
/// retries: the pod's sidecar may be starting), and 78 when `GITHUB_MCP_URL` names another origin
/// than the file does (the files and the deployment disagree: a bearer the deployment gave for one
/// place is never sent to another). Never in the middle of a run, and never with a credential in the
/// message. The local-process flag has nothing to do with it any more.
#[tokio::test]
async fn the_embedded_agent_needs_the_github_server_at_github_mcp_url() {
    let tmp = tempfile::tempdir().unwrap();
    // Failing before anything connects: Postgres need not exist.
    let mut env = role_env("worker", "postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.retain(|(k, _)| k != "ADAM_AGENT_DIR");

    // Another origin than the file's: refused at once, naming the server and the variable.
    let mut other = env.clone();
    other.push(("GITHUB_MCP_URL".into(), "http://127.0.0.1:9".into()));
    let mut p = Proc::spawn(&other);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(err.contains("connecting the MCP servers"), "{err}");
    assert!(err.contains("github"), "the server is named:\n{err}");
    assert!(
        err.contains("GITHUB_MCP_URL"),
        "the variable is named:\n{err}"
    );
    assert!(!err.contains(GITHUB_TOKEN), "{err}");

    // The file's own origin, with nothing listening on it: the sidecar may be up later.
    if std::net::TcpStream::connect("127.0.0.1:8082").is_ok() {
        eprintln!("not asserting 69: something listens on 127.0.0.1:8082 here");
        return;
    }
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(69), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(err.contains("github"), "{err}");
    assert!(!err.contains(GITHUB_TOKEN), "{err}");
}

/// A free local port (bound and released: another process could take it, which a test of one
/// machine accepts).
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running `github-mcp-server http`, killed when dropped.
struct GitHubMcpSidecar {
    _child: Child,
}

impl GitHubMcpSidecar {
    /// Start `binary` as the chart's sidecar does (`--read-only`, the four toolsets, loopback), on
    /// `port`, with `github` as the GitHub host. It gets **no** credential and no environment: the
    /// token of each request is all it ever has.
    async fn start(binary: &Path, port: u16, github: &str) -> Self {
        let child = Command::new(binary)
            .args([
                "http",
                "--read-only",
                "--toolsets",
                "context,repos,issues,pull_requests",
            ])
            .args(["--listen-host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--gh-host", github])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("github-mcp-server starts");
        let deadline = Instant::now() + Duration::from_secs(20);
        while tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            assert!(
                Instant::now() < deadline,
                "github-mcp-server http does not listen on {port}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Self { _child: child }
    }
}

/// How the coder authenticates in the test of the real GitHub MCP server.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Auth {
    Token,
    Pinned,
    Owners,
}

/// The installation tokens the mock GitHub gives in the owners mode, by installation.
const ACME_TOKEN: &str = "ghs_binaryAcmeInstallationToken0123456789";
const OTHER_TOKEN: &str = "ghs_binaryOtherInstallationToken012345678";

/// The shipped agent against the **real** `github-mcp-server` in `http` mode, the way the chart runs
/// it (`ADAM_TEST_GITHUB_MCP_SERVER` = the path of that binary, for example copied out of the image
/// with `docker cp`; skipped without it, and without Postgres): the server is a sidecar with no
/// credential, the worker on the shipped `mcp.json` (its URL moved to a free port: the only change)
/// lists its tools at startup and the model is offered the twelve read tools and no write tool.
///
/// * **F10 of ADR 0017**: after startup, before any run, the mock GitHub has received **zero**
///   requests. The listing carries the placeholder bearer and the server does not call GitHub for it.
/// * A call reaches GitHub (a mock, the server's `--gh-host`) carrying **the coder's credentials of
///   that call**: the personal access token; the pinned installation's token the coder minted (once:
///   the second call is the cached token); or, for an App that finds the installation of each owner,
///   the token of the installation of the owner the call is about. Never the placeholder.
/// * With owners, `list_branches` for `acme` and for `other` are two lookups, two mints and two
///   calls, each with its own token; an account the App is not installed on is an error result that
///   names the App and the owner, one that is not on `GITHUB_APP_OWNERS` an error result that names
///   the variable, and a search that names no account is an error result too, and **none of
///   these three reaches the server or GitHub**, and no installation is looked up for the account
///   that is not on the list.
/// * No credential is in the logs.
///
/// Three modes, in one test because they share the binary: a token, a GitHub App pinned to its
/// installation (`GITHUB_APP_INSTALLATION_ID`), and an App with `GITHUB_APP_OWNERS`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_embedded_agent_connects_the_real_github_mcp_server() {
    let Some(binary) = std::env::var_os("ADAM_TEST_GITHUB_MCP_SERVER")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("skipping: ADAM_TEST_GITHUB_MCP_SERVER is not the path of a github-mcp-server");
        return;
    };
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let key = Arc::new(adam_code_host_github::testing::TestAppKey::generate());
    let branches = |slug: &str, branch: &str| {
        (
            format!("/api/v3/repos/{slug}/branches"),
            json!([{"name": branch, "protected": false,
                    "commit": {"sha": "0123456789abcdef0123456789abcdef01234567",
                               "url": "https://example.invalid/c"}}]),
        )
    };

    for auth in [Auth::Token, Auth::Pinned, Auth::Owners] {
        let mode = format!("{auth:?}");
        let github = MockServer::start().await;
        // What the server asks of a classic token's scopes (`ghp_`), and what the calls reach.
        Mock::given(method("HEAD"))
            .and(path("/api/v3/"))
            .respond_with(ResponseTemplate::new(200).insert_header("X-OAuth-Scopes", "repo"))
            .mount(&github)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v3/user"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"login": "octocat", "id": 1, "type": "User"})),
            )
            .mount(&github)
            .await;
        for (api_path, body) in [
            branches("acme/widgets", "trunk-of-widgets"),
            branches("other/gadgets", "trunk-of-gadgets"),
        ] {
            Mock::given(method("GET"))
                .and(path(api_path))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&github)
                .await;
        }
        // The coder's own REST root: the trade of a JWT for an installation token, for the pin.
        let minted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/app/installations/67890/access_tokens"))
            .respond_with(MintToken {
                key: key.clone(),
                minted: minted.clone(),
            })
            .mount(&github)
            .await;
        // And, for the owners: `acme` is an organisation, `other` a person (the organisation lookup
        // says 404), `not-installed` is neither; one token for each installation.
        let installation = |id: u64, login: &str| {
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": id, "account": {"login": login}, "suspended_at": null}))
        };
        let lookups = [
            ("/orgs/acme/installation", installation(111, "acme")),
            ("/orgs/other/installation", ResponseTemplate::new(404)),
            ("/users/other/installation", installation(222, "other")),
            (
                "/orgs/not-installed/installation",
                ResponseTemplate::new(404),
            ),
            (
                "/users/not-installed/installation",
                ResponseTemplate::new(404),
            ),
        ];
        for (lookup, answer) in lookups {
            Mock::given(method("GET"))
                .and(path(lookup))
                .respond_with(answer)
                .mount(&github)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/app"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"slug": "adam-test-app", "html_url": "https://github.example/apps/adam-test-app"}),
            ))
            .mount(&github)
            .await;
        let mints = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for (id, token) in [(111, ACME_TOKEN), (222, OTHER_TOKEN)] {
            Mock::given(method("POST"))
                .and(path(format!("/app/installations/{id}/access_tokens")))
                .respond_with(MintFixed {
                    token,
                    minted: mints.clone(),
                })
                .mount(&github)
                .await;
        }

        // What the model does: two reads of the same kind in the first two modes, and in the owners
        // mode a read for each owner followed by the four calls the coder refuses.
        let replies = if auth == Auth::Owners {
            vec![
                tool_reply(
                    "g1",
                    "github__list_branches",
                    json!({"owner": "acme", "repo": "widgets"}),
                ),
                tool_reply(
                    "g2",
                    "github__list_branches",
                    json!({"owner": "other", "repo": "gadgets"}),
                ),
                tool_reply(
                    "g3",
                    "github__list_branches",
                    json!({"owner": "not-installed", "repo": "x"}),
                ),
                tool_reply(
                    "g4",
                    "github__list_branches",
                    json!({"owner": "outsider", "repo": "x"}),
                ),
                tool_reply("g5", "github__search_code", json!({"query": "fn main"})),
                text_reply("Read acme/widgets and other/gadgets."),
            ]
        } else {
            vec![
                tool_reply(
                    "g1",
                    "github__list_branches",
                    json!({"owner": "acme", "repo": "widgets"}),
                ),
                tool_reply(
                    "g2",
                    "github__list_branches",
                    json!({"owner": "acme", "repo": "widgets"}),
                ),
                text_reply("acme/widgets has trunk-of-widgets."),
            ]
        };
        let model = MockServer::start().await;
        let asked = Arc::new(Cell::new(Vec::new()));
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(Script { replies, asked })
            .mount(&model)
            .await;

        // The sidecar, with no credential, and the shipped folder with only its port changed.
        let port = free_port();
        let _sidecar = GitHubMcpSidecar::start(&binary, port, &github.uri()).await;
        let agent = common::folder();
        let file = agent.path().join("agent/mcp.json");
        let shipped = std::fs::read_to_string(&file).unwrap();
        assert!(shipped.contains("127.0.0.1:8082"), "{shipped}");
        std::fs::write(
            &file,
            shipped.replace("127.0.0.1:8082", &format!("127.0.0.1:{port}")),
        )
        .unwrap();

        let work = tmp.path().join(format!("work-{mode}"));
        let mut env = match auth {
            Auth::Token => valid_env(&db.url(), &work),
            Auth::Pinned => app_env(&db.url(), &work, &key, tmp.path()),
            Auth::Owners => owners_env(
                &db.url(),
                &work,
                &key,
                tmp.path(),
                "acme,other,not-installed",
            ),
        };
        env.retain(|(k, _)| k != "ADAM_AGENT_DIR");
        env.extend([
            (
                "ADAM_AGENT_DIR".to_owned(),
                agent.path().to_string_lossy().into_owned(),
            ),
            ("MODEL_BASE_URL".to_owned(), model.uri()),
            ("GITHUB_API_URL".to_owned(), github.uri()),
            (
                "GITHUB_MCP_URL".to_owned(),
                format!("http://127.0.0.1:{port}"),
            ),
        ]);
        let mut coder = Proc::spawn(&env);
        let addr = coder.ready().await;
        // F10: the coder connected the server and listed its tools with the placeholder bearer,
        // and GitHub was not asked a thing.
        assert!(
            coder.logs().contains("connected to the MCP server"),
            "{mode}: {}",
            coder.logs()
        );
        let at_startup = github.received_requests().await.unwrap();
        assert!(
            at_startup.is_empty(),
            "{mode}: GitHub received requests at startup: {at_startup:?}"
        );

        let client = common::a2a_client(addr, A2A_TOKEN).await;
        let mut stream = client
            .send_streaming_message(&SendMessageRequest {
                message: Message::new(Role::User, vec![Part::text("Who am I on GitHub?")]),
                configuration: None,
                metadata: None,
                tenant: None,
            })
            .await
            .unwrap();
        // The answer asks nothing, so the task completes (ADR 0034).
        let mut last = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while !matches!(
            last,
            Some(TaskState::Completed | TaskState::InputRequired | TaskState::Failed)
        ) {
            match tokio::time::timeout_at(deadline, stream.next()).await {
                Ok(Some(Ok(StreamResponse::StatusUpdate(u)))) => last = Some(u.status.state),
                Ok(Some(Ok(StreamResponse::Task(t)))) => last = Some(t.status.state),
                Ok(Some(Ok(_))) => {}
                other => panic!(
                    "{mode}: the task did not settle: {other:?}\n{}",
                    coder.logs()
                ),
            }
        }
        assert_eq!(
            last,
            Some(TaskState::Completed),
            "{mode}: an answer that asks nothing completes\n{}",
            coder.logs()
        );
        drop(stream);

        // The model was offered the twelve tools after the coder's own, and nothing that writes.
        let requests = model.received_requests().await.unwrap();
        let first: Value = serde_json::from_slice(&requests[0].body).unwrap();
        let offered: Vec<&str> = first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        let github_tools: Vec<&str> = offered
            .iter()
            .copied()
            .filter(|t| t.starts_with("github__"))
            .collect();
        assert_eq!(
            github_tools,
            [
                "github__search_repositories",
                "github__get_file_contents",
                "github__list_branches",
                "github__list_commits",
                "github__get_commit",
                "github__search_code",
                "github__list_issues",
                "github__issue_read",
                "github__search_issues",
                "github__list_pull_requests",
                "github__pull_request_read",
            ],
            "{mode}: {offered:?}"
        );
        assert_eq!(
            offered[0], "prepare_workspace",
            "the coder's own come first: {offered:?}"
        );
        // The calls, in order, and what the model was told of each.
        let last_request: Value =
            serde_json::from_slice(&requests[requests.len() - 1].body).unwrap();
        let results: Vec<String> = last_request["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["type"] == "function_call_output")
            .map(|m| m["output"].as_str().unwrap_or_default().to_owned())
            .collect();
        let seen = github.received_requests().await.unwrap();
        let bearer_of = |api_path: &str| -> Vec<String> {
            seen.iter()
                .filter(|r| r.url.path() == api_path)
                .map(|r| {
                    r.headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("none")
                        .to_owned()
                })
                .collect()
        };
        let logs = coder.logs();
        match auth {
            Auth::Token | Auth::Pinned => {
                assert_eq!(results.len(), 2, "{mode}: {results:?}");
                for result in &results {
                    assert!(result.contains("trunk-of-widgets"), "{mode}: {result}");
                }
                // The credentials the server called GitHub with are the coder's own, one per call,
                // in the mode it runs in: never the listing's placeholder.
                let want = if auth == Auth::Pinned {
                    format!("Bearer {APP_TOKEN}")
                } else {
                    format!("Bearer {GITHUB_TOKEN}")
                };
                assert_eq!(
                    bearer_of("/api/v3/repos/acme/widgets/branches"),
                    [want.clone(), want],
                    "{mode}\n{logs}"
                );
                if auth == Auth::Pinned {
                    // One mint serves both calls (the second is the cached token), by the coder and
                    // not by the server, which holds no key.
                    assert_eq!(
                        minted.load(std::sync::atomic::Ordering::SeqCst),
                        1,
                        "{mode}"
                    );
                } else {
                    assert_eq!(
                        minted.load(std::sync::atomic::Ordering::SeqCst),
                        0,
                        "{mode}: no App, no trade"
                    );
                }
                assert_eq!(mints.load(std::sync::atomic::Ordering::SeqCst), 0, "{mode}");
            }
            Auth::Owners => {
                assert_eq!(results.len(), 5, "{mode}: {results:?}");
                // Two owners, two installations, two tokens: each call has its own owner's.
                assert!(
                    results[0].contains("trunk-of-widgets"),
                    "{mode}: {}",
                    results[0]
                );
                assert!(
                    results[1].contains("trunk-of-gadgets"),
                    "{mode}: {}",
                    results[1]
                );
                assert_eq!(
                    bearer_of("/api/v3/repos/acme/widgets/branches"),
                    [format!("Bearer {ACME_TOKEN}")],
                    "{mode}\n{logs}"
                );
                assert_eq!(
                    bearer_of("/api/v3/repos/other/gadgets/branches"),
                    [format!("Bearer {OTHER_TOKEN}")],
                    "{mode}\n{logs}"
                );
                let count = |line: &str| -> usize {
                    seen.iter()
                        .filter(|r| format!("{} {}", r.method, r.url.path()) == line)
                        .count()
                };
                assert_eq!(count("GET /orgs/acme/installation"), 1, "{seen:?}");
                assert_eq!(count("GET /orgs/other/installation"), 1, "{seen:?}");
                assert_eq!(count("GET /users/other/installation"), 1, "{seen:?}");
                assert_eq!(
                    mints.load(std::sync::atomic::Ordering::SeqCst),
                    2,
                    "one mint for each installation"
                );
                assert_eq!(
                    minted.load(std::sync::atomic::Ordering::SeqCst),
                    0,
                    "there is no pin"
                );
                // An account the App is not installed on: the model is told which App and whose
                // account, and the server and GitHub's repository API never hear of it.
                assert!(
                    results[2].contains("adam-test-app") && results[2].contains("not-installed"),
                    "{mode}: {}",
                    results[2]
                );
                assert!(
                    bearer_of("/api/v3/repos/not-installed/x/branches").is_empty(),
                    "{seen:?}"
                );
                // An owner that is not on the list: the variable is named, and nothing at all was
                // looked up or signed for it.
                assert!(
                    results[3].contains("GITHUB_APP_OWNERS"),
                    "{mode}: {}",
                    results[3]
                );
                assert!(
                    seen.iter().all(|r| !r.url.path().contains("outsider")),
                    "{mode}: GitHub heard of the account that is not on the list: {seen:?}"
                );
                // A search that names no account: said why, and not sent. `get_me` is not offered
                // (an App is not a user), so nothing asks GitHub who the caller is.
                assert!(results[4].contains("one account"), "{mode}: {}", results[4]);
                assert!(bearer_of("/api/v3/user").is_empty(), "{seen:?}");
            }
        }
        assert!(
            seen.iter().all(|r| !format!("{:?}", r.headers)
                .contains(adam_coder::github_mcp::LISTING_ONLY_BEARER)),
            "{mode}: the placeholder reached GitHub: {seen:?}"
        );

        coder.sigterm().await;
        let status = coder.exit_within(Duration::from_secs(30)).await;
        assert_eq!(status.code(), Some(0), "{mode}: {}", coder.logs());
        let visible = format!("{}{}", coder.logs(), results.concat());
        for secret in [GITHUB_TOKEN, APP_TOKEN, ACME_TOKEN, OTHER_TOKEN] {
            assert!(!visible.contains(secret), "{mode}: {secret} is visible");
        }
    }
    db.finish().await;
}

/// `MCP_ALLOW_STDIO=true` is read by the worker roles (not validated by a control plane), and a
/// bad value is a configuration error naming the variable.
#[tokio::test]
async fn a_bad_mcp_flag_is_a_configuration_error_naming_the_variable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.push(("MCP_ALLOW_STDIO".into(), "maybe".into()));
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(err.contains("MCP_ALLOW_STDIO"), "{err}");
    assert!(!err.contains("connecting to Postgres"), "{err}");
}

/// A control plane serves A2A (card, `/healthz`, 401 without a token) with no model, GitHub or
/// workspace configuration, and never touches the workspace root, even when one is set: it is not
/// created, because no run is stepped here.
#[tokio::test]
async fn a_control_plane_serves_a2a_and_does_not_create_the_workspace_root() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("never-created");
    let mut env = role_env("control-plane", &db.url(), &workspace);
    env.push((
        "WORKSPACE_ROOT".to_owned(),
        workspace.to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let out = p.stdout();
    assert!(
        out.contains("\"worker\":None") || out.contains("worker: None"),
        "the control plane's configuration has no worker half:\n{out}"
    );

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    assert!(card.contains(PUBLIC_URL), "{card}");
    let (status, _) = common::raw(addr, "POST", "/", None).await;
    assert_eq!(status, 401, "an unauthenticated call is refused");
    assert!(
        !workspace.exists(),
        "a control plane must not create the workspace root"
    );

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());
    assert!(!workspace.exists(), "still not created after the stop");
    db.finish().await;
}

/// `agent/mcp.json` of `agent`: one server `test` at `url`, which takes its token from
/// `${TEST_MCP_TOKEN}`.
fn write_mcp_json(agent: &tempfile::TempDir, url: &str) {
    std::fs::write(
        agent.path().join("agent/mcp.json"),
        format!(
            r#"{{"mcpServers": {{"test": {{"type": "http", "url": "{url}",
                "headers": {{"Authorization": "Bearer ${{TEST_MCP_TOKEN}}"}},
                "tools": ["echo"]}}}}}}"#
        ),
    )
    .unwrap();
}

/// Answers `POST /responses` by *turn*: the reply is the one after as
/// many tool results as the conversation already holds. A model that is asked
/// the same question twice (a retried request, a replayed step) gets the same
/// answer, so the script cannot drift out of step with the run. A turn beyond
/// the script is a 500.
struct Script {
    replies: Vec<Value>,
    /// The turn of every request, in arrival order.
    asked: Arc<Cell<Vec<usize>>>,
}

impl Respond for Script {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let turn = body["input"].as_array().map_or(0, |m| {
            m.iter()
                .filter(|m| m["type"] == "function_call_output")
                .count()
        });
        self.asked.with(|v| v.push(turn));
        match self.replies.get(turn) {
            // The coder streams its model calls: a request that asks for a stream gets one.
            Some(reply) => model_response(request, reply),
            None => ResponseTemplate::new(500).set_body_string("script exhausted"),
        }
    }
}

/// How many turns the model has been asked about so far.
fn turns(asked: &Cell<Vec<usize>>) -> usize {
    asked.read(|state| state.iter().max().map_or(0, |t| t + 1))
}

/// The slot of `https://github.com/octo/widgets` (the repository these tests name; the private git
/// config sends it to the local remote) in the workspace of `run`: `<root>/workspaces/<run>/widgets`.
fn widgets_slot(root: &Path, run: &str) -> PathBuf {
    root.join("workspaces").join(run).join("widgets")
}

/// A bare `remote.git` seeded with `main`, and a private `$HOME` whose git config points
/// `https://github.com/octo/widgets.git` at it (so the production repository policy applies while
/// the bytes stay local). Returns `(remote, home)`.
fn seed_remote(dir: &Path) -> (PathBuf, PathBuf) {
    let remote = dir.join("remote.git");
    let seed = dir.join("seed");
    std::fs::create_dir_all(&remote).unwrap();
    std::fs::create_dir_all(&seed).unwrap();
    common::git(
        &remote,
        &["init", "--bare", "--quiet", "--initial-branch=main"],
    );
    common::git(&remote, &["config", "core.logAllRefUpdates", "always"]);
    common::git(&seed, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(seed.join("README.md"), "widgets\n").unwrap();
    common::git(&seed, &["add", "-A"]);
    common::git(&seed, &["commit", "--quiet", "-m", "seed"]);
    common::git(
        &seed,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    common::git(&seed, &["push", "--quiet", "origin", "main"]);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[url \"{}\"]\n\tinsteadOf = https://github.com/octo/widgets.git\n",
            remote.display()
        ),
    )
    .unwrap();
    (remote, home)
}

/// The replies of the happy path in `repo_url`: prepare, write the file, checks, commit and push,
/// pull request, done.
fn happy_replies(repo_url: &str) -> Vec<Value> {
    happy_replies_checking(repo_url, "test -f hello.txt && cat hello.txt")
}

/// [`happy_replies`] whose check is `check`.
fn happy_replies_checking(repo_url: &str, check: &str) -> Vec<Value> {
    vec![
        tool_reply(
            "c1",
            "prepare_workspace",
            json!({"repo_url": repo_url, "base_branch": "main"}),
        ),
        tool_reply(
            "c2",
            "write_file",
            json!({"path": "hello.txt", "content": "hello\n"}),
        ),
        tool_reply("c3", "run_checks", json!({ "command": check })),
        tool_reply(
            "c4",
            "commit_and_push",
            json!({"message": "feat: add hello.txt"}),
        ),
        tool_reply(
            "c5",
            "open_pull_request",
            json!({"title": "feat: add hello.txt", "body": "Adds hello.txt.\n\n## Verification\n- passed"}),
        ),
        text_reply("Opened the pull request."),
    ]
}

/// Mount the happy-path model on `model`: prepare, write the file, checks, commit and push, pull
/// request, done. Returns the turn of every request, in arrival order.
async fn mount_happy_model(model: &MockServer) -> Arc<Cell<Vec<usize>>> {
    mount_model_checking(model, "test -f hello.txt && cat hello.txt").await
}

/// [`mount_happy_model`] whose check is `check`.
async fn mount_model_checking(model: &MockServer, check: &str) -> Arc<Cell<Vec<usize>>> {
    let asked = Arc::new(Cell::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Script {
            replies: happy_replies_checking("https://github.com/octo/widgets", check),
            asked: asked.clone(),
        })
        .mount(model)
        .await;
    asked
}

/// SIGTERM while a check is running: the process does not abandon the step. It
/// waits for the check, commits the step (the run is not lost, not failed and
/// not repeated), and exits 0. A second process over the same database and
/// workspace finishes the run: one commit, one push, one pull request.
///
/// Also the wiring test of the whole binary: the model is a wiremock
/// `/responses`, GitHub is a wiremock reached through `GITHUB_API_URL`,
/// and the repository is `https://github.com/octo/widgets` under the
/// **production** policy (`ALLOW_LOCAL_REPOS` unset): git's `insteadOf`
/// (in a private `$HOME`) points that URL at a local bare repository.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sigterm_mid_run_commits_the_in_flight_step() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    // The remote, and the private git config that makes github.com point at it.
    let (remote, home) = seed_remote(dir);

    // The check: it reports that it started, waits for `go`, and notes that it ran.
    let (started, go, launches) = (
        dir.join("started"),
        dir.join("go"),
        dir.join("launches.log"),
    );
    let check = format!(
        "echo ran >> {launches}; : > {started}; i=0; \
         while [ ! -e {go} ]; do i=$((i+1)); [ $i -gt 1200 ] && exit 9; sleep 0.05; done; \
         test -f hello.txt && echo check-done",
        launches = launches.display(),
        started = started.display(),
        go = go.display()
    );

    // The model: prepare, write the file, checks, commit and push, PR, done.
    let model = MockServer::start().await;
    let asked = mount_model_checking(&model, &check).await;
    let github = common::mock_github().await;

    let workspace = dir.join("work");
    let env_for = || {
        let mut env = valid_env(&db.url(), &workspace);
        env.extend([
            ("MODEL_BASE_URL".to_owned(), model.uri()),
            ("GITHUB_API_URL".to_owned(), github.uri()),
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            // The operator's own global configuration (the coder ignores `$HOME/.gitconfig`).
            (
                "GIT_CONFIG_GLOBAL".to_owned(),
                home.join(".gitconfig").to_string_lossy().into_owned(),
            ),
        ]);
        env
    };

    // Process A takes the task and gets into the check.
    let mut a = Proc::spawn(&env_for());
    let addr_a = a.ready().await;
    let client = common::a2a_client(addr_a, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(
                Role::User,
                vec![Part::text(
                    "In https://github.com/octo/widgets (base main) add hello.txt containing hello",
                )],
            ),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let Some(Ok(StreamResponse::Task(task))) = stream.next().await else {
        panic!("the first event is the task\n{}", a.logs());
    };
    let run = RunId(task.id.parse().expect("task id is a run id"));
    drop(stream);
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !started.exists() {
        assert!(
            Instant::now() < deadline,
            "the check never started\n{}",
            a.logs()
        );
        assert!(a.still_running(), "{}", a.logs());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(turns(&asked), 3, "prepare, write and check turns");

    // SIGTERM now: the step is in flight, so the process must not exit yet.
    a.sigterm().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        a.still_running(),
        "the process left while the check was running\n{}",
        a.logs()
    );
    let store = db.store();
    let mid = store.load_run(run).await.unwrap().expect("the run exists");
    assert_eq!(mid.status, RunStatus::Runnable, "still mid-step");

    // The check finishes; the step commits; the process exits 0.
    std::fs::write(&go, "").unwrap();
    let status = a.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(0), "{}", a.logs());
    assert!(a.stdout().contains("shutdown requested"), "{}", a.logs());
    let after = store.load_run(run).await.unwrap().unwrap();
    assert_eq!(
        after.status,
        RunStatus::Runnable,
        "not lost, not failed: {after:?}"
    );
    assert!(
        after.version > mid.version,
        "the in-flight step was committed ({} -> {})",
        mid.version,
        after.version
    );
    // The contract release: `load_run` answers the head, and the transcript (the check's result)
    // is the body generation the head names.
    let head = store.load_head(run).await.unwrap().unwrap().state;
    let generation = head["body"]["generation"]
        .as_str()
        .expect("the head names a generation");
    let generation = uuid::Uuid::parse_str(generation).expect("a uuid");
    let rows = store.body_list(run, generation).await.unwrap();
    assert!(
        rows.iter()
            .any(|row| row.message.to_string().contains("check-done")),
        "the check's result is in the run's transcript: {rows:?}"
    );
    assert_eq!(turns(&asked), 3, "no new turn after SIGTERM");
    assert!(
        github.received_requests().await.unwrap().is_empty(),
        "nothing reached GitHub yet"
    );
    let worktree = widgets_slot(&workspace, &run.to_string());
    assert_eq!(
        std::fs::read_to_string(worktree.join("hello.txt")).unwrap(),
        "hello\n"
    );

    // Process B, same database and workspace, finishes the run.
    let mut b = Proc::spawn(&env_for());
    let deadline = Instant::now() + Duration::from_secs(90);
    let done = loop {
        let rec = store.load_run(run).await.unwrap().unwrap();
        if rec.status.is_terminal() {
            break rec;
        }
        assert!(
            Instant::now() < deadline,
            "the run did not finish\n{}",
            b.logs()
        );
        assert!(b.still_running(), "{}", b.logs());
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(done.status, RunStatus::Done, "{done:?}\n{}", b.logs());
    b.sigterm().await;
    let status = b.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(0), "{}", b.logs());

    assert_eq!(
        std::fs::read_to_string(&launches).unwrap().lines().count(),
        1,
        "the check ran once, not again"
    );
    assert_eq!(
        turns(&asked),
        6,
        "the model was asked six turns in all: {:?}",
        asked.get()
    );
    let branches: Vec<String> = common::git(
        &remote,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/agent",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(
        common::git(&remote, &["show", &format!("{}:hello.txt", branches[0])]),
        "hello"
    );
    assert_eq!(
        common::git(
            &remote,
            &["rev-list", "--count", &format!("main..{}", branches[0])]
        ),
        "1"
    );
    let ref_log = remote.join("logs/refs/heads").join(&branches[0]);
    assert_eq!(
        std::fs::read_to_string(ref_log).unwrap().lines().count(),
        1,
        "the branch was pushed once"
    );
    let pulls: Vec<Value> = github
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "POST")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let tool_results: Vec<Value> = model
        .received_requests()
        .await
        .unwrap()
        .last()
        .and_then(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .and_then(|b| b["input"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m["type"] == "function_call_output")
        .collect();
    assert_eq!(
        pulls.len(),
        1,
        "exactly one pull request: {pulls:?}; the model was asked (turn per request): {:?}; what it was told last: {tool_results:#?}\n{}\n{}",
        asked.get(),
        a.logs(),
        b.logs()
    );
    assert_eq!(pulls[0]["head"], branches[0].as_str());
    assert_eq!(pulls[0]["base"], "main");
    // The PR call carried the token GitHub is meant to see, and only there.
    let authorized = github.received_requests().await.unwrap().iter().all(|r| {
        r.headers.get("authorization").and_then(|v| v.to_str().ok())
            == Some(format!("Bearer {GITHUB_TOKEN}").as_str())
    });
    assert!(authorized, "GitHub calls carry the bearer token");
    let all_logs = format!("{}{}", a.logs(), b.logs());
    assert!(
        !all_logs.contains(GITHUB_TOKEN),
        "the token is never logged"
    );
    db.finish().await;
}

/// The two halves as two processes over one database: a control plane (A2A, no `run_worker`) and
/// a worker (`run_worker`, `/healthz` only). The task is sent to the control plane **before** the
/// worker exists and waits, unclaimed. Then the worker starts, steps the run to a pull request,
/// and the control plane's stream reports it.
///
/// Both processes log `listening for notifications`. The worker's progress reaches the control
/// plane's stream **as events**, over Postgres `NOTIFY` (ADR 0001, "Cross-process events"): a
/// `working` update carrying the text of a `Progress` event exists only as a live event, so a
/// control plane that learned things by polling the run alone could never have streamed it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_control_plane_and_a_worker_process_complete_a_task_over_one_database() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (remote, home) = seed_remote(dir);
    let model = MockServer::start().await;
    let asked = mount_happy_model(&model).await;
    let github = common::mock_github().await;

    let front_workspace = dir.join("front-work");
    let worker_workspace = dir.join("worker-work");
    let with_backends = |mut env: Vec<(String, String)>| {
        env.extend([
            ("MODEL_BASE_URL".to_owned(), model.uri()),
            ("GITHUB_API_URL".to_owned(), github.uri()),
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            // The operator's own global configuration (the coder ignores `$HOME/.gitconfig`).
            (
                "GIT_CONFIG_GLOBAL".to_owned(),
                home.join(".gitconfig").to_string_lossy().into_owned(),
            ),
        ]);
        env
    };

    // The control plane alone takes the task. It gets no model or GitHub configuration
    // at all (and a workspace root it must leave alone): starting a run needs none of it.
    let mut front_env = role_env("control-plane", &db.url(), &front_workspace);
    front_env.push((
        "WORKSPACE_ROOT".to_owned(),
        front_workspace.to_string_lossy().into_owned(),
    ));
    let mut front = Proc::spawn(&front_env);
    let front_addr = front.ready().await;
    front.notifying().await;
    let front_out = front.stdout();
    for absent in [
        "model_base_url",
        "github_api_url",
        &model.uri(),
        &github.uri(),
    ] {
        assert!(
            !front_out.contains(absent),
            "the control plane logged model or GitHub configuration ({absent}):\n{front_out}"
        );
    }
    // A control plane reads no run environment, so its card declares no sandbox.
    let (_, card) = common::raw(front_addr, "GET", "/.well-known/agent-card.json", None).await;
    let params = common::json_of(&card)["capabilities"]["extensions"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["uri"] == adam_a2a::USAGE_EXTENSION))
        .map(|entry| entry["params"].clone())
        .expect("the card lists usage/v1");
    assert_eq!(params, Value::Null);

    let client = common::a2a_client(front_addr, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(
                Role::User,
                vec![Part::text(
                    "In https://github.com/octo/widgets (base main) add hello.txt containing hello",
                )],
            ),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let Some(Ok(StreamResponse::Task(task))) = stream.next().await else {
        panic!("the first event is the task\n{}", front.logs());
    };
    let run = RunId(task.id.parse().expect("task id is a run id"));

    // Nobody steps it: the control plane runs no worker.
    let store = db.store();
    let waiting = store.load_run(run).await.unwrap().expect("the run exists");
    assert_eq!(waiting.status, RunStatus::Runnable);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let still = store.load_run(run).await.unwrap().unwrap();
    assert_eq!(
        (still.status, still.version),
        (RunStatus::Runnable, waiting.version),
        "a control plane must not step runs: {still:?}\n{}",
        front.logs()
    );
    assert_eq!(turns(&asked), 0, "the model was not asked");

    // A worker joins, on its own workspace, without the front's variables.
    let mut worker = Proc::spawn(&with_backends(role_env(
        "worker",
        &db.url(),
        &worker_workspace,
    )));
    let worker_addr = worker.ready().await;
    worker.notifying().await;
    let (status, _) = common::raw(worker_addr, "GET", "/healthz", None).await;
    assert_eq!(status, 200);

    // The control plane's stream reports what the worker did.
    let mut labels: Vec<String> = Vec::new();
    let mut artifacts: Vec<String> = Vec::new();
    let mut progress: Vec<String> = Vec::new();
    let mut last = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while !last.as_ref().is_some_and(TaskState::is_terminal) {
        let item = match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(item))) => item,
            Ok(other) => panic!(
                "the stream ended before the task did: {other:?}, seen {labels:?}\n{}\n{}",
                front.logs(),
                worker.logs()
            ),
            Err(_) => panic!(
                "the task did not finish, seen {labels:?}\n{}\n{}",
                front.logs(),
                worker.logs()
            ),
        };
        match item {
            StreamResponse::StatusUpdate(u) => {
                labels.push(format!("status:{:?}", u.status.state));
                progress.extend(
                    u.status
                        .message
                        .as_ref()
                        .and_then(|m| m.text())
                        .map(str::to_owned),
                );
                last = Some(u.status.state);
            }
            StreamResponse::ArtifactUpdate(u) => {
                let name = u.artifact.name.unwrap_or_default();
                labels.push(format!("artifact:{name}"));
                artifacts.push(name);
            }
            StreamResponse::Task(t) => last = Some(t.status.state),
            StreamResponse::Message(_) => {}
        }
    }
    assert_eq!(last, Some(TaskState::Completed), "{labels:?} {progress:?}");
    assert!(
        progress
            .iter()
            .any(|m| m.contains("preparing a worktree of")),
        "the worker's progress events crossed processes: {progress:?}\n{}\n{}",
        front.logs(),
        worker.logs()
    );
    for name in ["checks", "branch", "pull_request"] {
        assert!(
            artifacts.iter().any(|a| a == name),
            "{name} missing from {labels:?}"
        );
    }
    drop(stream);
    drop(client);

    // The durable result, and who did the work.
    let done = store.load_run(run).await.unwrap().unwrap();
    assert_eq!(done.status, RunStatus::Done, "{done:?}");
    assert_eq!(turns(&asked), 6, "{:?}", asked.get());
    assert!(
        widgets_slot(&worker_workspace, &run.to_string())
            .join("hello.txt")
            .is_file(),
        "the worker's workspace holds the worktree"
    );
    assert!(
        !front_workspace.exists(),
        "the control plane never created a workspace root"
    );
    let branches: Vec<String> = common::git(
        &remote,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/agent",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(
        common::git(&remote, &["show", &format!("{}:hello.txt", branches[0])]),
        "hello"
    );
    let pulls = github
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "POST")
        .count();
    assert_eq!(pulls, 1, "exactly one pull request");

    // Both stop cleanly on SIGTERM.
    front.sigterm().await;
    worker.sigterm().await;
    for (name, proc) in [("control plane", &mut front), ("worker", &mut worker)] {
        let status = proc.exit_within(Duration::from_secs(30)).await;
        assert_eq!(status.code(), Some(0), "{name}\n{}", proc.logs());
        assert!(proc.stdout().contains("shutdown requested"), "{name}");
    }
    let all_logs = format!("{}{}", front.logs(), worker.logs());
    assert!(
        !all_logs.contains(GITHUB_TOKEN),
        "the token is never logged"
    );
    assert!(
        !all_logs.contains(A2A_TOKEN),
        "the bearer token is never logged"
    );
    db.finish().await;
}

// ------------------------------------------------------------------- the janitor

/// A run of the coder in the store with `status`, and a workspace of one slot for it (and for
/// `ids` the store does not know) under `workspace`.
async fn run_with_workspace(
    store: &adam_core::DynStore,
    workspaces: &adam_workspace::Workspaces,
    remote: &Path,
    status: Option<RunStatus>,
) -> RunId {
    let id = RunId::new();
    if let Some(status) = status {
        store
            .create_run(adam_core::NewRun {
                id,
                agent: "coder".to_owned(),
                conversation_id: None,
                parent_id: None,
                status,
                state: json!({}),
                wake_at: None,
            })
            .await
            .unwrap();
    }
    let repo = adam_workspace::RepoRef::new(remote.to_str().unwrap(), "main");
    workspaces
        .run(&id.to_string())
        .unwrap()
        .add_repository(&repo)
        .await
        .unwrap();
    id
}

/// The coder sweeps the workspaces of runs that are over, on its own, while it serves: a run that
/// is done or failed, and one the store does not know, lose their workspace; a parked run keeps it,
/// whatever it holds; a directory that is not a run is left alone; the notes stay.
#[tokio::test]
async fn the_janitor_removes_the_workspace_of_a_finished_run_and_keeps_an_open_one() {
    use adam_coder::tools::{NotesStore, RunNotes};
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let (remote, _home) = seed_remote(tmp.path());
    let workspace = tmp.path().join("work");
    let workspaces = adam_workspace::Workspaces::new(
        workspace.clone(),
        Arc::new(adam_workspace::StaticToken::new("t")),
    );
    let store = db.store();
    let done = run_with_workspace(&store, &workspaces, &remote, Some(RunStatus::Done)).await;
    let failed = run_with_workspace(&store, &workspaces, &remote, Some(RunStatus::Failed)).await;
    let parked = run_with_workspace(&store, &workspaces, &remote, Some(RunStatus::Parked)).await;
    let unknown = run_with_workspace(&store, &workspaces, &remote, None).await;
    let notes = NotesStore::new(&workspace);
    notes
        .save(&done.to_string(), &RunNotes::default())
        .await
        .unwrap();
    std::fs::create_dir_all(workspace.join("workspaces/not-a-run")).unwrap();
    let dir = |run: RunId| workspace.join("workspaces").join(run.to_string());
    assert!(dir(done).is_dir() && dir(parked).is_dir());

    let mut env = valid_env(&db.url(), &workspace);
    env.push(("WORKSPACE_SWEEP_SECS".into(), "1".into()));
    let mut p = Proc::spawn(&env);
    p.ready().await;
    let deadline = Instant::now() + Duration::from_secs(60);
    while [done, failed, unknown].iter().any(|run| dir(*run).exists()) {
        assert!(
            Instant::now() < deadline,
            "the janitor never swept\n{}",
            p.logs()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(dir(parked).is_dir(), "a parked run keeps its workspace");
    assert!(
        workspace.join("workspaces/not-a-run").is_dir(),
        "what is not a run is not the janitor's"
    );
    assert!(
        workspace
            .join("coder")
            .join(format!("{done}.json"))
            .is_file(),
        "the notes stay"
    );
    assert!(
        workspace.join("git").is_dir(),
        "the mirrors stay: the run's branches are in them"
    );
    assert!(
        p.stdout()
            .contains("removed the workspace of a finished run"),
        "{}",
        p.logs()
    );
    // And it goes on: a run that finishes later loses its workspace at the next sweep.
    let record = store.load_run(parked).await.unwrap().unwrap();
    store
        .commit_run(
            parked,
            record.version,
            adam_core::RunUpdate::new(RunStatus::Done, record.state),
        )
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while dir(parked).exists() {
        assert!(
            Instant::now() < deadline,
            "the run finished and its workspace stayed\n{}",
            p.logs()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(
        status.code(),
        Some(0),
        "the janitor stops with the workers\n{}",
        p.logs()
    );
    db.finish().await;
}

/// `WORKSPACE_SWEEP_SECS=0` turns the janitor off: it says so and removes nothing.
#[tokio::test]
async fn a_sweep_of_zero_seconds_turns_the_janitor_off() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let (remote, _home) = seed_remote(tmp.path());
    let workspace = tmp.path().join("work");
    let workspaces = adam_workspace::Workspaces::new(
        workspace.clone(),
        Arc::new(adam_workspace::StaticToken::new("t")),
    );
    let store = db.store();
    let done = run_with_workspace(&store, &workspaces, &remote, Some(RunStatus::Done)).await;

    let mut env = valid_env(&db.url(), &workspace);
    env.push(("WORKSPACE_SWEEP_SECS".into(), "0".into()));
    let mut p = Proc::spawn(&env);
    p.ready().await;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !p
        .stdout()
        .contains("the sweep of finished workspaces is off")
    {
        assert!(
            Instant::now() < deadline,
            "it never said it is off\n{}",
            p.logs()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        workspace.join("workspaces").join(done.to_string()).is_dir(),
        "nothing was swept"
    );
    p.sigterm().await;
    assert_eq!(
        p.exit_within(Duration::from_secs(15)).await.code(),
        Some(0),
        "{}",
        p.logs()
    );
    db.finish().await;
}

// ------------------------------------------------------------------------------ ADR 0052

/// A deployment that asked for Podman does not start and silently run its commands in the coder:
/// exit 78, in words that name the variable and ADR 0052, whatever the case or the spacing of the
/// value. The removed variables are otherwise ignored (the configuration unit tests list every one
/// of them).
#[tokio::test]
async fn a_deployment_that_asked_for_podman_exits_78_naming_adr_0052() {
    let tmp = tempfile::tempdir().unwrap();
    for value in ["podman", " Podman ", "PODMAN"] {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.extend(
            [
                ("DEVCONTAINER_RUNTIME", value),
                ("CONTAINER_HOST", "unix:///run/podman/podman.sock"),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        );
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(30)).await;
        assert_eq!(status.code(), Some(78), "{value:?}: {}", p.logs());
        let err = failure(&p)["error"].as_str().unwrap().to_owned();
        assert!(
            err.contains("DEVCONTAINER_RUNTIME=podman"),
            "{value:?}: {err}"
        );
        assert!(err.contains("ADR 0052"), "{value:?}: {err}");
        assert!(
            !err.contains("connecting to Postgres"),
            "{value:?}: a bad configuration must stop before anything connects:\n{err}"
        );
    }
}

/// ADR 0052 decision 2: every removed variable but `DEVCONTAINER_RUNTIME=podman` is **ignored with a
/// warning**, once, naming the variable and never its value (ADR 0038's rule). (The Postgres address
/// is unreachable: the warnings come before anything connects.)
#[tokio::test]
async fn every_removed_devcontainer_variable_is_warned_about_once_without_its_value() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = valid_env("postgres://adam:p@127.0.0.1:1/adam", tmp.path());
    env.extend(
        [
            ("DEVCONTAINER_NETWORK", "VALUE-NOT-LOGGED-1"),
            ("DEVCONTAINER_DEFAULT_IMAGE", "VALUE-NOT-LOGGED-2"),
            ("CONTAINER_HOST", "VALUE-NOT-LOGGED-3"),
            ("DEVCONTAINER_RUNTIME", "off"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned())),
    );
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(45)).await;
    assert_eq!(
        status.code(),
        Some(69),
        "the removed variables are no configuration error; only Postgres is unreachable:\n{}",
        p.logs()
    );
    let out = p.stdout();
    for name in [
        "DEVCONTAINER_NETWORK",
        "DEVCONTAINER_DEFAULT_IMAGE",
        "CONTAINER_HOST",
        "DEVCONTAINER_RUNTIME",
    ] {
        let warned: Vec<Value> = out
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|log| {
                log["fields"]["message"] == "a variable is set and ignored"
                    && log["fields"]["variable"] == name
            })
            .collect();
        assert_eq!(warned.len(), 1, "{name}: one line:\n{out}");
        assert_eq!(warned[0]["level"], "WARN", "{name}");
        assert_eq!(warned[0]["fields"]["variable"], name);
        assert!(
            warned[0]["fields"]["reason"]
                .as_str()
                .unwrap()
                .contains("ADR 0052"),
            "{name}: {}",
            warned[0]
        );
    }
    assert!(
        !out.contains("VALUE-NOT-LOGGED"),
        "no value is logged:\n{out}"
    );
    assert!(!p.stderr().contains("VALUE-NOT-LOGGED"), "{}", p.stderr());
}

/// `valid_env` for a GitHub App installation instead of a token: `GITHUB_TOKEN` is gone, and the key
/// is a file under `dir` (what a deployment mounts).
///
/// The commands run in this process's container, next to the key file, which the coder refuses
/// unless the deployment accepts it: these tests are about the App's credentials and run no command,
/// so they accept it. `an_app_key_file_next_to_local_commands_*` is the test that does not.
fn app_env(
    database_url: &str,
    workspace: &Path,
    key: &adam_code_host_github::testing::TestAppKey,
    dir: &Path,
) -> Vec<(String, String)> {
    let mut env = app_env_refused_by_default(database_url, workspace, key, dir);
    env.push((
        "ALLOW_COMMANDS_NEXT_TO_SECRETS".to_owned(),
        "true".to_owned(),
    ));
    env
}

/// [`app_env`] as a deployment writes it before it has decided where the commands run.
fn app_env_refused_by_default(
    database_url: &str,
    workspace: &Path,
    key: &adam_code_host_github::testing::TestAppKey,
    dir: &Path,
) -> Vec<(String, String)> {
    let file = dir.join("github-app.pem");
    std::fs::write(&file, &key.pkcs1_pem).unwrap();
    let mut env = valid_env(database_url, workspace);
    env.retain(|(k, _)| k != "GITHUB_TOKEN");
    env.extend([
        ("GITHUB_APP_ID".to_owned(), "12345".to_owned()),
        ("GITHUB_APP_INSTALLATION_ID".to_owned(), "67890".to_owned()),
        (
            "GITHUB_APP_PRIVATE_KEY_PATH".to_owned(),
            file.to_string_lossy().into_owned(),
        ),
    ]);
    env
}

/// [`app_env`] with the pin replaced by `GITHUB_APP_OWNERS`: the installation of each owner is
/// found with the App's JWT.
fn owners_env(
    database_url: &str,
    workspace: &Path,
    key: &adam_code_host_github::testing::TestAppKey,
    dir: &Path,
    owners: &str,
) -> Vec<(String, String)> {
    let mut env = app_env(database_url, workspace, key, dir);
    env.retain(|(k, _)| k != "GITHUB_APP_INSTALLATION_ID");
    env.push(("GITHUB_APP_OWNERS".to_owned(), owners.to_owned()));
    env
}

/// What GitHub does with the trade of a JWT for an installation token of one installation of an
/// App with several: the same token every time (good for years), after counting the trade.
struct MintFixed {
    token: &'static str,
    minted: Arc<std::sync::atomic::AtomicUsize>,
}

impl Respond for MintFixed {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let jwt_shaped = request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Bearer eyJ"));
        if !jwt_shaped {
            return ResponseTemplate::new(401).set_body_json(json!({"message": "Bad credentials"}));
        }
        self.minted
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ResponseTemplate::new(201).set_body_json(json!({
            "token": self.token,
            "expires_at": "2099-01-01T00:00:00Z",
        }))
    }
}

/// A token or a GitHub App, never both and never a part of an App: every problem at once (exit 78,
/// before anything connects), each naming its variable, none carrying a token or a key; and a
/// complete App configuration is accepted (the process gets as far as Postgres).
#[tokio::test]
async fn a_github_app_configuration_is_checked_at_startup_and_exits_78_with_every_problem() {
    let key = adam_code_host_github::testing::TestAppKey::generate();
    let tmp = tempfile::tempdir().unwrap();
    let unreachable = "postgres://u:p@127.0.0.1:1/x";
    let failed = |env: Vec<(String, String)>| {
        let mut p = Proc::spawn(&env);
        async move {
            let status = p.exit_within(Duration::from_secs(45)).await;
            (status.code(), p)
        }
    };

    // A complete App is accepted: the key was read and parsed, and the process goes on to Postgres.
    let (code, p) = failed(app_env(unreachable, tmp.path(), &key, tmp.path())).await;
    assert_eq!(code, Some(69), "{}", p.logs());
    let chain = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(chain.starts_with("connecting to Postgres: "), "{chain}");

    // A token and an App: refused, naming the variables and not their values.
    let mut env = app_env(unreachable, tmp.path(), &key, tmp.path());
    env.push(("GITHUB_TOKEN".to_owned(), GITHUB_TOKEN.to_owned()));
    let (code, p) = failed(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(
        err.contains("GITHUB_TOKEN and the GITHUB_APP_* variables are both set"),
        "{err}"
    );
    assert!(
        !err.contains("connecting to"),
        "a configuration error stops before the store, even when DATABASE_URL is unreachable: {err}"
    );
    assert!(
        !err.contains(GITHUB_TOKEN) && !err.contains("BEGIN"),
        "{err}"
    );

    // Neither: both ways are named.
    let mut env = valid_env(unreachable, tmp.path());
    env.retain(|(k, _)| k != "GITHUB_TOKEN");
    let (code, p) = failed(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(
        err.contains("GITHUB_TOKEN is required") && err.contains("GITHUB_APP_ID"),
        "{err}"
    );

    // A part of an App, a key that is not RSA, a bad installation: all in one report.
    let ec = tmp.path().join("ec.pem");
    std::fs::write(
        &ec,
        "-----BEGIN EC PRIVATE KEY-----\nTOPSECRETBODYOFANECKEY\n-----END EC PRIVATE KEY-----\n",
    )
    .unwrap();
    let mut env = valid_env(unreachable, tmp.path());
    env.retain(|(k, _)| k != "GITHUB_TOKEN");
    env.extend([
        ("GITHUB_APP_ID".to_owned(), "12345".to_owned()),
        ("GITHUB_APP_INSTALLATION_ID".to_owned(), "none".to_owned()),
        (
            "GITHUB_APP_PRIVATE_KEY_PATH".to_owned(),
            ec.to_string_lossy().into_owned(),
        ),
        ("GITHUB_API_URL".to_owned(), "ftp://api.example".to_owned()),
    ]);
    let (code, p) = failed(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    for name in [
        "GITHUB_APP_INSTALLATION_ID must be a positive integer",
        "GITHUB_APP_PRIVATE_KEY_PATH: the GitHub App's private key is not usable",
        "GITHUB_API_URL",
    ] {
        assert!(err.contains(name), "{name} missing from:\n{err}");
    }
    assert!(
        !p.logs().contains("TOPSECRET") && !p.logs().contains("connecting to Postgres"),
        "the key is not logged, and nothing connected:\n{}",
        p.logs()
    );

    // A key file that is not there.
    let mut env = app_env(unreachable, tmp.path(), &key, tmp.path());
    for (k, v) in &mut env {
        if k == "GITHUB_APP_PRIVATE_KEY_PATH" {
            *v = tmp
                .path()
                .join("missing.pem")
                .to_string_lossy()
                .into_owned();
        }
    }
    let (code, p) = failed(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(
        err.contains("GITHUB_APP_PRIVATE_KEY_PATH") && err.contains("cannot be read"),
        "{err}"
    );
}

/// Wait until the process logged something that contains `needle`; it must not exit first.
async fn until_logged(p: &mut Proc, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !p.stdout().contains(needle) {
        assert!(p.still_running(), "exited before {needle:?}\n{}", p.logs());
        assert!(
            Instant::now() < deadline,
            "never logged {needle:?}\n{}",
            p.logs()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Stop a process that started (it would go on to wait for a Postgres that is not there).
async fn stop(p: &mut Proc) {
    p.child.start_kill().expect("kill");
    p.exit_within(Duration::from_secs(15)).await;
}

/// Whether the process logged a warning that contains `needle`.
fn warned(p: &Proc, needle: &str) -> bool {
    p.stdout()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|v| {
            v["level"] == "WARN"
                && v["fields"]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains(needle))
        })
}

/// A GitHub App whose key is a file, with the commands of a run in the coder's own container, is a
/// key any command can read, mint installation tokens with and act as the App at any access tier. The
/// coder refuses to start with it (exit 78, so a supervisor does not restart it) unless the
/// deployment accepts the risk by name; with the acceptance it starts and still warns. A key given
/// inline is not a file and needs no acceptance.
#[tokio::test]
async fn an_app_key_file_next_to_local_commands_is_refused_at_startup_unless_accepted() {
    let key = adam_code_host_github::testing::TestAppKey::generate();
    let tmp = tempfile::tempdir().unwrap();
    let unreachable = "postgres://u:p@127.0.0.1:1/x";
    let warning = "NO access tier holds against a command";
    let run = |env: Vec<(String, String)>| {
        let mut p = Proc::spawn(&env);
        async move {
            let status = p.exit_within(Duration::from_secs(45)).await;
            (status.code(), p)
        }
    };

    // The default: refused before anything connects, saying why and every setting that changes it.
    let env = app_env_refused_by_default(unreachable, tmp.path(), &key, tmp.path());
    let (code, p) = run(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let fields = failure(&p);
    assert_eq!(fields["code"], 78);
    let err = fields["error"].as_str().unwrap().to_owned();
    assert!(err.contains("reading the configuration"), "{err}");
    for part in [
        "GITHUB_APP_PRIVATE_KEY_PATH",
        "any access tier, a `plan` included",
        "RUN_ENVIRONMENT=kubernetes",
        "ALLOW_COMMANDS_NEXT_TO_SECRETS=true",
    ] {
        assert!(err.contains(part), "{part:?} missing from:\n{err}");
    }
    assert!(
        !err.contains("connecting to Postgres") && !warned(&p, warning),
        "a refused configuration stops before anything starts:\n{}",
        p.logs()
    );
    assert!(!p.logs().contains("BEGIN"), "no key in the output");

    // Said as no, and a value that is no boolean: refused too, the second naming the variable.
    let mut env = app_env_refused_by_default(unreachable, tmp.path(), &key, tmp.path());
    env.push((
        "ALLOW_COMMANDS_NEXT_TO_SECRETS".to_owned(),
        "false".to_owned(),
    ));
    let (code, p) = run(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let mut env = app_env_refused_by_default(unreachable, tmp.path(), &key, tmp.path());
    env.push((
        "ALLOW_COMMANDS_NEXT_TO_SECRETS".to_owned(),
        "sure".to_owned(),
    ));
    let (code, p) = run(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    let err = failure(&p)["error"].as_str().unwrap().to_owned();
    assert!(
        err.contains("ALLOW_COMMANDS_NEXT_TO_SECRETS must be true or false")
            && err.contains("\"sure\""),
        "{err}"
    );

    // Accepted: it starts (it assembles its agent, and would go on to Postgres, which is not there),
    // and says what it accepted.
    let mut p = Proc::spawn(&app_env(unreachable, tmp.path(), &key, tmp.path()));
    until_logged(&mut p, "workspace placement").await;
    assert!(
        warned(&p, warning),
        "the warning is still logged:\n{}",
        p.logs()
    );
    assert!(!p.logs().contains("BEGIN"), "no key in the output");
    stop(&mut p).await;

    // A key given inline: nothing to accept, and so nothing to warn about.
    let mut env = app_env_refused_by_default(unreachable, tmp.path(), &key, tmp.path());
    env.retain(|(k, _)| k != "GITHUB_APP_PRIVATE_KEY_PATH");
    env.push((
        "GITHUB_APP_PRIVATE_KEY".to_owned(),
        key.pkcs8_pem.trim().replace('\n', "\\n"),
    ));
    let mut p = Proc::spawn(&env);
    until_logged(&mut p, "workspace placement").await;
    assert!(!warned(&p, warning), "{}", p.logs());
    stop(&mut p).await;

    // A control plane holds no key and runs no command: it reads none of this.
    let mut env = app_env_refused_by_default(unreachable, tmp.path(), &key, tmp.path());
    env.push(("ROLE".to_owned(), "control-plane".to_owned()));
    let mut p = Proc::spawn(&env);
    until_logged(&mut p, "starting adam-agent").await;
    assert!(!warned(&p, warning), "{}", p.logs());
    stop(&mut p).await;
}

/// An App with no pin takes a task for each of two owners to a pull request: the installation of
/// each owner is found with the App's JWT (`octo` is an organisation, `other` a person: the
/// organisation lookup says 404 first), one token is minted for each, **every call to a
/// repository's API carries the token of that repository's owner**, never the other's and never a
/// JWT, a push to a repository that is not on `GITHUB_APP_OWNERS` is refused before anything is
/// looked up or signed, and nothing secret is in a log or on the stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_github_app_without_an_installation_id_opens_pull_requests_for_two_owners() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let key = Arc::new(adam_code_host_github::testing::TestAppKey::generate());
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // Two remotes, and the private git config that makes each repository on github.com point at one.
    let remotes = [("octo", "widgets"), ("other", "gadgets")];
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut gitconfig = String::new();
    let mut remote_paths = Vec::new();
    for (owner, name) in remotes {
        let (remote, _) = seed_remote(&dir.join(owner));
        gitconfig.push_str(&format!(
            "[url \"{}\"]\n\tinsteadOf = https://github.com/{owner}/{name}.git\n",
            remote.display()
        ));
        remote_paths.push(remote);
    }
    std::fs::write(home.join(".gitconfig"), gitconfig).unwrap();

    // The model takes whichever repository the message names through the happy path.
    struct ByRepository;
    impl Respond for ByRepository {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            let repo = if body["input"].to_string().contains("other/gadgets") {
                "https://github.com/other/gadgets"
            } else {
                "https://github.com/octo/widgets"
            };
            let turn = body["input"].as_array().map_or(0, |m| {
                m.iter()
                    .filter(|m| m["type"] == "function_call_output")
                    .count()
            });
            match happy_replies(repo).get(turn) {
                Some(reply) => model_response(request, reply),
                None => ResponseTemplate::new(500).set_body_string("script exhausted"),
            }
        }
    }
    let model = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ByRepository)
        .mount(&model)
        .await;

    let github = MockServer::start().await;
    common::mount_repository(&github, "octo/widgets").await;
    common::mount_repository(&github, "other/gadgets").await;
    // The coder publishes through the git data API (GitHub signs), into each owner's remote.
    common::mount_git_data(&github, "octo/widgets", &remote_paths[0]).await;
    common::mount_git_data(&github, "other/gadgets", &remote_paths[1]).await;
    let installation = |id: u64, login: &str| {
        ResponseTemplate::new(200)
            .set_body_json(json!({"id": id, "account": {"login": login}, "suspended_at": null}))
    };
    let jwt_only =
        || wiremock::matchers::header_regex("authorization", r"^Bearer eyJ[\w-]+\.[\w-]+\.[\w-]+$");
    for (lookup, answer) in [
        ("/orgs/octo/installation", installation(111, "octo")),
        ("/orgs/other/installation", ResponseTemplate::new(404)),
        ("/users/other/installation", installation(222, "other")),
    ] {
        Mock::given(method("GET"))
            .and(path(lookup))
            .and(jwt_only())
            .respond_with(answer)
            .mount(&github)
            .await;
    }
    let mints = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for (id, token) in [(111, ACME_TOKEN), (222, OTHER_TOKEN)] {
        Mock::given(method("POST"))
            .and(path(format!("/app/installations/{id}/access_tokens")))
            .respond_with(MintFixed {
                token,
                minted: mints.clone(),
            })
            .mount(&github)
            .await;
    }

    let mut env = owners_env(&db.url(), &dir.join("work"), &key, dir, "Octo other");
    env.extend([
        ("MODEL_BASE_URL".to_owned(), model.uri()),
        ("GITHUB_API_URL".to_owned(), github.uri()),
        ("HOME".to_owned(), home.to_string_lossy().into_owned()),
        (
            "GIT_CONFIG_GLOBAL".to_owned(),
            home.join(".gitconfig").to_string_lossy().into_owned(),
        ),
    ]);
    let mut coder = Proc::spawn(&env);
    let addr = coder.ready().await;
    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let mut streamed = String::new();
    for (owner, name) in remotes {
        let mut stream = client
            .send_streaming_message(&SendMessageRequest {
                message: Message::new(
                    Role::User,
                    vec![Part::text(format!(
                        "In https://github.com/{owner}/{name} (base main) add hello.txt containing hello"
                    ))],
                ),
                configuration: None,
                metadata: None,
                tenant: None,
            })
            .await
            .unwrap();
        let mut last = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
        while !last.as_ref().is_some_and(TaskState::is_terminal) {
            match tokio::time::timeout_at(deadline, stream.next()).await {
                Ok(Some(Ok(item))) => {
                    streamed.push_str(&format!("{item:?}\n"));
                    match item {
                        StreamResponse::StatusUpdate(u) => last = Some(u.status.state),
                        StreamResponse::Task(t) => last = Some(t.status.state),
                        _ => {}
                    }
                }
                other => panic!("{owner}/{name} did not finish: {other:?}\n{}", coder.logs()),
            }
        }
        assert_eq!(
            last,
            Some(TaskState::Completed),
            "{owner}/{name}\n{}",
            coder.logs()
        );
    }
    for remote in &remote_paths {
        let branches = common::git(
            remote,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/agent",
            ],
        );
        assert_eq!(
            branches.lines().count(),
            1,
            "{}: {branches}",
            remote.display()
        );
    }

    // The installations were found with the JWT, once each, and one token minted for each.
    let seen = github.received_requests().await.unwrap();
    let count = |line: &str| {
        seen.iter()
            .filter(|r| format!("{} {}", r.method, r.url.path()) == line)
            .count()
    };
    for line in [
        "GET /orgs/octo/installation",
        "GET /orgs/other/installation",
        "GET /users/other/installation",
        "POST /app/installations/111/access_tokens",
        "POST /app/installations/222/access_tokens",
    ] {
        assert_eq!(count(line), 1, "{line}: {seen:?}");
    }
    assert_eq!(mints.load(std::sync::atomic::Ordering::SeqCst), 2);
    // Every call to a repository's API carried the token of its owner's installation.
    for (slug, token) in [("octo/widgets", ACME_TOKEN), ("other/gadgets", OTHER_TOKEN)] {
        let calls: Vec<_> = seen
            .iter()
            .filter(|r| r.url.path().starts_with(&format!("/repos/{slug}/")))
            .collect();
        assert!(
            calls.len() >= 2,
            "{slug}: the probe and the pull request: {calls:?}"
        );
        for call in &calls {
            assert_eq!(
                call.headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok()),
                Some(format!("Bearer {token}").as_str()),
                "{slug}: {} {}",
                call.method,
                call.url
            );
        }
        assert_eq!(
            calls
                .iter()
                .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/pulls"))
                .count(),
            1,
            "{slug}: one pull request"
        );
    }

    // A repository whose owner is not on the list is refused before anything is looked up or signed.
    let before = github.received_requests().await.unwrap().len();
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(
                Role::User,
                vec![Part::text(
                    "In https://github.com/attacker/loot (base main) add hello.txt containing hello",
                )],
            ),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while let Ok(Some(Ok(item))) = tokio::time::timeout_at(deadline, stream.next()).await {
        streamed.push_str(&format!("{item:?}\n"));
    }
    let after = github.received_requests().await.unwrap();
    assert!(
        after[before..]
            .iter()
            .all(|r| !r.url.path().contains("attacker")),
        "GitHub was asked about an account that is not on the list: {:?}",
        &after[before..]
    );

    coder.sigterm().await;
    let status = coder.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(0), "{}", coder.logs());
    let body: String = key
        .pkcs1_pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect();
    let visible = format!("{}{streamed}", coder.logs());
    for secret in [
        ACME_TOKEN,
        OTHER_TOKEN,
        body.as_str(),
        &body[..60],
        "BEGIN RSA PRIVATE KEY",
    ] {
        assert!(!visible.contains(secret), "{secret}");
    }
    db.finish().await;
}

/// An App with neither a pinned installation nor owners to find installations for is a
/// configuration error (exit 78, before anything connects) that names both variables and no value;
/// so are a pin together with owners, and owners with a token.
#[tokio::test]
async fn an_app_with_neither_installation_nor_owners_is_refused_at_startup() {
    let key = adam_code_host_github::testing::TestAppKey::generate();
    let tmp = tempfile::tempdir().unwrap();
    let unreachable = "postgres://u:p@127.0.0.1:1/x";
    let refused = |env: Vec<(String, String)>| async move {
        let mut p = Proc::spawn(&env);
        let status = p.exit_within(Duration::from_secs(45)).await;
        let chain = failure(&p)["error"].as_str().unwrap_or_default().to_owned();
        (status.code(), chain, p)
    };

    // Neither.
    let mut env = app_env(unreachable, tmp.path(), &key, tmp.path());
    env.retain(|(k, _)| k != "GITHUB_APP_INSTALLATION_ID");
    let (code, chain, p) = refused(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    assert!(
        chain.contains("GITHUB_APP_INSTALLATION_ID") && chain.contains("GITHUB_APP_OWNERS"),
        "{chain}"
    );
    assert!(
        !chain.contains("connecting to"),
        "a configuration error stops before the store, even when DATABASE_URL is unreachable: {chain}"
    );
    assert!(!chain.contains("BEGIN"), "{chain}");

    // A pin and owners.
    let mut env = app_env(unreachable, tmp.path(), &key, tmp.path());
    env.push(("GITHUB_APP_OWNERS".to_owned(), "acme".to_owned()));
    let (code, chain, p) = refused(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    assert!(
        chain.contains("GITHUB_APP_INSTALLATION_ID and GITHUB_APP_OWNERS are both set"),
        "{chain}"
    );

    // Owners and a token.
    let mut env = valid_env(unreachable, tmp.path());
    env.push(("GITHUB_APP_OWNERS".to_owned(), "acme".to_owned()));
    let (code, chain, p) = refused(env).await;
    assert_eq!(code, Some(78), "{}", p.logs());
    assert!(
        chain.contains("GITHUB_APP_OWNERS is for a GitHub App") && chain.contains("GITHUB_TOKEN"),
        "{chain}"
    );
    assert!(!chain.contains(GITHUB_TOKEN), "{chain}");

    // Owners alone are accepted: the process goes on to Postgres.
    let env = owners_env(unreachable, tmp.path(), &key, tmp.path(), "acme,*");
    let (code, chain, _) = refused(env).await;
    assert_eq!(code, Some(78), "`*` beside an account is refused: {chain}");
    assert!(chain.contains("`*` stands for every account"), "{chain}");
    let env = owners_env(unreachable, tmp.path(), &key, tmp.path(), "Acme other-org");
    let (code, chain, p) = refused(env).await;
    assert_eq!(code, Some(69), "{}", p.logs());
    assert!(chain.starts_with("connecting to Postgres: "), "{chain}");
}

/// What GitHub does with the trade of a JWT for an installation token: checks the signature against
/// the App's public key, and gives the same token (good for years, so that the whole run uses one).
struct MintToken {
    key: Arc<adam_code_host_github::testing::TestAppKey>,
    minted: Arc<std::sync::atomic::AtomicUsize>,
}

impl Respond for MintToken {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let jwt = request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default();
        match self.key.verify_jwt(jwt) {
            // The App's id, as a number (adam's own JWT) or as a string (github-mcp-server's): GitHub
            // takes either.
            Ok(claims) if claims["iss"] == 12345 || claims["iss"] == "12345" => {
                self.minted
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                ResponseTemplate::new(201).set_body_json(json!({
                    "token": APP_TOKEN,
                    "expires_at": "2099-01-01T00:00:00Z",
                }))
            }
            _ => ResponseTemplate::new(401).set_body_json(json!({"message": "Bad credentials"})),
        }
    }
}

/// The installation token the mock GitHub gives.
const APP_TOKEN: &str = "ghs_binaryAppInstallationToken0123456789";

/// The whole binary as a GitHub App installation: the key is read at startup, the coder trades a
/// JWT signed with it for an installation token the first time it needs one, **that token (and not
/// the JWT) is what the pull request calls carry**, one token serves the whole run, and neither the
/// token, the JWT nor the key is in a log line or on the stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_github_app_installation_gets_its_token_minted_and_opens_the_pull_request() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let key = Arc::new(adam_code_host_github::testing::TestAppKey::generate());
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (remote, home) = seed_remote(dir);
    let model = MockServer::start().await;
    let asked = mount_happy_model(&model).await;
    let github = common::mock_github().await;
    // The coder publishes through the git data API (GitHub signs), into the test's remote.
    common::mount_git_data(&github, "octo/widgets", &remote).await;
    let minted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/app/installations/67890/access_tokens"))
        .respond_with(MintToken {
            key: key.clone(),
            minted: minted.clone(),
        })
        .mount(&github)
        .await;

    let mut env = app_env(&db.url(), &dir.join("work"), &key, dir);
    env.extend([
        ("MODEL_BASE_URL".to_owned(), model.uri()),
        ("GITHUB_API_URL".to_owned(), github.uri()),
        ("HOME".to_owned(), home.to_string_lossy().into_owned()),
        (
            "GIT_CONFIG_GLOBAL".to_owned(),
            home.join(".gitconfig").to_string_lossy().into_owned(),
        ),
    ]);
    let mut coder = Proc::spawn(&env);
    let addr = coder.ready().await;
    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(
                Role::User,
                vec![Part::text(
                    "In https://github.com/octo/widgets (base main) add hello.txt containing hello",
                )],
            ),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let mut seen = String::new();
    let mut last = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while !last.as_ref().is_some_and(TaskState::is_terminal) {
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(item))) => {
                seen.push_str(&format!("{item:?}\n"));
                match item {
                    StreamResponse::StatusUpdate(u) => last = Some(u.status.state),
                    StreamResponse::Task(t) => last = Some(t.status.state),
                    _ => {}
                }
            }
            other => panic!("the task did not finish: {other:?}\n{}", coder.logs()),
        }
    }
    assert_eq!(last, Some(TaskState::Completed), "{seen}\n{}", coder.logs());
    drop(stream);

    assert_eq!(turns(&asked), 6, "{:?}", asked.get());
    let branches = common::git(
        &remote,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/agent",
        ],
    );
    assert_eq!(branches.lines().count(), 1, "{branches}");
    // The commit on it was made through the API, so the host made it (and signs it), not the coder.
    let author = common::git(&remote, &["log", "-1", "--format=%an", branches.trim()]);
    assert_eq!(author.trim(), common::SIGNING_HOST, "{author}");

    // One trade, and the token it made is what GitHub's REST API was given, every time.
    assert_eq!(
        minted.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one installation token for the whole run"
    );
    let calls: Vec<_> = github
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path().starts_with("/repos/"))
        .collect();
    assert!(
        calls.len() >= 2,
        "the probe and the pull request: {calls:?}"
    );
    for call in &calls {
        assert_eq!(
            call.headers
                .get("authorization")
                .and_then(|v| v.to_str().ok()),
            Some(format!("Bearer {APP_TOKEN}").as_str()),
            "{} {}",
            call.method,
            call.url
        );
    }
    assert_eq!(
        calls
            .iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/pulls"))
            .count(),
        1,
        "one pull request"
    );

    coder.sigterm().await;
    let status = coder.exit_within(Duration::from_secs(30)).await;
    assert_eq!(status.code(), Some(0), "{}", coder.logs());
    // Nothing secret anywhere the process shows: not the installation token, not the key, in the
    // logs or on the stream.
    let body: String = key
        .pkcs1_pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect();
    let visible = format!("{}{seen}", coder.logs());
    for secret in [
        APP_TOKEN,
        body.as_str(),
        &body[..60],
        "BEGIN RSA PRIVATE KEY",
    ] {
        assert!(!visible.contains(secret), "{secret}");
    }
    db.finish().await;
}

/// The prompts of the MCP servers a deployment adds with `ADAM_EXTRA_MCP_FILE` are commands of the
/// coder: its card lists them (`commands/v1`) and a message that names one is expanded by asking the
/// server, before it is stored. A control plane of the same files does not connect the server, so it
/// refuses the name instead of sending it to the model as text.
#[tokio::test]
async fn the_prompts_of_the_extra_mcp_servers_are_commands_of_the_coder() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let script = adam_mcp_testkit::Script {
        prompts: vec![
            adam_mcp_testkit::TestPrompt::new("summarize", "Summarize a topic.")
                .argument("topic", true)
                .user("Summarize {{topic}}."),
        ],
        ..Default::default()
    };
    let server = adam_mcp_testkit::TestHttpServer::start_scripted(None, script).await;
    let extra = tmp.path().join("extra-mcp.json");
    std::fs::write(
        &extra,
        format!(
            r#"{{"mcpServers": {{"docs": {{"type": "http", "url": "{}"}}}}}}"#,
            server.url()
        ),
    )
    .unwrap();
    let mut env = role_env("all", &db.url(), tmp.path());
    env.push((
        "ADAM_EXTRA_MCP_FILE".into(),
        extra.to_string_lossy().into_owned(),
    ));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    let card = common::json_of(&card);
    let listed = card["capabilities"]["extensions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["uri"] == adam_a2a::COMMANDS_EXTENSION)
        .flat_map(|e| e["params"]["commands"].as_array().unwrap().clone())
        .find(|c| c["name"] == "docs__summarize")
        .unwrap_or_else(|| panic!("the card lists the prompt: {card}\n{}", p.logs()));
    assert_eq!(listed["argumentHint"], "<topic>", "{listed}");

    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let _ = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(Role::User, vec![Part::text("/docs__summarize the repo")]),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    assert_eq!(
        server.prompt_gets(),
        1,
        "asked once, at submit:\n{}",
        p.logs()
    );
    p.sigterm().await;
    let status = p.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", p.logs());

    // A control plane over a folder that names the server connects nothing: it refuses the name.
    let agent = folder();
    std::fs::write(
        agent.path().join("agent/mcp.json"),
        format!(
            r#"{{"mcpServers": {{"docs": {{"type": "http", "url": "{}"}}}}}}"#,
            server.url()
        ),
    )
    .unwrap();
    let mut env = role_env("control-plane", &db.url(), tmp.path());
    env.push((
        "ADAM_AGENT_DIR".into(),
        agent.path().to_string_lossy().into_owned(),
    ));
    let mut front = Proc::spawn(&env);
    let addr = front.ready().await;
    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let refused = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(Role::User, vec![Part::text("/docs__summarize the repo")]),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await;
    assert!(refused.is_err(), "a control plane cannot expand a prompt");
    assert_eq!(server.prompt_gets(), 1, "and asked no server");
    assert!(warned(&front, "connects no MCP server"), "{}", front.logs());
    front.sigterm().await;
    let status = front.exit_within(Duration::from_secs(15)).await;
    assert_eq!(status.code(), Some(0), "{}", front.logs());
    db.finish().await;
}

/// `adam-agent export` (profile `coder`) needs only `DATABASE_URL` (the embedded agent files when `ADAM_AGENT_DIR`
/// is unset): over a fresh SQLite file it exits 0 with nothing on stdout, logs its summary on
/// stderr, and a wrong command line is exit 64.
#[tokio::test]
async fn export_over_an_empty_store_writes_nothing_and_exits_0() {
    let dir = tempfile::tempdir().unwrap();
    let database_url = format!("sqlite://{}", dir.path().join("adam.sqlite").display());
    let export = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let database_url = database_url.clone();
        async move {
            Command::new(env!("CARGO_BIN_EXE_adam-agent"))
                .arg("export")
                .args(args)
                .env_clear()
                .env("ADAM_PROFILE", "coder")
                .env("PATH", std::env::var("PATH").unwrap_or_default())
                .env("DATABASE_URL", database_url)
                .stdin(Stdio::null())
                .output()
                .await
                .expect("adam-agent export runs")
        }
    };
    let done = export(&["--status", "all"]).await;
    let stderr = String::from_utf8_lossy(&done.stderr);
    assert_eq!(done.status.code(), Some(0), "{stderr}");
    assert!(
        done.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&done.stdout)
    );
    let summary = stderr
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|l| l["fields"]["message"] == "export finished")
        .unwrap_or_else(|| panic!("no summary line:\n{stderr}"));
    assert_eq!(summary["fields"]["written"], 0);
    let random_key = stderr
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|l| {
            l["fields"]["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("no pseudonym key is set"))
        })
        .unwrap_or_else(|| panic!("a random key is said:\n{stderr}"));
    assert_eq!(random_key["fields"]["variable"], "EXPORT_PSEUDONYM_KEY");
    assert_eq!(export(&["--agent", "nobody"]).await.status.code(), Some(78));
    assert_eq!(export(&["--current-tools"]).await.status.code(), Some(64));
}

/// The card says where a run's commands run and the limits of that place (`usage/v1`,
/// `params.sandbox`): the coder's own container, or a run pod with the **limits** of the template's
/// run container, never its requests. A SQLite file and a kubeconfig that points nowhere: no server is called to serve a card.
#[tokio::test]
async fn the_card_declares_the_sandbox_the_coder_runs_commands_in() {
    let workspace = tempfile::tempdir().expect("a workspace");
    let dir = tempfile::tempdir().expect("a directory");
    let template = dir.path().join("pod.yaml");
    std::fs::write(
        &template,
        format!(
            "apiVersion: v1\nkind: Pod\nspec:\n  automountServiceAccountToken: false\n  restartPolicy: Never\n  volumes:\n    - name: work\n      emptyDir: {{}}\n  \
             containers:\n    - name: run\n      image: example.invalid/run:1\n      resources:\n        \
             requests: {{cpu: 250m, memory: 512Mi}}\n        limits: {{memory: 2Gi}}\n      \
             volumeMounts:\n        - name: work\n          mountPath: {}\n",
            workspace.path().display()
        ),
    )
    .expect("the template");
    let kubeconfig = dir.path().join("kubeconfig");
    std::fs::write(
        &kubeconfig,
        "apiVersion: v1\nkind: Config\ncurrent-context: c\nclusters:\n- name: c\n  cluster:\n    server: http://127.0.0.1:9\ncontexts:\n- name: c\n  context: {cluster: c, user: u}\nusers:\n- name: u\n  user: {}\n",
    )
    .expect("the kubeconfig");
    let pods = [
        ("RUN_ENVIRONMENT", "kubernetes".to_owned()),
        ("RUN_POD_TEMPLATE_FILE", template.display().to_string()),
        ("RUN_POD_NAMESPACE", "adam".to_owned()),
        ("RUN_POD_INSTANCE", "adam".to_owned()),
        ("KUBECONFIG", kubeconfig.display().to_string()),
    ];
    let cases = [
        (false, json!({"sandbox": {"environment": "local"}})),
        (
            true,
            json!({"sandbox": {"environment": "kubernetes",
                               "limits": {"memoryBytes": 2_147_483_648_u64}}}),
        ),
    ];
    for (i, (in_pods, expected)) in cases.into_iter().enumerate() {
        let url = format!("sqlite://{}", dir.path().join(format!("{i}.db")).display());
        let mut env = valid_env(&url, workspace.path());
        if in_pods {
            env.extend(pods.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
        }
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
        let params = common::json_of(&card)["capabilities"]["extensions"]
            .as_array()
            .and_then(|all| all.iter().find(|e| e["uri"] == adam_a2a::USAGE_EXTENSION))
            .map(|entry| entry["params"].clone())
            .expect("the card lists usage/v1");
        assert_eq!(params, expected, "run pods {in_pods}: {}", p.logs());
        p.sigterm().await;
        let status = p.exit_within(Duration::from_secs(15)).await;
        assert_eq!(status.code(), Some(0), "run pods {in_pods}: {}", p.logs());
    }
}
