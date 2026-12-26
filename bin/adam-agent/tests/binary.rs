//! The `adam-agent` binary as a process: the folder it must be given, the roles, an unreachable
//! Postgres, serving a chat persona over A2A, MCP servers and SIGTERM. Offline, except that the cases
//! which need a database use `ADAM_TEST_POSTGRES_URL` (and skip without it).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use adam_cell::Cell;
use std::net::SocketAddr;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use a2a::{Message, Part, Role, SendMessageRequest, StreamResponse, TaskState, TaskStatus};
use common::pg::TestDb;
use common::{
    SearchServer, assistant, chat, edit_instructions, greeting_for, model_response, researcher,
    text_reply, tool_reply,
};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const PUBLIC_URL: &str = "http://agent.test:8080/";
const A2A_TOKEN: &str = "agent-binary-test-token";
const MCP_TOKEN: &str = "mcp-secret-token-31c9";

/// A running `adam-agent` and what it wrote.
struct Proc {
    child: Child,
    stdout: Arc<Cell<String>>,
    stderr: Arc<Cell<String>>,
    readers: Vec<tokio::task::JoinHandle<()>>,
}

fn pair(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_owned(), v.into())
}

/// The environment of a valid configuration for the folder `agent_dir`, over an empty environment
/// (plus `PATH` and `HOME`), so nothing of the developer's shell leaks in. The server binds port 0
/// (the operating system picks a free one, so parallel tests never collide) and logs the address it
/// got; [`Proc::ready`] reads it.
fn valid_env(database_url: &str, agent_dir: &std::path::Path) -> Vec<(String, String)> {
    vec![
        pair("DATABASE_URL", database_url),
        pair("MODEL_BASE_URL", "http://127.0.0.1:9/v1"),
        pair("MODEL_API_KEY", ""),
        pair("MODEL", "test-model"),
        pair("A2A_BEARER_TOKENS", A2A_TOKEN),
        // The tests talk the standard bindings with the SDK client; they are an opt-in (ADR 0108).
        pair("A2A_BINDINGS", "standard"),
        pair("PUBLIC_URL", PUBLIC_URL),
        pair("LISTEN_ADDR", "127.0.0.1:0"),
        pair("ADAM_AGENT_DIR", agent_dir.to_string_lossy()),
    ]
}

/// [`valid_env`] for `role`, with only the variables the role reads: without the front's variables
/// when the role serves no A2A, and without the model variables when it runs no workers, so a test
/// proves that the process starts without them.
fn role_env(role: &str, database_url: &str, agent_dir: &std::path::Path) -> Vec<(String, String)> {
    let mut env = valid_env(database_url, agent_dir);
    env.push(pair("ROLE", role));
    if role == "worker" {
        env.retain(|(k, _)| k != "A2A_BEARER_TOKENS" && k != "PUBLIC_URL");
    }
    if role == "control-plane" {
        env.retain(|(k, _)| !matches!(k.as_str(), "MODEL_BASE_URL" | "MODEL_API_KEY" | "MODEL"));
    }
    env
}

impl Proc {
    fn spawn(env: &[(String, String)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_adam-agent"));
        command
            .env_clear()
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

    /// The structured log line `message`, if there is one.
    fn line(&self, message: &str) -> Option<Value> {
        self.stdout().lines().find_map(|line| {
            let log: Value = serde_json::from_str(line).ok()?;
            (log["fields"]["message"] == message).then(|| log["fields"].clone())
        })
    }

    /// The address from the `listening` log line, once there is one.
    fn bound_addr(&self) -> Option<SocketAddr> {
        self.line("listening")?["addr"].as_str()?.parse().ok()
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

    /// Wait until the server logged its address and `/healthz` answers 200; returns the address.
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

    /// SIGTERM, and a clean exit (code 0) within the drain.
    async fn stop_cleanly(&mut self) {
        self.sigterm().await;
        let status = self.exit_within(Duration::from_secs(15)).await;
        assert_eq!(status.code(), Some(0), "{}", self.logs());
        assert!(!self.stderr().contains("panicked"), "{}", self.logs());
    }
}

/// The failure the process logged, as one structured line: the `fields` of the `adam-agent failed`
/// event on stdout (the JSON logger's stream). A failure is exactly one such line, and nothing goes
/// to stderr.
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

/// The process exits with `code` on its own and says why in its one failure line, which is
/// returned (the whole cause chain as text).
async fn refused(env: &[(String, String)], code: u8) -> String {
    let mut p = Proc::spawn(env);
    let status = p.exit_within(Duration::from_secs(60)).await;
    assert_eq!(status.code(), Some(i32::from(code)), "{}", p.logs());
    let fields = failure(&p);
    assert_eq!(fields["code"], code);
    fields["error"].as_str().unwrap().to_owned()
}

// ------------------------------------------------------------------- offline

/// `--version` and `--help` answer before any configuration is read: a package's `test do` runs
/// `adam-agent --version`, and starting the server there would hang (or exit 78 without
/// `ADAM_AGENT_DIR`). Nothing else is on the command line, and the process is not left running.
#[tokio::test]
async fn version_and_help_answer_without_any_configuration() {
    for (flag, expected) in [
        ("--version", env!("CARGO_PKG_VERSION")),
        ("--help", "--version"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_adam-agent"))
            .arg(flag)
            .env_clear()
            .output()
            .await
            .expect("the binary runs");
        assert!(out.status.success(), "{flag}: {:?}", out.status);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(expected), "{flag} printed {text:?}");
        assert!(
            out.stderr.is_empty(),
            "{flag} wrote to stderr: {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// `ADAM_AGENT_DIR` has no default and the binary has no embedded agent: without it no role starts
/// (exit 78), the message says what to set, and every other problem is listed with it, so one round
/// trip fixes them all.
#[tokio::test]
async fn without_an_agent_folder_the_process_refuses_to_start() {
    // Nothing set: every problem at once.
    let err = refused(&[], 78).await;
    assert!(err.contains("reading the configuration"), "{err}");
    for name in [
        "DATABASE_URL",
        "MODEL_BASE_URL",
        "MODEL_API_KEY",
        "MODEL",
        "PUBLIC_URL",
        "A2A_BEARER_TOKENS",
        "ADAM_AGENT_DIR is required",
    ] {
        assert!(err.contains(name), "{name} missing from:\n{err}");
    }

    // Everything else valid: the folder is what is missing, for every role.
    let tmp = tempfile::tempdir().unwrap();
    for role in ["all", "control-plane", "worker"] {
        let mut env = role_env(role, "postgres://u:p@127.0.0.1:1/x", tmp.path());
        env.retain(|(k, _)| k != "ADAM_AGENT_DIR");
        let err = refused(&env, 78).await;
        assert!(err.contains("ADAM_AGENT_DIR is required"), "{role}: {err}");
        assert!(
            !err.contains("connecting to Postgres"),
            "{role}: a bad configuration must stop before anything connects:\n{err}"
        );
    }

    // A folder that is not there, or is a file.
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    env.retain(|(k, _)| k != "ADAM_AGENT_DIR");
    env.push(pair("ADAM_AGENT_DIR", "/nonexistent/agent"));
    let err = refused(&env, 78).await;
    assert!(err.contains("/nonexistent/agent"), "{err}");
    assert!(err.contains("is not a directory"), "{err}");
}

/// A mistake in the files stops every role before anything connects, with exit 78 and every
/// finding as `path:line: error: ...` in the one failure line.
#[tokio::test]
async fn a_folder_with_errors_exits_78_with_every_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    let agent = assistant();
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
        let env = role_env(role, "postgres://u:p@127.0.0.1:1/x", agent.path());
        let err = refused(&env, 78).await;
        for file in ["broken", "worse"] {
            let at = format!("agent/subagents/{file}.md:");
            assert!(err.contains(&at), "{role}: {at} missing from {err}");
        }
        assert!(err.contains(": error: "), "{role}: {err}");
        assert!(
            err.contains("cannot read the agent folder"),
            "{role}: {err}"
        );
        assert!(
            !err.contains("connecting to Postgres"),
            "files are read before anything connects: {err}"
        );
    }
    drop(tmp);
}

/// One agent per process: a folder of several is refused naming them (exit 78), and so is a folder
/// whose card cannot be made.
#[tokio::test]
async fn a_folder_of_two_agents_or_without_a_description_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["one", "two"] {
        let dir = tmp.path().join(format!("agents/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("instructions.md"),
            format!("---\nname: {name}\ndescription: An agent.\n---\nHi.\n"),
        )
        .unwrap();
    }
    let env = valid_env("postgres://u:p@127.0.0.1:1/x", tmp.path());
    let err = refused(&env, 78).await;
    assert!(err.contains("one") && err.contains("two"), "{err}");

    // No description: no card. Only the roles that serve it need one.
    let mute = common::folder_with("---\nname: mute\n---\nHello.\n");
    let env = role_env("control-plane", "postgres://u:p@127.0.0.1:1/x", mute.path());
    let err = refused(&env, 78).await;
    assert!(err.contains("building the agent card"), "{err}");
}

/// Postgres unreachable at boot: a clear error, exit code 69 (so a supervisor retries later), no
/// panic and no password in the output.
#[tokio::test]
async fn boot_fails_fast_when_postgres_is_unreachable() {
    let agent = assistant();
    let env = valid_env(
        "postgres://adam:s3cr3tpassw0rd@127.0.0.1:1/adam",
        agent.path(),
    );
    let mut p = Proc::spawn(&env);
    let status = p.exit_within(Duration::from_secs(60)).await;
    assert_eq!(status.code(), Some(69), "{}", p.logs());
    let fields = failure(&p);
    assert_eq!(fields["code"], 69);
    let chain = fields["error"].as_str().unwrap();
    assert!(chain.contains("connecting to Postgres"), "{chain}");
    let (out, err) = (p.stdout(), p.stderr());
    for text in [&out, &err] {
        assert!(!text.contains("s3cr3tpassw0rd"), "password leaked:\n{text}");
        assert!(!text.contains("panicked"), "{text}");
    }
    assert!(
        out.contains("starting adam-agent") && !out.contains("\"message\":\"listening\""),
        "it starts, logs its configuration, never serves:\n{out}"
    );
    assert!(
        p.line("agent files").is_some(),
        "the files were read first:\n{out}"
    );
}

/// A worker whose folder disagrees with the code (an unknown tool) fails at startup naming it,
/// with exit 78: not in the middle of a run. A flag the deployment gets wrong is a configuration
/// error naming the variable.
#[tokio::test]
async fn a_worker_whose_folder_cannot_be_assembled_exits_78_naming_the_problem() {
    let agent = assistant();
    edit_instructions(&agent, |t| {
        t.replacen("limits:", "tools: [questio]\nlimits:", 1)
    });
    let env = role_env("worker", "postgres://u:p@127.0.0.1:1/x", agent.path());
    let err = refused(&env, 78).await;
    assert!(err.contains("assembling the agent"), "{err}");
    assert!(
        err.contains("questio") && err.contains("did you mean `questions`"),
        "{err}"
    );

    let good = assistant();
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", good.path());
    env.push(pair("MCP_ALLOW_STDIO", "maybe"));
    let err = refused(&env, 78).await;
    assert!(err.contains("MCP_ALLOW_STDIO"), "{err}");
    assert!(!err.contains("connecting to Postgres"), "{err}");
}

// ------------------------------------------------------------ with a database

/// The process serves the card of its folder (URL from `PUBLIC_URL`) and `/healthz`, refuses
/// unauthenticated calls, logs which files it runs, and stops on SIGTERM with exit code 0.
#[tokio::test]
async fn serves_the_card_of_its_folder_and_stops_cleanly_on_sigterm() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let agent = assistant();
    let mut p = Proc::spawn(&valid_env(&db.url(), agent.path()));
    let addr = p.ready().await;
    p.notifying().await;

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    let card_json = common::json_of(&card);
    assert_eq!(card_json["name"], "Assistant", "{card}");
    assert_eq!(card_json["skills"][0]["id"], "conversation", "{card}");
    assert_eq!(card_json["version"], adam_agent::build_version(), "{card}");
    let build = card_json["capabilities"]["extensions"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["uri"] == adam_a2a::BUILD_EXTENSION))
        .unwrap_or_else(|| panic!("the card declares build/v1: {card}"));
    assert!(
        build["params"]["folderDigest"]
            .as_str()
            .is_some_and(|d| d.starts_with("sha256:")),
        "{card}"
    );
    assert!(card.contains(PUBLIC_URL), "{card}");
    let (status, _) = common::raw(addr, "POST", "/", None).await;
    assert_eq!(status, 401, "an unauthenticated call is refused");
    let (status, _) = common::raw(addr, "POST", "/", Some("wrong")).await;
    assert_eq!(status, 401, "a wrong token is refused");

    let files = p.line("agent files").expect("the `agent files` line");
    assert_eq!(files["source"], "folder", "{files}");
    assert_eq!(files["agent"], "assistant", "{files}");
    assert_eq!(files["warnings"], 0, "{files}");
    assert!(
        files["digest"].as_str().unwrap().starts_with("sha256:"),
        "{files}"
    );
    assert!(
        files["path"]
            .as_str()
            .unwrap()
            .contains(agent.path().to_str().unwrap()),
        "{files}"
    );
    let listening = p.line("listening").unwrap();
    assert_eq!(listening["role"], "all", "{listening}");

    p.stop_cleanly().await;
    let out = p.stdout();
    assert!(
        out.contains("shutdown requested") && out.contains("stopped"),
        "{out}"
    );
    db.finish().await;
}

/// `params` of the `usage/v1` entry of the card the process at `addr` serves.
async fn usage_params(addr: SocketAddr) -> Value {
    let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    common::json_of(&card)["capabilities"]["extensions"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["uri"] == adam_a2a::USAGE_EXTENSION))
        .map(|entry| entry["params"].clone())
        .expect("the card lists usage/v1")
}

/// The card says where the agent's commands run (`usage/v1`, `params.sandbox`): nowhere for an
/// agent that may start no program, its own container for one that may. A SQLite file, so it needs
/// no server. A control plane, which reads neither setting, is asserted where one runs.
#[tokio::test]
async fn the_card_declares_where_the_agents_commands_run() {
    let agent = assistant();
    for (allow_stdio, expected) in [
        (false, json!({"sandbox": {"environment": "none"}})),
        (true, json!({"sandbox": {"environment": "local"}})),
    ] {
        let dir = tempfile::tempdir().expect("a directory");
        let url = format!("sqlite://{}", dir.path().join("adam.db").display());
        let mut env = valid_env(&url, agent.path());
        if allow_stdio {
            env.push(pair("MCP_ALLOW_STDIO", "true"));
        }
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        assert_eq!(usage_params(addr).await, expected, "{allow_stdio}");
        p.stop_cleanly().await;
    }
}

/// A folder that declares `references:` starts, and the process says once that it does not serve
/// them: only the coder reads them.
#[tokio::test]
async fn a_folder_that_declares_references_starts_and_says_they_are_not_served() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let agent = common::folder_with(
        "---\nname: reader\ndescription: Reads.\nreferences:\n  - name: design\n    url: https://github.com/acme/design\n    description: Tokens.\n---\nYou read.\n",
    );
    let mut p = Proc::spawn(&valid_env(&db.url(), agent.path()));
    p.ready().await;
    let said = p
        .stdout()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|log| log["level"] == "WARN")
        .filter_map(|log| log["fields"]["message"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert_eq!(
        said.iter()
            .filter(|m| m.contains("declares references"))
            .count(),
        1,
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|m| m.contains("only adam-coder reads them")),
        "{said:?}"
    );
    p.stop_cleanly().await;
    db.finish().await;
}

/// Answers `POST /responses` the way the `mock-assistant` mapping of `dev/wiremock` does: from
/// the two persona lines at the top of the system prompt it is sent. The requests it got are kept.
struct Persona {
    seen: Arc<Cell<Vec<Value>>>,
}

impl Respond for Persona {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.seen.with(|v| v.push(body.clone()));
        let system = body["instructions"].as_str().unwrap_or_default();
        match greeting_for(system) {
            // The agent streams its model calls: a request that asks for a stream gets one.
            Some(greeting) => model_response(request, &text_reply(&greeting)),
            None => ResponseTemplate::new(500).set_body_string("no persona lines"),
        }
    }
}

async fn mount_persona_model() -> (MockServer, Arc<Cell<Vec<Value>>>) {
    let model = MockServer::start().await;
    let seen = Arc::new(Cell::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Persona { seen: seen.clone() })
        .mount(&model)
        .await;
    (model, seen)
}

/// What a streamed response says about the task, if anything: the state and the words of the status of
/// the snapshot the stream starts with, or of a status update.
fn status_of(event: &StreamResponse) -> Option<&TaskStatus> {
    match event {
        StreamResponse::Task(task) => Some(&task.status),
        StreamResponse::StatusUpdate(update) => Some(&update.status),
        _ => None,
    }
}

/// Send `text` to the agent at `addr` over A2A (the official client, streaming) and return the final
/// state of the task and the words of its last status.
///
/// The stream starts with a snapshot of the task, and that snapshot is the whole stream when the run
/// is already over by the time the subscription takes it (a worker in the same process answers a
/// scripted model in milliseconds, so on a loaded machine it can win the race): the state is read
/// from the snapshot as well as from the updates that follow it.
async fn talk(addr: SocketAddr, text: &str) -> (TaskState, String) {
    let client = common::a2a_client(addr, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(Role::User, vec![Part::text(text)]),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let mut state = None;
    let mut words = String::new();
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !state.as_ref().is_some_and(TaskState::is_terminal) {
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(event))) => {
                if let Some(status) = status_of(&event) {
                    if let Some(text) = status.message.as_ref().and_then(|m| m.text()) {
                        words = text.to_owned();
                    }
                    state = Some(status.state.clone());
                }
                seen.push(event);
            }
            other => panic!("the stream ended before the task did: {other:?}\nseen: {seen:#?}"),
        }
    }
    (state.unwrap(), words)
}

/// What the point of the binary is, end to end: a chat folder, a model, a task over A2A, and an
/// answer in role. "hi" is greeted with the name and the one-sentence summary of the folder; a
/// process restarted on an edited copy of the folder says the edited words, with no build; and the
/// model was sent the folder's prompt both times. (The model is scripted by the prompt; what a live
/// model does with it is unverified.)
#[tokio::test]
async fn a_chat_folder_answers_in_role_over_a2a_and_an_edit_changes_it_after_a_restart() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let (model, seen) = mount_persona_model().await;
    let env = |agent: &std::path::Path| {
        let mut env = valid_env(&db.url(), agent);
        env.retain(|(k, _)| k != "MODEL_BASE_URL");
        env.push(pair("MODEL_BASE_URL", model.uri()));
        env
    };

    let agent = chat();
    let mut p = Proc::spawn(&env(agent.path()));
    let addr = p.ready().await;
    let (state, said) = talk(addr, "hi").await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    assert_eq!(said, "Hi! I'm Chat. I talk things through with you.");
    {
        let seen = seen.get();
        assert_eq!(seen.len(), 1, "one model turn: {seen:?}");
        assert_eq!(seen[0]["model"], "test-model");
        let system = seen[0]["instructions"].as_str().unwrap();
        assert!(system.starts_with("Your name is Chat.\n"), "{system}");
        assert!(
            system.contains("You are Chat, a general-purpose assistant"),
            "{system}"
        );
        let tools: Vec<&str> = seen[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            tools,
            [
                "questions",
                "show",
                "ui_catalog",
                "plan_work",
                "plan_check",
                "plan_add",
                "load__group__helpers",
                "current_time"
            ]
        );
    }
    p.stop_cleanly().await;

    // The same database, the same agent name, the edited folder: the restart is the deploy.
    edit_instructions(&agent, |t| {
        t.replacen("display_name: Chat", "display_name: Cody", 1)
            .replacen("  name: Chat", "  name: Cody", 1)
            .replacen(
                "In one sentence: I talk things through with you.",
                "In one sentence: I only fix typos.",
                1,
            )
    });
    let mut p = Proc::spawn(&env(agent.path()));
    let addr = p.ready().await;
    let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(common::json_of(&card)["name"], "Cody", "{card}");
    let (state, said) = talk(addr, "hello").await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    assert_eq!(said, "Hi! I'm Cody. I only fix typos.");
    p.stop_cleanly().await;
    db.finish().await;
}

/// `MAX_PARALLEL_TOOL_CALLS` reaches the agent the process serves: at 1 the model is told nothing
/// about `after_previous` (no property in a schema, no sentence in the instructions), and at 2 every
/// schema has the property and the instructions end with the sentence.
#[tokio::test]
async fn max_parallel_tool_calls_reaches_the_agent_the_process_serves() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let agent = chat();
    for (value, told) in [("1", false), ("2", true)] {
        let (model, seen) = mount_persona_model().await;
        let mut env = valid_env(&db.url(), agent.path());
        env.retain(|(k, _)| k != "MODEL_BASE_URL");
        env.push(pair("MODEL_BASE_URL", model.uri()));
        env.push(pair("MAX_PARALLEL_TOOL_CALLS", value));
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        let (state, said) = talk(addr, "hi").await;
        assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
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
                "{value}: {system}"
            );
        }
        p.stop_cleanly().await;
    }
    db.finish().await;
}

/// A folder with one local subagent, so its root has the session tools, and `root_limits` in the
/// root's `limits:`.
fn sessions_folder(root_limits: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent/subagents")).unwrap();
    std::fs::write(
        dir.path().join("agent/instructions.md"),
        format!(
            "---\nname: chat\ndescription: Chats.\ntools: []\nlimits: {{ {root_limits} }}\n---\nHello.\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("agent/subagents/helper.md"),
        "---\ndescription: Helps.\n---\nYour name is Helper.\nIn one sentence: I help with small jobs.\n",
    )
    .unwrap();
    dir
}

/// `SESSION_*` and the root's `limits` reach the agent the process serves: the deployment's values
/// stand, the file lowers one and cannot raise another (with a warning), and every role reads them.
#[tokio::test]
async fn session_settings_reach_the_agent_the_process_serves() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let folder = sessions_folder("max_open_sessions: 50, max_working_sessions: 2");
    for role in ["all", "control-plane"] {
        let mut env = role_env(role, &db.url(), folder.path());
        env.push(pair("SESSION_MAX_OPEN", "8"));
        env.push(pair("SESSION_MAX_WORKING", "3"));
        env.push(pair("SESSION_MAX_ROUNDS", "10"));
        env.push(pair("SESSION_IDLE_DAYS", "2"));
        let mut p = Proc::spawn(&env);
        let addr = p.ready().await;
        let line = p.line("session limits").unwrap_or_else(|| {
            panic!("{role}: the `session limits` line\n{}", p.logs());
        });
        assert_eq!(
            line["max_open"], 8,
            "{role}: the file's 50 does not raise 8: {line}"
        );
        assert_eq!(line["max_working"], 2, "{role}: the file lowers 3: {line}");
        assert_eq!(line["max_rounds"], 10, "{role}: {line}");
        assert_eq!(line["idle_days"], 2, "{role}: {line}");
        // The card lists the helper with the effective `maxOpen`, from the same limits, and the
        // options it takes with their bounds (the contract's `agents[].config`, ANR-227).
        let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
        let entry = child_sessions_entry(&common::json_of(&card)).expect("the entry");
        let mut named = entry.clone();
        named["agents"][0]
            .as_object_mut()
            .expect("a helper")
            .remove("config");
        assert_eq!(
            named,
            serde_json::json!({
                "agents": [{"name": "helper", "description": "Helps."}],
                "maxOpen": 8
            }),
            "{role}: {card}"
        );
        let config = &entry["agents"][0]["config"];
        assert!(
            config["maxTurns"]["min"].is_u64() && config["maxRounds"]["min"].is_u64(),
            "{role}: the helper says which options it takes: {entry}"
        );
        if role == "all" {
            let warned = p
                .stdout()
                .lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .any(|l| {
                    l["fields"]["message"].as_str().is_some_and(|m| {
                        m.starts_with("a `limits` entry is more than the deployment allows")
                    }) && l["fields"]["key"] == "max_open_sessions"
                });
            assert!(warned, "{}", p.logs());
        }
        p.stop_cleanly().await;
    }
    db.finish().await;
}

/// The params of the `child-sessions/v1` entry of a served card, if it lists one.
fn child_sessions_entry(card: &Value) -> Option<Value> {
    const URI: &str = adam_a2a::CHILD_SESSIONS_EXTENSION;
    card["capabilities"]["extensions"]
        .as_array()?
        .iter()
        .find(|e| e["uri"] == URI)
        .map(|e| e["params"].clone())
}

/// A folder without a subagent has one helper to open a session on, `general`, a copy of itself
/// (ADR 0115): the card lists it on either role that serves A2A, and nothing else.
#[tokio::test]
async fn a_folder_without_subagents_lists_general_as_its_one_helper() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let agent = chat();
    for role in ["all", "control-plane"] {
        let mut p = Proc::spawn(&role_env(role, &db.url(), agent.path()));
        let addr = p.ready().await;
        let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
        let entry = child_sessions_entry(&common::json_of(&card)).expect(role);
        let names: Vec<&str> = entry["agents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["general"], "{role}");
        p.stop_cleanly().await;
    }
    db.finish().await;
}

/// A person's session, started on a control plane and worked by a worker in another process: the
/// round is a task of a child context, a second message continues the conversation, a close ends
/// it, and a client that did not activate the extension is refused. Then the same in one process.
#[tokio::test]
async fn a_session_started_on_a_control_plane_is_worked_by_a_worker_process() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let folder = sessions_folder("max_open_sessions: 8");
    let (model, seen) = mount_persona_model().await;

    // Two processes: the control plane never builds the helper, the worker never serves A2A.
    let mut front = Proc::spawn(&role_env("control-plane", &db.url(), folder.path()));
    let addr = front.ready().await;
    let mut worker_env = role_env("worker", &db.url(), folder.path());
    worker_env.retain(|(k, _)| k != "MODEL_BASE_URL");
    worker_env.push(pair("MODEL_BASE_URL", model.uri()));
    let mut worker = Proc::spawn(&worker_env);
    worker.ready().await;
    front.notifying().await;
    worker.notifying().await;
    person_session(addr, &seen).await;
    worker.stop_cleanly().await;
    front.stop_cleanly().await;

    // One process, every role.
    let mut env = role_env("all", &db.url(), folder.path());
    env.retain(|(k, _)| k != "MODEL_BASE_URL");
    env.push(pair("MODEL_BASE_URL", model.uri()));
    let mut all = Proc::spawn(&env);
    let addr = all.ready().await;
    seen.with(|state| state.clear());
    person_session(addr, &seen).await;
    all.stop_cleanly().await;
    db.finish().await;
}

/// The requests of `child-sessions/v1` that a person makes of the agent at `addr`.
async fn person_session(addr: SocketAddr, seen: &Arc<Cell<Vec<Value>>>) {
    use a2a::{GetTaskRequest, SendMessageResponse};
    const URI: &str = adam_a2a::CHILD_SESSIONS_EXTENSION;
    let activated = common::a2a_client_activating(addr, A2A_TOKEN, URI).await;
    let plain = common::a2a_client(addr, A2A_TOKEN).await;
    let say = |text: &str, context: Option<&str>, extension: Value| {
        let mut message = Message::new(Role::User, vec![Part::text(text)]);
        message.context_id = context.map(str::to_owned);
        message.metadata = Some(std::collections::HashMap::from([(
            URI.to_owned(),
            extension,
        )]));
        SendMessageRequest {
            message,
            configuration: None,
            metadata: None,
            tenant: None,
        }
    };
    let task_of = |response: SendMessageResponse| match response {
        SendMessageResponse::Task(task) => task,
        other => panic!("a task was expected: {other:?}"),
    };
    let until_completed = |id: String| {
        let activated = &activated;
        async move {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let task = activated
                    .get_task(&GetTaskRequest {
                        id: id.clone(),
                        history_length: None,
                        tenant: None,
                    })
                    .await
                    .unwrap();
                if task.status.state == TaskState::Completed {
                    return task;
                }
                assert!(
                    Instant::now() < deadline,
                    "round {id} did not complete: {task:?}"
                );
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    };
    let object = |task: &a2a::Task| task.metadata.as_ref().and_then(|m| m.get(URI)).cloned();

    // 1. Start: round 1, in a child context of the person's own context.
    let start = task_of(
        activated
            .send_message(&say(
                "hello helper",
                Some("ctx-1"),
                serde_json::json!({"start": {"agent": "helper", "description": "Help me", "keepOpen": true}}),
            ))
            .await
            .expect("the start is served"),
    );
    let object_1 = object(&start).expect("the round object");
    // The client reads every JSON number as a float.
    assert_eq!(object_1["round"].as_f64(), Some(1.0), "{object_1}");
    assert_eq!(object_1["agent"], "helper", "{object_1}");
    assert!(
        start.context_id.starts_with("ctx-1/s/"),
        "{}",
        start.context_id
    );

    // 2. The worker steps it; the session is idle (kept open).
    let done = until_completed(start.id.clone()).await;
    assert_eq!(object(&done).unwrap()["state"], "idle");
    let reply = done
        .status
        .message
        .as_ref()
        .and_then(|m| m.text())
        .unwrap_or_default();
    assert_eq!(reply, "Hi! I'm Helper. I help with small jobs.");

    // 3. A message to the session is round 2, and the model saw round 1.
    let second = task_of(
        activated
            .send_message(&say(
                "and again",
                Some(&start.context_id),
                serde_json::json!({}),
            ))
            .await
            .expect("the message is served"),
    );
    assert_ne!(second.id, start.id);
    until_completed(second.id.clone()).await;
    let last = seen.read(|state| state.last().cloned().expect("a model request"));
    assert!(
        last.to_string().contains("hello helper"),
        "round 2 carries round 1: {last}"
    );

    // 4. Closing ends it; a later message is refused.
    let closed = task_of(
        activated
            .send_message(&say(
                "done",
                Some(&start.context_id),
                serde_json::json!({"close": {"cancel": false}}),
            ))
            .await
            .expect("the close is served"),
    );
    until_completed(closed.id).await;
    let refused = activated
        .send_message(&say(
            "too late",
            Some(&start.context_id),
            serde_json::json!({}),
        ))
        .await
        .unwrap_err();
    assert_eq!(
        refused.code,
        a2a::error_code::UNSUPPORTED_OPERATION,
        "a closed session takes no message: {refused:?}"
    );

    // 5. A client that did not activate the extension cannot talk to a session.
    let refused = plain
        .send_message(&say(
            "hello",
            Some(&start.context_id),
            serde_json::json!({}),
        ))
        .await
        .unwrap_err();
    assert_eq!(
        refused.code,
        a2a::error_code::INVALID_PARAMS,
        "a child context needs the extension: {refused:?}"
    );
}

/// A bad `SESSION_*` value stops every role (exit 78) and names the variable; nothing connects.
#[tokio::test]
async fn a_bad_session_setting_exits_78_for_every_role() {
    let folder = sessions_folder("max_session_rounds: 5");
    for role in ["all", "control-plane", "worker"] {
        for (name, bad) in [
            ("SESSION_IDLE_DAYS", "0"),
            ("SESSION_MAX_OPEN", "101"),
            ("SESSION_MAX_WORKING", "33"),
            ("SESSION_MAX_ROUNDS", "1"),
        ] {
            let mut env = role_env(role, "postgres://u:p@127.0.0.1:1/x", folder.path());
            env.push(pair(name, bad));
            let err = refused(&env, 78).await;
            assert!(err.contains(name), "{role} {name}={bad}: {err}");
            assert!(
                !err.contains("connecting to Postgres"),
                "{role}: stops before anything connects:\n{err}"
            );
        }
    }
}

/// A control plane serves the card of the folder and starts runs with no model, no MCP flag and
/// nothing else a worker needs; a worker in another process steps the run, serves only `/healthz`,
/// and needs no front variable. They meet in the database.
#[tokio::test]
async fn a_control_plane_and_a_worker_process_complete_a_task_over_one_database() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let (model, _seen) = mount_persona_model().await;
    let agent = chat();

    let mut front = Proc::spawn(&role_env("control-plane", &db.url(), agent.path()));
    let front_addr = front.ready().await;
    front.notifying().await;
    let front_out = front.stdout();
    assert!(
        !front_out.contains("model_base_url"),
        "the control plane logged model configuration:\n{front_out}"
    );
    let (_, card) = common::raw(front_addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(common::json_of(&card)["name"], "Chat", "{card}");
    // A control plane reads neither the MCP policy nor the hooks, so it declares no sandbox.
    assert_eq!(usage_params(front_addr).await, Value::Null);

    let client = common::a2a_client(front_addr, A2A_TOKEN).await;
    let mut stream = client
        .send_streaming_message(&SendMessageRequest {
            message: Message::new(Role::User, vec![Part::text("hi")]),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let Some(Ok(StreamResponse::Task(task))) = stream.next().await else {
        panic!("the first event is the task\n{}", front.logs());
    };
    assert_eq!(task.status.state, TaskState::Submitted);

    // A worker joins, without the front's variables.
    let mut worker_env = role_env("worker", &db.url(), agent.path());
    worker_env.retain(|(k, _)| k != "MODEL_BASE_URL");
    worker_env.push(pair("MODEL_BASE_URL", model.uri()));
    let mut worker = Proc::spawn(&worker_env);
    let worker_addr = worker.ready().await;
    worker.notifying().await;
    for (m, p) in [("GET", "/.well-known/agent-card.json"), ("POST", "/")] {
        let (status, body) = common::raw(worker_addr, m, p, None).await;
        assert_eq!(status, 404, "a worker has no A2A: {m} {p}: {body}");
    }

    // The control plane's stream reports what the worker did.
    let mut last = None;
    let mut words = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !last.as_ref().is_some_and(TaskState::is_terminal) {
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(event))) => {
                if let Some(status) = status_of(&event) {
                    if let Some(text) = status.message.as_ref().and_then(|m| m.text()) {
                        words = text.to_owned();
                    }
                    last = Some(status.state.clone());
                }
            }
            other => panic!(
                "the stream ended before the task did: {other:?}\n{}\n{}",
                front.logs(),
                worker.logs()
            ),
        }
    }
    assert_eq!(last, Some(TaskState::Completed));
    assert_eq!(words, "Hi! I'm Chat. I talk things through with you.");

    worker.stop_cleanly().await;
    front.stop_cleanly().await;
    db.finish().await;
}

/// `mcp.json` in the folder: a worker connects the servers it names at startup (with the token from
/// the environment in the header) before it serves, never logs the token, and stops on SIGTERM
/// with exit code 0. A control plane steps no run, so it connects none (the server it names is
/// down and it starts).
#[tokio::test]
async fn a_worker_connects_the_mcp_servers_of_its_folder_and_a_control_plane_does_not() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let server = adam_mcp_testkit::TestHttpServer::start(Some(MCP_TOKEN)).await;
    let agent = chat();
    write_mcp_json(&agent, &server.url());

    let mut env = role_env("worker", &db.url(), agent.path());
    env.push(pair("TEST_MCP_TOKEN", MCP_TOKEN));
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
            .all(|a| a == &format!("Bearer {MCP_TOKEN}")),
        "{:?}",
        server.authorizations()
    );
    assert!(
        !p.logs().contains(MCP_TOKEN),
        "the token is not logged:\n{}",
        p.logs()
    );
    p.stop_cleanly().await;

    let down = chat();
    write_mcp_json(&down, "http://127.0.0.1:1/mcp");
    let mut p = Proc::spawn(&role_env("control-plane", &db.url(), down.path()));
    p.ready().await;
    p.stop_cleanly().await;
    db.finish().await;
}

/// Answers `POST /responses` like the stack's `mock-researcher` model: a request that holds no
/// tool result calls `search__web_search` with the person's words as the query, and one that holds the
/// result answers with the first link in it.
struct Researcher {
    seen: Arc<Cell<Vec<Value>>>,
}

impl Respond for Researcher {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.seen.with(|v| v.push(body.clone()));
        let items = body["input"].as_array().cloned().unwrap_or_default();
        let result = items
            .iter()
            .rev()
            .find(|m| m["type"] == "function_call_output")
            .and_then(|m| m["output"].as_str());
        let reply = match result {
            Some(result) => {
                let link = result
                    .split_whitespace()
                    .find(|w| w.starts_with("https://"))
                    .unwrap_or("none");
                text_reply(&format!(
                    "I searched the web for you. The best source I found is {link}."
                ))
            }
            None => {
                let query = items
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or_default();
                tool_reply(
                    "researcher-call-1",
                    "search__web_search",
                    serde_json::json!({"query": query}),
                )
            }
        };
        model_response(request, &reply)
    }
}

/// A researcher end to end, as the stack runs it: the process connects a **stateless** web-search MCP
/// server at startup (the token from the environment, in the header), a task over A2A makes the model
/// call `search__web_search`, the results come back, and the task completes with the source the
/// model names. The researcher's own persona is served on its card.
#[tokio::test]
async fn a_researcher_answers_with_its_source_through_a_stateless_mcp_server() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let search = SearchServer::start(Some(MCP_TOKEN)).await;
    let agent = researcher(&search.url());
    let model = MockServer::start().await;
    let seen = Arc::new(Cell::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Researcher { seen: seen.clone() })
        .mount(&model)
        .await;

    let mut env = valid_env(&db.url(), agent.path());
    env.retain(|(k, _)| k != "MODEL_BASE_URL");
    env.push(pair("MODEL_BASE_URL", model.uri()));
    env.push(pair("SEARCH_TOKEN", MCP_TOKEN));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    assert_eq!(
        search.initializations(),
        1,
        "connected at startup:\n{}",
        p.logs()
    );

    let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    let card = common::json_of(&card);
    assert_eq!(card["name"], "Researcher");
    assert_eq!(card["skills"][0]["id"], "web-research");
    assert_eq!(
        card["skills"][0]["tags"],
        serde_json::json!(["search", "sources"])
    );

    let (state, said) = talk(addr, "rust async").await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    assert_eq!(
        said,
        "I searched the web for you. The best source I found is https://example.org/mock-search/1."
    );
    assert_eq!(search.calls(), [serde_json::json!({"query": "rust async"})]);
    assert!(
        search
            .authorizations()
            .iter()
            .all(|a| a == &format!("Bearer {MCP_TOKEN}")),
        "{:?}",
        search.authorizations()
    );
    {
        let seen = seen.get();
        assert_eq!(seen.len(), 2, "a turn for the call, a turn for the answer");
        let tools: Vec<&str> = seen[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            tools,
            [
                "questions",
                "show",
                "ui_catalog",
                "plan_work",
                "plan_check",
                "plan_add",
                "search__web_search",
                // L1 is on by default for an agent that is not a chat (its folder says `off`).
                "load__group__memory",
                "read_output",
                "load__group__helpers",
                "current_time"
            ]
        );
    }
    assert!(
        !p.logs().contains(MCP_TOKEN),
        "the token is not logged:\n{}",
        p.logs()
    );
    p.stop_cleanly().await;
    db.finish().await;
}

/// What a worker cannot connect stops it at startup with the exit code of the cause: a server that
/// is down is 69 (a supervisor retries), a local process the deployment does not allow, a variable
/// nobody set and a `${VAR}` in a URL are 78. The failure line names which variables decide, and
/// never the value of one.
#[tokio::test]
async fn an_mcp_server_that_cannot_be_connected_stops_the_worker_with_the_code_of_the_cause() {
    let Some(db) = TestDb::create().await else {
        return;
    };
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
        let agent = chat();
        std::fs::write(agent.path().join("agent/mcp.json"), mcp_json).unwrap();
        let mut env = role_env("worker", &db.url(), agent.path());
        if !url.is_empty() {
            env.push(pair("TEST_MCP_URL", url));
        }
        let err = refused(&env, code).await;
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

    // With `MCP_ALLOW_URL_VARS` the same `${VAR}` in a url is read, and the server is found.
    let server = adam_mcp_testkit::TestHttpServer::start(None).await;
    let agent = chat();
    std::fs::write(
        agent.path().join("agent/mcp.json"),
        r#"{"mcpServers": {"x": {"type": "http", "url": "${TEST_MCP_URL}", "tools": ["echo"]}}}"#,
    )
    .unwrap();
    let mut env = role_env("worker", &db.url(), agent.path());
    env.push(pair("TEST_MCP_URL", server.url()));
    env.push(pair("MCP_ALLOW_URL_VARS", "true"));
    let mut p = Proc::spawn(&env);
    p.ready().await;
    assert!(server.initializations() >= 1, "{}", p.logs());
    p.stop_cleanly().await;
    db.finish().await;
}

/// Writes `agent/mcp.json` for the folder `agent`: one server `test` at `url`, taking its token from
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

/// `adam-agent export` end to end, over SQLite and with no other service: a chat folder serves one
/// task, the process stops, and the export, given only `DATABASE_URL`, `ADAM_AGENT_DIR` and
/// `EXPORT_PSEUDONYM_KEY` (no model, no A2A token, no `PUBLIC_URL`), writes that run as one record
/// to its file, owner-only, with the person's words, the answer, the A2A token the person pasted
/// scrubbed, and a pseudonym for the run's id. Its log is on stderr, its summary one line; the same
/// key gives the same pseudonyms. A wrong command line is exit 64, an empty key exit 78.
#[tokio::test]
async fn export_writes_the_runs_of_the_folder_as_records() {
    let (model, _seen) = mount_persona_model().await;
    let dir = tempfile::tempdir().unwrap();
    let database_url = format!("sqlite://{}", dir.path().join("adam.sqlite").display());
    let agent = chat();
    let mut env = valid_env(&database_url, agent.path());
    env.retain(|(k, _)| k != "MODEL_BASE_URL");
    env.push(pair("MODEL_BASE_URL", model.uri()));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let (state, said) = talk(addr, &format!("hi, my token is {A2A_TOKEN}")).await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    p.stop_cleanly().await;

    let out = dir.path().join("runs.jsonl");
    let export_env = |key: &str| {
        vec![
            pair("DATABASE_URL", database_url.clone()),
            pair("ADAM_AGENT_DIR", agent.path().to_string_lossy()),
            pair("EXPORT_PSEUDONYM_KEY", key),
            // Named like a secret: what the person pasted is known to the scrub.
            pair("A2A_BEARER_TOKENS", A2A_TOKEN),
        ]
    };
    let run_export = |env: Vec<(String, String)>, args: Vec<String>| async move {
        Command::new(env!("CARGO_BIN_EXE_adam-agent"))
            .arg("export")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .envs(env)
            .stdin(Stdio::null())
            .output()
            .await
            .expect("adam-agent export runs")
    };
    let args = vec![
        "--out".to_owned(),
        out.display().to_string(),
        "--status".to_owned(),
        "all".to_owned(),
    ];
    let done = run_export(export_env("k1"), args.clone()).await;
    let stderr = String::from_utf8_lossy(&done.stderr);
    assert_eq!(done.status.code(), Some(0), "{stderr}");
    assert!(done.stdout.is_empty(), "nothing on stdout with --out");
    let summary = stderr
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|l| l["fields"]["message"] == "export finished")
        .unwrap_or_else(|| panic!("no summary line:\n{stderr}"));
    assert_eq!(summary["fields"]["written"], 1, "{stderr}");

    let text = std::fs::read_to_string(&out).unwrap();
    let records: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(records.len(), 1, "{text}");
    let record = &records[0];
    assert_eq!(record["schema"], "adam.export/v1");
    assert_eq!(record["agent"], "chat");
    assert_eq!(record["status"], "done");
    assert!(!text.contains(A2A_TOKEN), "the token was scrubbed: {text}");
    assert!(text.contains("hi, my token is"), "{text}");
    assert!(text.contains("Hi! I'm Chat."), "{text}");
    let id = record["id"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 32, "a pseudonym: {id}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&out).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // To stdout this time, under the same key: the same pseudonym.
    let again = run_export(export_env("k1"), vec!["--status=all".to_owned()]).await;
    assert_eq!(again.status.code(), Some(0));
    let again: Value = serde_json::from_slice(&again.stdout).expect("one record on stdout");
    assert_eq!(again["id"], id.as_str());

    let usage = run_export(export_env("k1"), vec!["--bogus".to_owned()]).await;
    assert_eq!(usage.status.code(), Some(64));
    let empty_key = run_export(export_env(""), Vec::new()).await;
    assert_eq!(empty_key.status.code(), Some(78));
}

// ------------------------------------------------------------------- the model wire (ADR 0097)

/// `MODEL_WIRE` is read before anything is opened: a word that is no wire, a setting of another
/// wire (`MODEL_ANTHROPIC_*` off the Messages wire, `MODEL_ECHO_REASONING` on it) are configuration
/// problems, exit 78, naming the variable.
#[tokio::test]
async fn an_unbuilt_or_unknown_model_wire_exits_78_before_anything_starts() {
    let agent = assistant();
    for (word, says) in [("grpc", "must be")] {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", agent.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        env.push(pair("MODEL_WIRE", word));
        let err = refused(&env, 78).await;
        assert!(err.contains("MODEL_WIRE") && err.contains(says), "{err}");
        assert!(!err.contains("connecting to Postgres"), "{err}");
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
            "MODEL_ANTHROPIC_VERSION",
            "2023-06-01",
            "only fits MODEL_WIRE=anthropic",
        ),
    ] {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", agent.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        env.push(pair("MODEL_WIRE", wire));
        env.push(pair(name, value));
        let err = refused(&env, 78).await;
        assert!(
            err.contains(name) && err.contains(says),
            "{wire} {name}: {err}"
        );
    }
    // A setting that only fits the chat wire is refused on the default wire, never ignored.
    let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", agent.path());
    env.retain(|(k, _)| k != "MODEL_WIRE");
    env.push(pair("MODEL_ECHO_REASONING", "reasoning_content"));
    let err = refused(&env, 78).await;
    assert!(
        err.contains("MODEL_ECHO_REASONING") && err.contains("MODEL_WIRE=chat"),
        "{err}"
    );
}

/// `MODEL_PROVIDER` (ADR 0098, slice D6): a word that is no provider, and a provider held to a wire
/// or a mechanism it does not offer (DeepInfra on the default Responses wire), exit 78 naming the
/// variable, before anything starts.
#[tokio::test]
async fn an_unknown_provider_or_one_that_lacks_the_wire_exits_78() {
    let agent = assistant();
    for (extra, says) in [
        (vec![("MODEL_PROVIDER", "openai")], "must be"),
        (
            vec![("MODEL_PROVIDER", "deepinfra")],
            "declared to speak the `chat` wire, not `responses`",
        ),
        (
            vec![("MODEL_PROVIDER", "deepinfra"), ("MODEL_WIRE", "responses")],
            "declared to speak the `chat` wire, not `responses`",
        ),
        (
            vec![("MODEL_PROVIDER", "openrouter"), ("MODEL_BATCH", "true")],
            "its own API",
        ),
    ] {
        let mut env = valid_env("postgres://u:p@127.0.0.1:1/x", agent.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        env.extend(extra.iter().map(|(k, v)| pair(k, *v)));
        let err = refused(&env, 78).await;
        assert!(
            err.contains("MODEL_PROVIDER") && err.contains(says),
            "{extra:?}: {err}"
        );
        assert!(!err.contains("connecting to Postgres"), "{err}");
    }
}

/// The process starts on each wire, and with none set (which is `responses`).
#[tokio::test]
async fn the_process_starts_on_each_model_wire_and_on_none() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let agent = assistant();
    for wire in [Some("responses"), Some("chat"), Some("anthropic"), None] {
        let mut env = valid_env(&db.url(), agent.path());
        env.retain(|(k, _)| k != "MODEL_WIRE");
        if let Some(wire) = wire {
            env.push(pair("MODEL_WIRE", wire));
        }
        let mut p = Proc::spawn(&env);
        p.ready().await;
        p.stop_cleanly().await;
    }
    db.finish().await;
}

/// A Responses run, end to end: no `MODEL_WIRE`, a gateway that only answers `POST /responses`, a
/// task over A2A that completes with the persona's words, and the request the gateway got was a
/// Responses request (kept at the provider, `store: true`, since the call is interactive, and with
/// nothing to chain to on the first turn; the system as `instructions`, no chat members).
#[tokio::test]
async fn a_run_on_the_default_wire_talks_responses_to_the_gateway() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let model = MockServer::start().await;
    let seen = Arc::new(Cell::new(Vec::<Value>::new()));
    struct Answer(Arc<Cell<Vec<Value>>>);
    impl Respond for Answer {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            self.0.with(|seen| seen.push(body.clone()));
            let system = body["instructions"].as_str().unwrap_or_default();
            match greeting_for(system) {
                Some(g) => model_response(request, &text_reply(&g)),
                None => ResponseTemplate::new(500).set_body_string("no persona lines"),
            }
        }
    }
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Answer(seen.clone()))
        .mount(&model)
        .await;
    let agent = chat();
    let mut env = valid_env(&db.url(), agent.path());
    env.retain(|(k, _)| k != "MODEL_WIRE" && k != "MODEL_BASE_URL");
    env.push(pair("MODEL_BASE_URL", model.uri()));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let (state, said) = talk(addr, "hi").await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    assert_eq!(said, "Hi! I'm Chat. I talk things through with you.");
    {
        let seen = seen.get();
        assert_eq!(seen.len(), 1, "one model turn: {seen:?}");
        assert_eq!(seen[0]["model"], "test-model");
        assert_eq!(seen[0]["store"], true, "{}", seen[0]);
        assert!(seen[0].get("previous_response_id").is_none(), "{}", seen[0]);
        assert!(seen[0]["input"].is_array() && seen[0].get("messages").is_none());
        assert!(
            seen[0]["instructions"]
                .as_str()
                .unwrap()
                .starts_with("Your name is Chat.\n")
        );
        assert_eq!(seen[0]["tools"][0]["type"], "function");
        assert_eq!(seen[0]["tools"][0]["name"], "questions", "{}", seen[0]);
    }
    p.stop_cleanly().await;
    db.finish().await;
}

/// A Messages run, end to end: `MODEL_WIRE=anthropic` with a gateway prefix in the base URL, a
/// gateway that only answers `POST /anthropic/v1/messages` for the key in `x-api-key` (and the
/// version header), a task over A2A that completes with the persona's words, and a request in the
/// Messages shape (`system`, `messages`, `max_tokens`, no chat or Responses members).
#[tokio::test]
async fn a_run_on_the_anthropic_wire_talks_messages_to_the_gateway() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let model = MockServer::start().await;
    let seen = Arc::new(Cell::new(Vec::<Value>::new()));
    struct Answer(Arc<Cell<Vec<Value>>>);
    impl Respond for Answer {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            self.0.with(|seen| seen.push(body.clone()));
            let system = body["system"]
                .as_str()
                .or_else(|| body["system"][0]["text"].as_str())
                .unwrap_or_default();
            match greeting_for(system) {
                Some(g) => common::messages_response(request, &common::messages_text_reply(&g)),
                None => ResponseTemplate::new(500).set_body_string("no persona lines"),
            }
        }
    }
    Mock::given(method("POST"))
        .and(path("/anthropic/v1/messages"))
        .and(header("x-api-key", "test-key"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(Answer(seen.clone()))
        .mount(&model)
        .await;
    let agent = chat();
    let mut env = valid_env(&db.url(), agent.path());
    env.retain(|(k, _)| k != "MODEL_WIRE" && k != "MODEL_BASE_URL" && k != "MODEL_API_KEY");
    env.push(pair("MODEL_WIRE", "anthropic"));
    env.push(pair(
        "MODEL_BASE_URL",
        format!("{}/anthropic/v1", model.uri()),
    ));
    env.push(pair("MODEL_API_KEY", "test-key"));
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let (state, said) = talk(addr, "hi").await;
    assert_eq!(state, TaskState::Completed, "{said}\n{}", p.logs());
    assert_eq!(said, "Hi! I'm Chat. I talk things through with you.");
    {
        let seen = seen.get();
        assert_eq!(seen.len(), 1, "one model turn: {seen:?}");
        assert_eq!(seen[0]["model"], "test-model");
        assert!(
            seen[0]["max_tokens"].as_u64().is_some_and(|n| n > 0),
            "{}",
            seen[0]
        );
        assert!(seen[0]["messages"].is_array(), "{}", seen[0]);
        assert!(seen[0].get("input").is_none() && seen[0].get("store").is_none());
        assert_eq!(seen[0]["tools"][0]["name"], "questions", "{}", seen[0]);
        assert!(
            seen[0]["tools"][0]["input_schema"].is_object(),
            "{}",
            seen[0]
        );
    }
    p.stop_cleanly().await;
    db.finish().await;
}

/// A model that records one problem in the memory: it loads the tools, calls `si_record`, and answers.
struct Learner;

impl Respond for Learner {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let answered = body["input"].as_array().map_or(0, |items| {
            let output = |item: &&Value| item["type"] == "function_call_output";
            items.iter().filter(output).count()
        });
        let reply = match answered {
            0 => tool_reply("c1", "load__group__memory", json!({})),
            1 => tool_reply(
                "c2",
                "si_record",
                json!({
                    "root_cause": "the lockfile was stale",
                    "remedy": "regenerate it",
                    "predicted": "the build passes",
                }),
            ),
            _ => text_reply("Noted."),
        };
        model_response(request, &reply)
    }
}

/// `A2A_MEMORY`, end to end (`memory/v1`): what a run learned with a person is listed to that person,
/// with the conversation they had, and to nobody else; and it is gone once they forget it. The memory
/// is a real folder and a real PostgreSQL L2 with its evidence.
#[tokio::test]
async fn a_person_sees_and_forgets_what_the_agent_learned_with_them() {
    use a2a::SendMessageResponse;
    use adam_a2a::{IDENTITY_EXTENSION, MEMORY_EXTENSION};
    use adam_person::testkit::{Minter, claims};
    const ISS: &str = "https://orchestrator.example.test";
    const AUD: &str = "https://scribe.example.test";

    let Some(db) = TestDb::create().await else {
        return;
    };
    let minter = Minter::new("k1", [7; 32]);
    let services = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/jwks.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(minter.key_set().to_jwks().to_string()),
        )
        .mount(&services)
        .await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Learner)
        .mount(&services)
        .await;

    let agent = common::folder_with(
        "---\nname: scribe\ndescription: Writes things down.\n---\nYou write things down.\n",
    );
    let memory = tempfile::tempdir().unwrap();
    let mut env = valid_env(&db.url(), agent.path());
    env.retain(|(k, _)| k != "MODEL_BASE_URL");
    env.extend([
        pair("MODEL_BASE_URL", services.uri()),
        pair("SI_MEMORY_DIR", memory.path().to_string_lossy()),
        pair("MEMORY_URL", db.url()),
        pair("PERSON_MODE", "required"),
        pair("PERSON_ISSUER", ISS),
        pair("PERSON_AUDIENCE", AUD),
        pair("PERSON_JWKS_URL", format!("{}/jwks.json", services.uri())),
        pair("A2A_MEMORY", "true"),
    ]);
    let mut p = Proc::spawn(&env);
    let addr = p.ready().await;
    let (_, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert!(card.contains(MEMORY_EXTENSION), "{card}");

    let both = format!("{MEMORY_EXTENSION}, {IDENTITY_EXTENSION}");
    let client = common::a2a_client_activating(addr, A2A_TOKEN, &both).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let now = i64::try_from(now.as_secs()).unwrap();
    let send_in = async |person: &str, project: Value, context: &str, call: Option<Value>| {
        let mut message = Message::new(Role::User, vec![Part::text("Fix the build.")]);
        message.context_id = Some(context.to_owned());
        let mut claims = claims(ISS, AUD, person, "thread-1", &message.message_id, now, 300);
        claims.project = serde_json::from_value(project).unwrap();
        let mut metadata = std::collections::HashMap::from([(
            IDENTITY_EXTENSION.to_owned(),
            json!({"assertion": minter.mint(&claims)}),
        )]);
        metadata.extend(call.map(|call| (MEMORY_EXTENSION.to_owned(), call)));
        message.metadata = Some(metadata);
        let request = SendMessageRequest {
            message,
            configuration: None,
            metadata: None,
            tenant: None,
        };
        match client.send_message(&request).await {
            Ok(SendMessageResponse::Task(task)) => task,
            other => panic!("a task was expected: {other:?}\n{}", p.logs()),
        }
    };
    let send = async |person: &str, context: &str, call: Option<Value>| {
        send_in(person, Value::Null, context, call).await
    };
    let ask_in = async |person: &str, project: Value, call: Value| {
        let task = send_in(person, project, "the-memory-page", Some(call)).await;
        serde_json::to_value(&task.artifacts.unwrap()[0].parts[0]).unwrap()["data"].clone()
    };
    let ask = async |person: &str, call: Value| {
        let task = send(person, "the-memory-page", Some(call)).await;
        serde_json::to_value(&task.artifacts.unwrap()[0].parts[0]).unwrap()["data"].clone()
    };
    let places = json!({"op": "places"});
    let place = json!({"kind": "agent", "id": "scribe"});

    send("ada", "ctx-1", None).await;
    let deadline = Instant::now() + Duration::from_secs(60);
    while ask("ada", places.clone()).await["places"] == json!([]) {
        assert!(
            Instant::now() < deadline,
            "nothing was learned\n{}",
            p.logs()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let found = ask("ada", places.clone()).await;
    assert_eq!(found["places"][0]["place"], place, "{found}");
    let page = ask("ada", json!({"op": "list", "place": place})).await;
    let entry = &page["entries"][0];
    assert_eq!(entry["rootCause"], "the lockfile was stale", "{page}");
    assert_eq!(entry["tier"], "local");
    assert_eq!(entry["sources"][0]["conversation"], "ctx-1", "{page}");
    let kept_in_the_folder = || {
        let found = std::process::Command::new("grep")
            .args(["-rq", "the lockfile was stale"])
            .arg(memory.path())
            .status();
        found.unwrap().success()
    };
    assert!(kept_in_the_folder(), "the test looks in the right folder");
    // What one agent learned with ada is nothing of ben's, and his forget touches nothing of hers.
    let forget = json!({"op": "forget", "place": place, "id": entry["id"]});
    let bens = ask("ben", json!({"op": "list", "place": place})).await;
    assert_eq!(bens["entries"], json!([]), "{bens}");
    assert_eq!(ask("ben", forget.clone()).await["forgotten"], false);
    assert_eq!(ask("ada", forget.clone()).await["forgotten"], true);
    assert_eq!(ask("ada", forget).await["forgotten"], false);
    assert_eq!(ask("ada", places.clone()).await["places"], json!([]));

    // In a project the agent learns for everybody in it, and nothing of it is ada's own. A chat only
    // she reads teaches the project nothing.
    let project = |id: &str, role: &str| json!({"id": id, "role": role});
    let chat = |memory: &str| json!({"id": "p-1", "role": "member", "memory": memory});
    let shared = json!({"kind": "project", "id": "p-1"});
    let list = json!({"op": "list", "place": shared});
    let private = send_in("ada", chat("read"), "ctx-private", None).await;
    let shown = send_in("ada", chat("write"), "ctx-shared", None).await;
    for task in [private, shown] {
        loop {
            let request = a2a::GetTaskRequest {
                id: task.id.clone(),
                history_length: None,
                tenant: None,
            };
            let got = client.get_task(&request).await.unwrap();
            if got.status.state.is_terminal() {
                assert_eq!(got.status.state, a2a::TaskState::Completed, "{}", p.logs());
                break;
            }
            assert!(Instant::now() < deadline, "{}", p.logs());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let page = ask_in("ben", project("p-1", "member"), list.clone()).await;
    let entry = &page["entries"][0];
    assert_eq!(entry["rootCause"], "the lockfile was stale", "{page}");
    assert_eq!(entry["conversations"], 1.0, "{page}");
    assert_eq!(entry["sources"][0]["conversation"], "ctx-shared", "{page}");
    assert_eq!(entry["sources"][0]["agent"], "scribe", "{page}");
    assert_eq!(entry["canForget"], false, "it is ada's to take back");
    assert_eq!(ask("ada", places).await["places"], json!([]));
    // Deleting the project: its owner forgets all of it.
    let all = json!({"op": "forgetAll", "place": shared});
    let gone = ask_in("owner", project("p-1", "owner"), all).await;
    assert_eq!(gone["forgotten"], 1.0, "{gone}");
    let page = ask_in("ben", project("p-1", "member"), list).await;
    assert_eq!(page["entries"], json!([]), "{page}");

    // Nor is it left in the folder, or in a log.
    assert!(!kept_in_the_folder(), "it is still there");
    assert!(!p.logs().contains("the lockfile was stale"), "{}", p.logs());
    p.stop_cleanly().await;
    db.finish().await;
}
