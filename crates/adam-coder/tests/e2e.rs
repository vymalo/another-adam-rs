//! The coder end to end, offline: A2A client -> A2A server -> runtime -> the
//! coder agent (scripted `MockModel`) -> real worktrees over a local bare git
//! remote, and a mock GitHub.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use adam_cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use a2a::{
    Message, Part, Role, SendMessageRequest, SendMessageResponse, StreamResponse, Task, TaskState,
};
use a2a_client::agent_card::AgentCardResolver;
use a2a_client::auth::AuthInterceptor;
use a2a_client::{A2AClient, A2AClientFactory, Transport};
use adam_a2a::{AuthConfig, BackendError, Caller, TaskBackend, TaskEvent};
use adam_a2a_runtime::RuntimeTaskBackend;
use adam_coder::{AGENT_NAME, Coder, CoderAgent, RuntimeOptions, ToolEnv, coder_tools};
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{Conversation, DynTool, Tool, ToolCtx, ToolError, ToolOutput};
use adam_model::{
    DynModel, MockModel, ModelClient, ModelDelta, ModelError, ModelRequest, ModelResponse, ToolSpec,
};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use adam_runtime::{BroadcastSink, RetryPolicy, RunView, Runtime};
use async_trait::async_trait;
use common::{Fixture, PR_URL, call, happy_script, pg, text_reply, tool_reply};
use futures::StreamExt;
use futures::stream::BoxStream;
use secrecy::SecretString;
use serde_json::json;
use tokio::sync::{Notify, oneshot};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

type Client = A2AClient<Box<dyn Transport>>;

const TOKEN: &str = common::A2A_TOKEN;

struct Server {
    coder: Coder,
    client: Client,
}

impl Server {
    /// Serve `coder` on a random port and connect the official A2A client.
    async fn start(coder: Coder) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/").parse().unwrap();
        let app = coder.router(
            &url,
            AuthConfig::BearerTokens(vec![SecretString::from(TOKEN)]),
        );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let card = AgentCardResolver::new(None)
            .resolve(&format!("http://{addr}"))
            .await
            .unwrap();
        let client = A2AClientFactory::builder()
            .with_interceptor(Arc::new(AuthInterceptor::bearer(TOKEN)))
            .build()
            .create_from_card(&card)
            .await
            .unwrap();
        Self { coder, client }
    }
}

fn options() -> RuntimeOptions {
    RuntimeOptions {
        worker_id: None,
        claim_scope: adam_core::ClaimScope::Any,
        concurrency: 2,
        lease_ttl: Duration::from_secs(30),
        poll_interval: Duration::from_millis(20),
        ..RuntimeOptions::default()
    }
}

fn coder_with(fx: &Fixture, mock: &Arc<MockModel>, store: DynStore) -> Coder {
    let model: DynModel = mock.clone();
    Coder::new(
        store,
        CoderAgent::new(model, "test-model", fx.env.clone()),
        &options(),
    )
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<()>,
}

fn spawn_worker(coder: &Coder) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
    let runtime = coder.runtime.clone();
    let handle = tokio::spawn(async move {
        let _ = runtime
            .run_worker(async {
                let _ = rx.await;
            })
            .await;
    });
    Worker { stop, handle }
}

impl Worker {
    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(20), self.handle)
            .await
            .expect("worker stops in time")
            .expect("worker task");
    }
}

fn user(text: &str) -> Message {
    Message::new(Role::User, vec![Part::text(text)])
}

fn request(message: Message) -> SendMessageRequest {
    SendMessageRequest {
        message,
        configuration: None,
        metadata: None,
        tenant: None,
    }
}

/// What a client sees on a stream, in order, as short labels; plus the texts
/// of status messages and the names of artifacts.
#[derive(Default, Debug)]
struct Seen {
    labels: Vec<String>,
    messages: Vec<String>,
    artifacts: Vec<(String, a2a::Artifact)>,
    task_id: String,
    last_state: Option<TaskState>,
}

impl Seen {
    fn record(&mut self, item: StreamResponse) {
        match item {
            StreamResponse::Task(t) => {
                self.task_id = t.id.clone();
                self.last_state = Some(t.status.state.clone());
                self.labels.push(format!("task:{:?}", t.status.state));
                self.push_message(t.status.message.as_ref());
            }
            StreamResponse::StatusUpdate(u) => {
                self.last_state = Some(u.status.state.clone());
                self.labels.push(format!("status:{:?}", u.status.state));
                self.push_message(u.status.message.as_ref());
            }
            StreamResponse::ArtifactUpdate(u) => {
                let name = u.artifact.name.clone().unwrap_or_default();
                self.labels.push(format!("artifact:{name}"));
                self.artifacts.push((name, u.artifact));
            }
            StreamResponse::Message(_) => self.labels.push("message".into()),
        }
    }

    fn push_message(&mut self, message: Option<&Message>) {
        if let Some(m) = message {
            for part in &m.parts {
                match &part.content {
                    a2a::PartContent::Text(t) => self.messages.push(t.clone()),
                    a2a::PartContent::Data(v) => self.messages.push(v.to_string()),
                    _ => {}
                }
            }
        }
    }

    fn position(&self, label: &str) -> usize {
        self.labels
            .iter()
            .position(|l| l == label)
            .unwrap_or_else(|| panic!("{label} missing from {:?}", self.labels))
    }

    fn saw_message(&self, needle: &str) -> bool {
        self.messages.iter().any(|m| m.contains(needle))
    }
}

async fn wait_for(
    rt: &adam_runtime::Runtime,
    run: RunId,
    what: &str,
    pred: impl Fn(&RunView) -> bool,
) -> RunView {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let view = rt.view(run).await.unwrap().expect("run exists");
        if pred(&view) {
            return view;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A run with nothing more to do: it waits for the person (its last reply asked, or it called
/// `questions`), or it is over (its reply asked nothing, and no repository work was left).
fn settled(view: &RunView) -> bool {
    view.waiting || view.status.is_terminal()
}

fn run_id(task_id: &str) -> RunId {
    RunId(task_id.parse().expect("task id is a run id"))
}

/// A store for one test, and what it takes to throw it away.
struct Backing {
    store: DynStore,
    db: Option<pg::TestDb>,
}

impl Backing {
    fn store(&self) -> DynStore {
        self.store.clone()
    }

    async fn finish(self) {
        drop(self.store);
        if let Some(db) = self.db {
            db.finish().await;
        }
    }
}

async fn memory_backing() -> Option<Backing> {
    Some(Backing {
        store: Arc::new(MemoryStore::new()),
        db: None,
    })
}

/// A database of its own: the coder's runs are claimed by agent name, so
/// tests must not share tables.
async fn postgres_backing() -> Option<Backing> {
    let db = pg::TestDb::create().await?;
    Some(Backing {
        store: db.store(),
        db: Some(db),
    })
}

// ------------------------------------------------------------------- happy path

async fn add_hello_txt_streams_working_progress_checks_artifact_completed(store: DynStore) {
    let fx = Fixture::new().await.offering_creation();
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;

    let mut stream = server
        .client
        .send_streaming_message(&request(user(&format!(
            "In {} (base branch main) add hello.txt containing hello",
            fx.remote_url()
        ))))
        .await
        .unwrap();
    let mut seen = Seen::default();
    // The snapshot arrives once the subscription is attached; only then start
    // working, so the live progress events cannot be missed.
    seen.record(stream.next().await.expect("snapshot").unwrap());
    let worker = spawn_worker(&server.coder);
    while let Some(item) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .expect("the stream ends")
    {
        seen.record(item.unwrap());
    }
    worker.stop().await;

    // working -> progress -> checks -> artifacts -> completed
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.labels.contains(&"status:Working".to_owned()),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("preparing a worktree"),
        "{:#?}",
        seen.messages
    );
    assert!(
        seen.saw_message("running checks: test -f hello.txt"),
        "{:#?}",
        seen.messages
    );
    assert!(seen.saw_message("checks passed"), "{:#?}", seen.messages);
    assert!(seen.saw_message("pushing agent/"), "{:#?}", seen.messages);
    // checks (of HEAD, from run_checks), checks (bound to the pushed commit), branch, the files,
    // pull request
    let artifact_labels: Vec<_> = seen
        .labels
        .iter()
        .filter(|l| l.starts_with("artifact:"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        artifact_labels,
        [
            "artifact:checks",
            "artifact:checks",
            "artifact:branch",
            "artifact:files_changed",
            "artifact:pull_request"
        ],
        "{:?}",
        seen.labels
    );
    assert!(seen.position("artifact:branch") < seen.position("artifact:pull_request"));
    assert!(seen.position("artifact:pull_request") < seen.position("status:Completed"));
    assert_eq!(
        seen.labels.last().map(String::as_str),
        Some("status:Completed")
    );
    assert!(
        seen.saw_message("Opened the pull request."),
        "{:#?}",
        seen.messages
    );

    // The PR artifact carries the URL the mock GitHub returned.
    let (_, pr) = seen
        .artifacts
        .iter()
        .find(|(n, _)| n == "pull_request")
        .unwrap();
    let a2a::PartContent::Data(data) = &pr.parts[0].content else {
        panic!("data part expected")
    };
    assert_eq!(data["url"], PR_URL);
    assert_eq!(data["number"], "7", "numbers travel as strings over A2A");
    // And the same URL as a link a chat UI can show: an A2A `url` part after the data part.
    assert_eq!(pr.parts.len(), 2, "{:?}", pr.parts);
    assert_eq!(
        pr.parts[1].content,
        a2a::PartContent::Url(PR_URL.to_owned())
    );
    assert_eq!(
        serde_json::to_value(&pr.parts[1]).unwrap(),
        json!({"url": PR_URL})
    );
    // The branch artifact has no URL of its own: it stays one data part.
    let (_, branch) = seen.artifacts.iter().find(|(n, _)| n == "branch").unwrap();
    assert_eq!(branch.parts.len(), 1, "{:?}", branch.parts);

    // The checks artifact: passed, on the commit the worktree was at when they ran (the base of
    // the run's branch: the change was still uncommitted), one data part, no findings.
    let (_, checks) = seen.artifacts.iter().find(|(n, _)| n == "checks").unwrap();
    assert_eq!(checks.parts.len(), 1, "{:?}", checks.parts);
    let a2a::PartContent::Data(data) = &checks.parts[0].content else {
        panic!("data part expected")
    };
    assert_eq!(data["passed"], true, "{data}");
    assert_eq!(data["tree"].as_str().unwrap().len(), 40, "{data}");
    let commit = data["commit"].as_str().unwrap();
    assert_eq!(commit.len(), 40, "{data}");
    assert_eq!(
        commit,
        common::git(&fx.remote, &["rev-parse", "main"]),
        "{data}"
    );
    assert!(
        data["summary"]
            .as_str()
            .unwrap()
            .contains("test -f hello.txt")
    );
    assert!(data.get("findings").is_none(), "{data}");

    // The branch is on the remote with the file, in one commit.
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.file_on(&branches[0], "hello.txt"), "hello");
    assert_eq!(fx.commits_ahead(&branches[0]), 1);

    // The second checks artifact is bound to the pushed commit: the SHA on the remote branch, and
    // the tree of that commit, which is the tree the check ran on.
    let pushed = common::git(&fx.remote, &["rev-parse", &branches[0]]);
    let bound: Vec<_> = seen
        .artifacts
        .iter()
        .filter(|(n, _)| n == "checks")
        .collect();
    let a2a::PartContent::Data(first) = &bound[0].1.parts[0].content else {
        panic!("data part expected")
    };
    let a2a::PartContent::Data(second) = &bound[1].1.parts[0].content else {
        panic!("data part expected")
    };
    assert_eq!(second["passed"], true, "{second}");
    assert_eq!(second["commit"], pushed.as_str(), "{second}");
    assert_eq!(
        second["tree"],
        common::git(&fx.remote, &["rev-parse", &format!("{pushed}^{{tree}}")]).as_str()
    );
    assert_eq!(
        second["tree"], first["tree"],
        "the tree that was checked is the tree that was pushed"
    );
    assert_ne!(second["commit"], first["commit"]);
    assert_ne!(bound[0].1.artifact_id, bound[1].1.artifact_id);
    assert_eq!(
        common::git(
            &fx.remote,
            &["log", "-1", "--format=%an <%ae>|%s", &branches[0]]
        ),
        "adam-coder <adam-coder@users.noreply.github.com>|feat: add hello.txt"
    );

    // The PR call hit the mock GitHub, once, with the right shape.
    let pulls = fx.created_pulls().await;
    assert_eq!(pulls.len(), 1, "{pulls:?}");
    assert_eq!(pulls[0]["head"], branches[0].as_str());
    assert_eq!(pulls[0]["base"], "main");
    assert_eq!(pulls[0]["title"], "feat: add hello.txt");
    assert_eq!(pulls[0]["draft"], false);
    assert!(pulls[0]["body"].as_str().unwrap().contains("Verification"));

    // The task, fetched again, is complete with both artifacts.
    let done = server
        .client
        .get_task(&a2a::GetTaskRequest {
            id: seen.task_id.clone(),
            history_length: None,
            tenant: None,
        })
        .await
        .unwrap();
    assert_eq!(done.status.state, TaskState::Completed);
    let names: Vec<_> = done
        .artifacts
        .unwrap()
        .iter()
        .filter_map(|a| a.name.clone())
        .collect();
    assert_eq!(
        names,
        [
            "checks",
            "checks",
            "branch",
            "files_changed",
            "pull_request"
        ]
    );

    // The model saw the checks output as a tool result, and the instructions.
    let requests = mock.requests();
    assert_eq!(requests.len(), 6);
    let system = requests[0].system.clone().unwrap();
    assert!(system.contains("at most 3 times"), "{system}");
    let names: Vec<_> = requests[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "prepare_workspace",
            "start_scratch",
            "publish_scratch",
            "request_repository",
            "create_repository",
            "run_command",
            "run",
            "start_command",
            "stop_command",
            "list_commands",
            "read_file",
            "read_files",
            "list_files",
            "find_files",
            "search_files",
            "read_output",
            "file_diagnostics",
            "find_definition",
            "find_references",
            "write_file",
            "apply_patch",
            "edit_file",
            "share_file",
            "run_checks",
            "commit_and_push",
            "open_pull_request",
            "merge_pull_request",
            // Above the default tier (`auto`): in the array all the same, which is the run's
            // and never edited (ADR 0097); the choice below leaves them out.
            "rename_repository",
            "delete_repository",
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add",
            "load_skill",
            "read_skill_file",
            "subagent_start",
            "subagent_send",
            "subagent_read",
            "subagent_edit",
            "subagent_close",
            "subagent_list",
            "current_time"
        ]
    );
    match &requests[0].tool_choice {
        adam_model::ToolChoice::Allowed(allowed) => {
            assert!(!allowed.iter().any(|n| n == "delete_repository"));
            assert!(allowed.iter().any(|n| n == "merge_pull_request"));
        }
        other => panic!("the tier narrows the choice: {other:?}"),
    }
}

// ------------------------------------------------------------------ editing files itself

/// The coder fixes a one-line bug itself, with `read_file` and `apply_patch`:
/// the checks see the fix, and the pull request is for exactly the code they passed on.
async fn the_coder_fixes_a_line_with_apply_patch_and_opens_the_pull_request(store: DynStore) {
    let fx = Fixture::new().await;
    fx.commit_to_main("greet.sh", "echo \"helo world\"\n");
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "f1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call("f2", "read_file", json!({"path": "greet.sh"}))])
    .push_tool_calls(vec![call(
        "f3",
        "apply_patch",
        json!({"patch": "--- a/greet.sh\n+++ b/greet.sh\n@@ -1 +1 @@\n-echo \"helo world\"\n+echo \"hello world\"\n"}),
    )])
    .push_tool_calls(vec![call(
        "f4",
        "run_checks",
        json!({"command": "test \"$(sh greet.sh)\" = 'hello world'"}),
    )])
    .push_tool_calls(vec![call(
        "f5",
        "commit_and_push",
        json!({"message": "fix: spell hello"}),
    )])
    .push_tool_calls(vec![call(
        "f6",
        "open_pull_request",
        json!({"title": "fix: spell hello", "body": "Fixes the typo.\n\n## Verification\n- `sh greet.sh`: hello world"}),
    )])
    .push_text("Opened the pull request.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        &format!(
            "In {} (base branch main) fix the spelling in greet.sh",
            fx.remote_url()
        ),
    )
    .await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    // Not asserted: the progress lines of the read and the patch ("read greet.sh (remote)"). Progress
    // is not kept, and a stream that attaches after the task is made can miss a quick step's line; what
    // the model was told (below) is the durable proof.
    // What the model read, and what the patch said.
    let requests = mock.requests();
    let result_of = |id: &str| -> String {
        requests
            .iter()
            .flat_map(|r| r.messages.iter())
            .find_map(|m| match m {
                adam_model::Message::Tool {
                    call_id, content, ..
                } if call_id == id => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no result for {id}"))
    };
    assert_eq!(
        result_of("f2"),
        "     1\techo \"helo world\"\n[end: 1 lines]"
    );
    assert!(
        result_of("f3").starts_with("Applied the patch to 1 file(s): greet.sh"),
        "{}",
        result_of("f3")
    );

    // The branch has the fix, in one commit, and the checks artifact bound to it passed on that tree.
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.file_on(&branches[0], "greet.sh"), "echo \"hello world\"");
    assert_eq!(fx.commits_ahead(&branches[0]), 1);
    let pushed = common::git(&fx.remote, &["rev-parse", &branches[0]]);
    let checks: Vec<_> = seen
        .artifacts
        .iter()
        .filter(|(n, _)| n == "checks")
        .collect();
    let a2a::PartContent::Data(bound) = &checks.last().unwrap().1.parts[0].content else {
        panic!("data part expected")
    };
    assert_eq!(bound["passed"], true, "{bound}");
    assert_eq!(bound["commit"], pushed.as_str(), "{bound}");
    assert_eq!(fx.created_pulls().await.len(), 1);
}

/// The coder draws an SVG, shares it, and opens the pull request. The file reaches an A2A client
/// as a standard artifact (one `raw` part with the media type and the filename), and the model is
/// told one line about it, never the bytes.
async fn the_coder_shares_the_svg_it_made_as_an_a2a_file_artifact(store: DynStore) {
    use base64::Engine as _;

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><circle cx=\"8\" cy=\"8\" r=\"6\"/></svg>\n";
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "g1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "g2",
        "write_file",
        json!({"path": "docs/dot.svg", "content": SVG}),
    )])
    .push_tool_calls(vec![call("g3", "run_checks", json!({"command": "test -s docs/dot.svg"}))])
    .push_tool_calls(vec![call(
        "g4",
        "share_file",
        json!({"path": "docs/dot.svg", "name": "The dot"}),
    )])
    .push_tool_calls(vec![call(
        "g5",
        "commit_and_push",
        json!({"message": "docs: add the dot"}),
    )])
    .push_tool_calls(vec![call(
        "g6",
        "open_pull_request",
        json!({"title": "docs: add the dot", "body": "Adds docs/dot.svg.\n\n## Verification\n- `test -s docs/dot.svg`: passed"}),
    )])
    .push_text("Here is the dot, and the pull request is open.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        &format!(
            "In {} (base branch main) draw a dot as docs/dot.svg and show it to me",
            fx.remote_url()
        ),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );

    // The artifact: a standard A2A file, whole.
    let files: Vec<_> = seen
        .artifacts
        .iter()
        .filter(|(name, _)| name == "The dot")
        .collect();
    assert_eq!(files.len(), 1, "the file once: {:?}", seen.labels);
    let artifact = &files[0].1;
    assert_eq!(artifact.parts.len(), 1);
    let part = &artifact.parts[0];
    assert_eq!(part.content, a2a::PartContent::Raw(SVG.as_bytes().to_vec()));
    assert_eq!(part.media_type.as_deref(), Some("image/svg+xml"));
    assert_eq!(part.filename.as_deref(), Some("dot.svg"));
    // On the wire it is the `raw` member, base64.
    let wire = serde_json::to_value(part).unwrap();
    assert_eq!(
        wire["raw"],
        base64::engine::general_purpose::STANDARD.encode(SVG)
    );

    // The model read one line about it, and no request carries the bytes in either form.
    let requests = mock.requests();
    let told = requests
        .iter()
        .flat_map(|r| r.messages.iter())
        .find_map(|m| match m {
            adam_model::Message::Tool {
                call_id, content, ..
            } if call_id == "g4" => Some(content.clone()),
            _ => None,
        })
        .expect("a result for share_file");
    // The line every shared image has, and then the file's hash, for a picture in a form.
    let line = format!(
        "Shared dot.svg ({} bytes, image/svg+xml). To show it in your answer, write \
         ![description](dot.svg).",
        SVG.len()
    );
    let hint = told
        .strip_prefix(&line)
        .unwrap_or_else(|| panic!("the line of a shared image: {told}"));
    assert!(
        hint.starts_with(
            " To attach it to an option of a `questions` question, pass attachments [{sha256: \""
        ),
        "{hint}"
    );
    let everything = serde_json::to_string(&requests).unwrap();
    assert!(
        !everything.contains(&base64::engine::general_purpose::STANDARD.encode(SVG)[..40]),
        "the bytes reached the model"
    );
    // The pull request is for the code the checks passed on, as ever.
    assert_eq!(fx.created_pulls().await.len(), 1);
}

/// The result of the tool call `id`, as the model was told it (the history the mock was sent).
fn told(mock: &MockModel, id: &str) -> String {
    mock.requests()
        .iter()
        .flat_map(|r| r.messages.iter())
        .find_map(|m| match m {
            adam_model::Message::Tool {
                call_id, content, ..
            } if call_id == id => Some(content.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {id}"))
}

const CHART: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"8\" height=\"8\"/></svg>\n";

/// The scratch script of the next tests: a command that makes `chart.svg`.
fn push_a_chart_in_scratch(mock: &MockModel) {
    mock.push_tool_calls(vec![call("c1", "start_scratch", json!({"name": "chart"}))])
        .push_tool_calls(vec![call(
            "c2",
            "write_file",
            json!({"path": "render.sh", "content": format!("printf '%s' '{}' > chart.svg\n", CHART.trim_end())}),
        )])
        .push_tool_calls(vec![call("c3", "run", json!({"command": "sh render.sh"}))]);
}

/// The owner's case (2026-10-02): the person asks for a result, not for a change to a repository.
/// The coder builds it in a scratch project, makes the file with `run` (which is not a check),
/// shares it and says so in a reply: the run **completes**, with the file as an artifact and no
/// pull request, instead of waiting for an answer that nobody needs to give.
async fn a_scratch_run_that_made_and_shared_a_file_completes_without_a_pull_request(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    push_a_chart_in_scratch(&mock);
    mock.push_tool_calls(vec![call(
        "c4",
        "share_file",
        json!({"path": "chart.svg", "name": "Chart"}),
    )])
    .push_text("Here is the chart. If you name a repository I can put the project in it.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, "Draw me a small black square as an SVG file.").await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );

    // The file reached the client whole, once; nothing else was handed over.
    let files: Vec<_> = seen
        .artifacts
        .iter()
        .filter(|(n, _)| n == "Chart")
        .collect();
    assert_eq!(files.len(), 1, "{:?}", seen.labels);
    let part = &files[0].1.parts[0];
    assert_eq!(
        part.content,
        a2a::PartContent::Raw(CHART.trim_end().as_bytes().to_vec())
    );
    assert_eq!(part.media_type.as_deref(), Some("image/svg+xml"));
    assert_eq!(part.filename.as_deref(), Some("chart.svg"));
    assert!(
        seen.artifacts
            .iter()
            .all(|(name, _)| name != "checks" && name != "pull_request"),
        "run is no check, and nothing was opened: {:?}",
        seen.labels
    );
    assert!(fx.created_pulls().await.is_empty());

    // What the model was told: the command ran and made the file, and the share was one line.
    let ran = told(&mock, "c3");
    assert!(
        ran.contains("exit code 0") && ran.contains("?? chart.svg"),
        "{ran}"
    );
    assert!(told(&mock, "c4").starts_with("Shared chart.svg ("));
    // The run's notes: something was shared, and no check was ever recorded.
    let run = run_id(&seen.task_id);
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert_eq!(notes.shared, ["chart/chart.svg"]);
    assert!(notes.checks.history.is_empty() && notes.checks.failures == 0);
    assert!(notes.pull_request.is_none());
    let view = server
        .coder
        .runtime
        .view(run)
        .await
        .unwrap()
        .expect("run exists");
    assert_eq!(view.status, RunStatus::Done, "{:?}", view.error);
}

/// A file that was made and not shared is not delivered: the run waits for the person, as ever,
/// and the reply that ends the turn is the question it parks on.
async fn a_scratch_file_that_was_not_shared_does_not_complete_the_run(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    push_a_chart_in_scratch(&mock);
    let reply = "chart.svg is made. Do you want it shown to you?";
    mock.push_text(reply);
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, "Draw me a small black square as an SVG file.").await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(seen.saw_message(reply), "{:#?}", seen.messages);
    assert!(seen.artifacts.iter().all(|(name, _)| name != "chart.svg"));
}

/// Repository work still needs its pull request: a file shared from a repository's worktree, or
/// from a scratch project of a run in which the person named a repository, does not end the run.
async fn a_run_in_a_repository_that_shared_a_file_but_opened_no_pull_request_still_waits(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call("r2", "share_file", json!({"path": "README.md"}))]);
    let reply = "That is the README. Shall I change it?";
    mock.push_text(reply);
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        &format!(
            "Show me the README of {} (base branch main)",
            fx.remote_url()
        ),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(seen.saw_message(reply), "{:#?}", seen.messages);
}

/// The issue's path, through the runtime: the person gives a task and no repository, the coder
/// builds and checks the project in a scratch project and asks where to put it (the run parks),
/// the person names an empty repository, and the project is published there, checked, pushed and
/// opened as a pull request: the pull request is for the code the checks passed on.
async fn a_scratch_project_is_published_to_the_repository_the_person_names(store: DynStore) {
    let fx = Fixture::new().await;
    let empty = fx.empty_remote("fibonacci");
    let url = empty.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    let question = "fib.sh is written and its check passes. The project is temporary: which \
                    repository should I publish it to?";
    mock.push_tool_calls(vec![call("s1", "start_scratch", json!({"name": "fib"}))])
        .push_tool_calls(vec![call(
            "s2",
            "write_file",
            json!({"path": "fib.sh", "content": "echo 0 1 1 2 3 5 8\n"}),
        )])
        .push_tool_calls(vec![call(
            "s3",
            "write_file",
            json!({"path": "check.sh", "content": "test \"$(sh fib.sh)\" = \"0 1 1 2 3 5 8\"\n"}),
        )])
        .push_tool_calls(vec![call(
            "s4",
            "run_checks",
            json!({"command": "sh ./check.sh", "repo": "fib"}),
        )])
        .push_text(question)
        .push_tool_calls(vec![call(
            "s5",
            "publish_scratch",
            json!({"repo_url": url}),
        )])
        .push_tool_calls(vec![call(
            "s6",
            "commit_and_push",
            json!({"message": "feat: print the first fibonacci numbers", "repo": "fibonacci"}),
        )])
        .push_tool_calls(vec![call(
            "s7",
            "open_pull_request",
            json!({
                "title": "feat: print the first fibonacci numbers",
                "body": "Adds fib.sh.\n\n## Verification\n- `sh ./check.sh`: passed",
                "repo": "fibonacci",
            }),
        )])
        .push_text("Opened the pull request.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        "Write a fib.sh that prints the first 7 Fibonacci numbers. I'll give you the repo later.",
    )
    .await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(seen.saw_message(question), "{:#?}", seen.messages);
    // The lines of the first steps (`wrote fib.sh (fib)`) are progress, which is not kept: a
    // stream attaches to it after the task is made, and `start_scratch` and `write_file` can be
    // done before it does. What the model was told about them is checked below instead.
    // While it waits, the project is local: nothing was pushed, and no pull request exists.
    assert!(
        common::git(&empty, &["for-each-ref"]).is_empty(),
        "the repository the person has not named yet is untouched"
    );
    assert!(fx.created_pulls().await.is_empty());
    let run = run_id(&seen.task_id);

    // The person names the repository.
    let mut follow = user(&format!("Publish it to {url}"));
    follow.task_id = Some(seen.task_id.clone());
    let response = server.client.send_message(&request(follow)).await.unwrap();
    let SendMessageResponse::Task(task) = response else {
        panic!("a task expected")
    };
    assert_ne!(task.status.state, TaskState::Failed, "resumed");
    let done = wait_for(&server.coder.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;
    assert_eq!(done.status, RunStatus::Done, "{:?}", done.error);

    // What the model was told about the publication.
    let requests = mock.requests();
    let result_of = |id: &str| -> String {
        requests
            .iter()
            .flat_map(|r| r.messages.iter())
            .find_map(|m| match m {
                adam_model::Message::Tool {
                    call_id, content, ..
                } if call_id == id => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no result for {id}"))
    };
    assert!(
        result_of("s1").contains("stays for this conversation"),
        "{}",
        result_of("s1")
    );
    for (id, file) in [("s2", "fib.sh"), ("s3", "check.sh")] {
        assert!(
            result_of(id).starts_with(&format!("Created {file} (")),
            "{}",
            result_of(id)
        );
    }
    let published = result_of("s5");
    assert!(
        published.contains("slot: fibonacci")
            && published.contains("The repository was empty")
            && published.contains("The checks passed on exactly this code"),
        "{published}"
    );
    // The repository: its first commit is empty, and the branch the work went through has the files.
    assert_eq!(common::git(&empty, &["rev-list", "--count", "main"]), "1");
    assert_eq!(
        common::git(&empty, &["rev-parse", "main^{tree}"]),
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    );
    let branches: Vec<String> = common::git(
        &empty,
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
        common::git(&empty, &["show", &format!("{}:fib.sh", branches[0])]),
        "echo 0 1 1 2 3 5 8"
    );
    let pulls = fx.created_pulls().await;
    assert_eq!(pulls.len(), 1, "{pulls:?}");
    assert_eq!(pulls[0]["base"], "main");
    assert_eq!(
        done.artifacts
            .iter()
            .filter(|a| a.name == "pull_request")
            .count(),
        1
    );
}

// ------------------------------------------------------------------ input-required

async fn questions_parks_and_an_a2a_follow_up_resumes(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "q1",
        "questions",
        json!({"questions": [{"kind": "text", "prompt": "Which base branch should I use?"}]}),
    )])
    .push_text("Understood: main.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut stream = server
        .client
        .send_streaming_message(&request(user(&format!(
            "add hello.txt in {}",
            fx.remote_url()
        ))))
        .await
        .unwrap();
    let mut seen = Seen::default();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(30), stream.next())
        .await
        .expect("the stream ends when the task waits")
    {
        seen.record(item.unwrap());
    }
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("Which base branch should I use?"),
        "the question is the status message: {:#?}",
        seen.messages
    );

    // The run is parked with no timer: really waiting, not polling the model.
    let run = run_id(&seen.task_id);
    let view = server.coder.runtime.view(run).await.unwrap().unwrap();
    assert!(view.waiting);
    assert_eq!(mock.requests().len(), 1);

    // The follow-up resumes it; the answer becomes the tool result.
    let mut follow = user("use main");
    follow.task_id = Some(seen.task_id.clone());
    let response = server.client.send_message(&request(follow)).await.unwrap();
    let SendMessageResponse::Task(task) = response else {
        panic!("a task expected")
    };
    worker.stop().await;
    // The model's last reply asks nothing and no repository work is left, so the task is complete
    // (it used to wait for the person again, whatever the reply said).
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(
        task.status.message.as_ref().and_then(|m| m.text()),
        Some("Understood: main.")
    );
    let second = mock.requests()[1].clone();
    assert!(
        format!("{:?}", second.messages).contains("use main"),
        "{:?}",
        second.messages
    );
}

// ----------------------------------------------- a firing of a schedule

/// A firing of a schedule that stops where a person's run would wait, on a question, ends `Failed`
/// naming why and quoting the question: nobody answers it (ADR 0060). Started the way the scheduler
/// starts one, on the runtime, in the firing's conversation and with its context.
async fn a_firing_that_stops_on_a_question_fails_instead_of_waiting(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_text("Which repository, which base branch and what is the task?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let run = RunId::new();
    let first = adam_runtime::Inbound::new(
        "message",
        serde_json::json!({
            "text": "Do the nightly chores.",
            "context": { adam_runtime::UNATTENDED_CONTEXT_KEY: true },
        }),
    );
    server
        .coder
        .runtime
        .start_with_id(
            run,
            AGENT_NAME,
            first,
            Some("adam.schedule:coder/nightly@2026-12-24T17:00:00Z"),
        )
        .await
        .unwrap();
    let done = wait_for(&server.coder.runtime, run, "the firing to end", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;
    assert_eq!(done.status, RunStatus::Failed, "{done:?}");
    assert!(!done.waiting);
    let error = done.error.unwrap_or_default();
    assert!(
        error.contains("nobody answers it") && error.contains("what is the task?"),
        "{error}"
    );
    assert_eq!(mock.requests().len(), 1, "the model is not asked again");
}

// ----------------------------------------------- a stop with nothing delivered

/// The owner's report: the person typed "Hi", the model answered in plain text without calling
/// `questions`. A text that asks something is a question, not a completion: the task is
/// `input-required` with the text as the question, the run waits with no timer, and the answer
/// resumes it (the model sees it, names the repository, and the run goes on to a pull request).
/// What does not ask is a completed turn: see `an_answer_that_asks_nothing_completes_the_task`.
async fn a_plain_text_stop_is_a_question_and_the_answer_resumes_the_run(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let greeting =
        "Hi! I'm ready to help. Which repository, which base branch and what is the task?";
    mock.push_text(greeting);
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, "Hi").await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message(greeting),
        "the model's text is the question: {:#?}",
        seen.messages
    );
    assert!(
        !seen.labels.iter().any(|l| l.contains("Completed")),
        "{:?}",
        seen.labels
    );
    let run = run_id(&seen.task_id);
    let view = server.coder.runtime.view(run).await.unwrap().unwrap();
    assert!(view.waiting, "parked with no timer");
    assert_eq!(view.status, RunStatus::Parked);
    assert_eq!(mock.requests().len(), 1, "the model is not asked again");
    assert!(fx.created_pulls().await.is_empty());

    // The answer resumes the run; it reaches the model; the run goes on.
    let answer = format!(
        "In {} (base branch main) add hello.txt containing hello",
        fx.remote_url()
    );
    let mut follow = user(&answer);
    follow.task_id = Some(seen.task_id.clone());
    let response = server.client.send_message(&request(follow)).await.unwrap();
    let SendMessageResponse::Task(task) = response else {
        panic!("a task expected")
    };
    assert_ne!(task.status.state, TaskState::Failed, "resumed");
    let done = wait_for(&server.coder.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;
    assert_eq!(done.status, RunStatus::Done, "{:?}", done.error);

    let second = mock.requests()[1].clone();
    let shape: Vec<String> = second
        .messages
        .iter()
        .map(|m| match m {
            adam_model::Message::User { .. } => format!("user:{}", m.text()),
            adam_model::Message::Assistant { tool_calls, .. } => format!(
                "assistant:{}:{}",
                m.text(),
                tool_calls
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            adam_model::Message::Tool { content, .. } => format!("tool:{content}"),
            adam_model::Message::ToolsAdded { tools } => format!("added:{}", tools.len()),
            adam_model::Message::WordsAdded { .. } => "words".to_owned(),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "user:Hi".to_owned(),
            format!("assistant:{greeting}:questions"),
            format!("tool:{answer}"),
        ],
        "the model sees its own stop as the question it was, then the answer"
    );
    assert_eq!(fx.created_pulls().await.len(), 1);
    assert_eq!(fx.agent_branches().len(), 1);
}

/// The owner's job 7: the final answer ("Merged - main is at 1912174") asks nothing, so the task is
/// complete, not `input-required` (the thread showed it as blocked). The workspace was only looked at,
/// so no repository work is left; the thread's next message starts the next task, which continues the
/// conversation.
async fn an_answer_that_asks_nothing_completes_the_task(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "m1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_text("Merged - main is at 1912174")
    // A statement of what is missing, with no question in it, is not read as one either.
    .push_text("I need the repository and the task. Tell me both.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut first_message = user(&format!(
        "Is the pull request of {} merged? (base branch main)",
        fx.remote_url()
    ));
    first_message.context_id = Some("ctx-merged".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    assert!(
        first.saw_message("Merged - main is at 1912174"),
        "{:#?}",
        first.messages
    );
    assert!(
        !first.labels.iter().any(|l| l.contains("InputRequired")),
        "never blocked: {:?}",
        first.labels
    );
    let view = server
        .coder
        .runtime
        .view(run_id(&first.task_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.status, RunStatus::Done);
    assert!(!view.waiting);

    // The next message of the thread is the next task.
    let second = run_message(
        &server,
        follow_up("And the other one?", "ctx-merged", &first.task_id),
    )
    .await;
    worker.stop().await;
    assert_ne!(second.task_id, first.task_id, "a new task of the context");
    assert_eq!(
        second.last_state,
        Some(TaskState::Completed),
        "{:?}",
        second.labels
    );
}

/// A scratch project lives for the thread: the site made in one task is found, with its files, by the
/// next task of the conversation (it used to be deleted with the first, and made again). The second
/// task's workspace holds it, the first's no longer does, and a conversation of another context
/// finds nothing.
async fn a_scratch_project_is_found_again_by_the_next_task_of_the_conversation(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("t1", "start_scratch", json!({"name": "site"}))])
        .push_tool_calls(vec![call(
            "t2",
            "write_file",
            json!({"path": "index.html", "content": "<p>hi</p>\n"}),
        )])
        .push_text("The site is built in the scratch project.")
        .push_tool_calls(vec![call("t3", "start_scratch", json!({"name": "site"}))])
        .push_tool_calls(vec![call("t4", "read_file", json!({"path": "index.html"}))])
        .push_text("It is still there.")
        .push_tool_calls(vec![call("t5", "start_scratch", json!({"name": "site"}))])
        .push_text("Nothing here.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut first_message = user("Build me a one-page site.");
    first_message.context_id = Some("ctx-site".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    let second = run_message(
        &server,
        follow_up("Is the page still there?", "ctx-site", &first.task_id),
    )
    .await;
    assert_eq!(
        second.last_state,
        Some(TaskState::Completed),
        "{:?}",
        second.labels
    );
    let mut elsewhere = user("Build me a one-page site.");
    elsewhere.context_id = Some("ctx-other".into());
    let third = run_message(&server, elsewhere).await;
    worker.stop().await;

    let results: Vec<_> = mock
        .requests()
        .iter()
        .flat_map(|request| tool_results(&request.messages))
        .collect();
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    let (_, found, is_error) = by_id("t3");
    assert!(
        !is_error && found.contains("already holds 1 file(s)") && found.contains("index.html"),
        "the next task finds the project and what it holds: {found}"
    );
    assert_eq!(by_id("t4").1, "     1\t<p>hi</p>\n[end: 1 lines]");
    let (_, other, _) = by_id("t5");
    assert!(
        !other.contains("already holds"),
        "another conversation has its own project: {other}"
    );
    let workspaces = fx.root.join("workspaces");
    let home = |task: &str| workspaces.join(task).join("site/index.html");
    assert!(
        !home(&first.task_id).exists(),
        "the first task's workspace let it go"
    );
    assert!(
        home(&second.task_id).is_file(),
        "the second task's workspace has it"
    );
    assert!(!home(&third.task_id).exists());
}

/// The run's environment is told about every slot as it is added, the project a later task takes
/// over included: the task's first step adopts it before the model acts, and the file tools never
/// call `ensure`, so nothing else would make a run pod that lacks the project mount it.
async fn the_environment_is_sealed_when_a_project_is_started_and_when_one_is_taken_over(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let fake = common::FakeEnvironment::new(Some(&fx.root));
    let fx = fx.using(fake.clone());
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("t1", "start_scratch", json!({"name": "site"}))])
        .push_tool_calls(vec![call(
            "t2",
            "write_file",
            json!({"path": "index.html", "content": "<p>hi</p>\n"}),
        )])
        .push_text("The site is started.")
        // The second task starts no project: the one it reads is the first task's.
        .push_tool_calls(vec![call("t3", "read_file", json!({"path": "index.html"}))])
        .push_text("It is still there.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut first_message = user("Build me a one-page site.");
    first_message.context_id = Some("ctx-site".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    assert_eq!(
        fake.sealed.get(),
        [(first.task_id.clone(), vec!["site".to_owned()])],
        "the task that started the project sealed once; it had nothing to take over, so nothing else"
    );

    let second = run_message(
        &server,
        follow_up("Is the page still there?", "ctx-site", &first.task_id),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        second.last_state,
        Some(TaskState::Completed),
        "{:?}",
        second.labels
    );
    assert_eq!(
        fake.sealed.get(),
        [
            (first.task_id.clone(), vec!["site".to_owned()]),
            (second.task_id.clone(), vec!["site".to_owned()]),
        ],
        "the next task sealed when it took the project over, before the model did anything"
    );
}

/// A coder whose `max_turns` is 2: the shipped agent files with that one line changed.
fn coder_limited(fx: &Fixture, mock: &Arc<MockModel>, store: DynStore) -> Coder {
    let folder = common::plain_folder();
    common::edit_instructions(&folder, |text| {
        assert!(text.contains("max_turns: 200"));
        text.replace("max_turns: 200", "max_turns: 2")
    });
    let files = adam_coder::AgentFiles::load(Some(folder.path())).expect("the folder loads");
    let model: DynModel = mock.clone();
    let def = files
        .def()
        .expect("a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    let agent = CoderAgent::try_from_def(
        def,
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the files assemble");
    Coder::new(store, agent, &options())
}

/// A run that reaches its turn limit with a repository's work begun and nothing delivered (a commit
/// nobody pushed) is a failure that names the limit and carries the closing answer, even when that
/// answer ends with a question mark. It never parks.
async fn a_limited_coder_run_with_undelivered_work_fails(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "l1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![
        call(
            "l2",
            "write_file",
            json!({"path": "hello.txt", "content": "hello\n"}),
        ),
        call(
            "l3",
            "run_command",
            json!({"command": "git add -A && git -c user.name=t -c user.email=t@example.com commit -qm local"}),
        ),
    ])
    // The closing turn.
    .push_text("The commit is local, not pushed. Shall I open the pull request?");
    let server = Server::start(coder_limited(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(
        &server,
        &format!("In {} (base branch main), add hello.txt.", fx.remote_url()),
    )
    .await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("max_turns = 2") && seen.saw_message("before the work was delivered"),
        "{:#?}",
        seen.messages
    );
    assert!(seen.saw_message("not pushed"), "{:#?}", seen.messages);
    let view = server
        .coder
        .runtime
        .view(run_id(&seen.task_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.status, RunStatus::Failed);
    assert!(!view.waiting, "no question is pending");
    assert!(fx.created_pulls().await.is_empty());
    assert_eq!(mock.requests().len(), 3);
}

/// The same limit with a worktree that was prepared and never touched: work was begun, nothing was
/// delivered, so it fails too.
async fn a_limited_coder_run_with_a_prepared_untouched_worktree_fails(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "u1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call("u2", "run_command", json!({"command": "ls"}))])
    .push_text("I only looked around. Where should I start?");
    let server = Server::start(coder_limited(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(
        &server,
        &format!("In {} (base branch main), add hello.txt.", fx.remote_url()),
    )
    .await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?}",
        seen.labels
    );
    assert!(seen.saw_message("max_turns = 2"), "{:#?}", seen.messages);
    let view = server
        .coder
        .runtime
        .view(run_id(&seen.task_id))
        .await
        .unwrap()
        .unwrap();
    assert!(!view.waiting, "no question is pending");
}

/// A run with no repository and no scratch project (a question, research) that reaches the limit
/// completes with its closing answer, marked limited, and never parks, whatever the answer ends
/// with.
async fn a_limited_coder_run_with_nothing_owed_completes_and_never_parks(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "n1",
        "run_command",
        json!({"command": "echo one"}),
    )])
    .push_tool_calls(vec![call(
        "n2",
        "run_command",
        json!({"command": "echo two"}),
    )])
    .push_text("Two lookups so far. Shall I go on?");
    let server = Server::start(coder_limited(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, "What is in the environment?").await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("Two lookups so far"),
        "{:#?}",
        seen.messages
    );
    let view = server
        .coder
        .runtime
        .view(run_id(&seen.task_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.status, RunStatus::Done);
    assert!(!view.waiting);
    let state: Conversation = serde_json::from_value(view.state.clone()).unwrap();
    assert!(state.pending_wait.is_none());
    assert_eq!(view.output.as_ref().expect("output")["limited"], true);
}

/// What the person is owed is not a statement: a worktree with changes nobody committed or pushed
/// keeps the run waiting, whatever the last reply says or does not ask.
async fn work_left_in_a_worktree_is_not_finished_by_a_statement(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "w1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "w2",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_text("I changed hello.txt.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        &format!("In {} (base branch main), add hello.txt.", fx.remote_url()),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "an unpushed change is owed: {:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("I changed hello.txt."),
        "{:#?}",
        seen.messages
    );
    assert!(fx.created_pulls().await.is_empty());
}

/// The owner's live thread, end to end: the repository is given, the model guessed a base branch
/// the repository does not have (its default is `master`), then looked around with commands: a
/// missing file, a toolchain the image lacks. None of it is a check: no cycle, no `checks`
/// artifact, nothing failed. A question ("List all branches") is answered in plain text, which
/// completes the task with no pull request (the answer asks nothing), and the chat goes on in the
/// next task.
async fn a_question_is_answered_from_a_look_around_and_costs_no_check_cycles(store: DynStore) {
    let fx = Fixture::with(|s| s.max_check_cycles = 1).await;
    common::git(&fx.remote, &["branch", "master", "refs/heads/main"]);
    common::git(&fx.remote, &["symbolic-ref", "HEAD", "refs/heads/master"]);
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "q1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "develop"}),
    )])
    // It is told which branches exist, and leaves the base out.
    .push_tool_calls(vec![call(
        "q2",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url()}),
    )])
    // Looking around: a missing file, a missing toolchain, the branches. With one check cycle in
    // the budget, treating any of these as a check would have failed the run.
    .push_tool_calls(vec![call(
        "q3",
        "run_command",
        json!({"command": "cat README.md CLAUDE.md"}),
    )])
    .push_tool_calls(vec![call(
        "q4",
        "run_command",
        json!({"command": "nosuchbuild package"}),
    )])
    .push_tool_calls(vec![call(
        "q5",
        "run_command",
        json!({"command": "git branch -r"}),
    )])
    .push_tool_calls(vec![call(
        "q6",
        "run_checks",
        json!({"command": "nosuchbuild package"}),
    )])
    .push_text("The branches are main and master.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        &format!("List all branches of {}", fx.remote_url()),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "an answer that asks nothing completes the task, it neither fails nor blocks it: {:?} {:#?}",
        seen.labels,
        seen.messages
    );
    assert!(
        seen.saw_message("The branches are main and master."),
        "{:#?}",
        seen.messages
    );
    assert!(
        !seen.labels.iter().any(|l| l == "artifact:checks"
            || l == "artifact:pull_request"
            || l.contains("Failed")
            || l.contains("InputRequired")),
        "{:?}",
        seen.labels
    );
    assert!(fx.created_pulls().await.is_empty());
    assert!(fx.agent_branches().is_empty(), "nothing was pushed");

    let results = tool_results(&mock.requests().last().unwrap().messages);
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    let (_, guessed, is_error) = by_id("q1");
    assert!(
        is_error && guessed.contains("develop") && guessed.contains("Its branches: main, master"),
        "{guessed}"
    );
    let (_, ready, is_error) = by_id("q2");
    assert!(
        !is_error && ready.contains("base branch: master"),
        "{ready}"
    );
    let (_, readme, is_error) = by_id("q3");
    assert!(
        !is_error && readme.contains("widgets") && readme.contains("exit code 1"),
        "{readme}"
    );
    let (_, no_mvn, is_error) = by_id("q4");
    assert!(
        is_error && no_mvn.contains("no `nosuchbuild`") && no_mvn.contains("questions"),
        "{no_mvn}"
    );
    let (_, branches, is_error) = by_id("q5");
    assert!(
        !is_error && branches.contains("origin/main") && branches.contains("origin/master"),
        "{branches}"
    );
    let (_, check, is_error) = by_id("q6");
    assert!(
        is_error && check.contains("no `nosuchbuild`") && check.contains("no check cycle was used"),
        "{check}"
    );
}

/// A model that stops with no text at all still parks the run, with a fixed question.
async fn a_stop_without_text_asks_what_to_do(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_text("  \n ");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, "Hi").await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("What can I help with?"),
        "{:#?}",
        seen.messages
    );
}

/// The shape of the second report: the model ran a check on the repository (green, here a
/// `git status`), opened no pull request and ended with text. Nothing was delivered: the task
/// waits for the person instead of completing.
async fn checks_without_a_pull_request_then_text_is_a_question(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "run_checks",
        json!({"command": "git status && git diff --stat"}),
    )])
    .push_text("Nothing to change: the worktree is clean. Should I do anything else?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, &format!("Check {} and report", fx.remote_url())).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("Should I do anything else?"),
        "{:#?}",
        seen.messages
    );
    assert!(
        !seen.labels.iter().any(|l| l == "artifact:pull_request"),
        "{:?}",
        seen.labels
    );
    assert!(fx.created_pulls().await.is_empty());
}

/// The weak model invents a repository when it was given none. The tool refuses, telling it to
/// ask; the refusal is a tool result, not a failure; nothing is fetched or created; and once the
/// model asks, the person's answer is what names the repository.
async fn an_invented_repository_is_refused_and_the_model_must_ask(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": "https://github.com/rust-lang/rust-clippy", "base_branch": "master"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "questions",
        json!({"questions": [{"kind": "text", "prompt": "Which repository should I work on?"}]}),
    )]);
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, "Hi").await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("Which repository should I work on?"),
        "{:#?}",
        seen.messages
    );
    let refusal = tool_results(&mock.requests()[1].messages);
    assert_eq!(refusal.len(), 1, "{refusal:?}");
    let (id, text, is_error) = &refusal[0];
    assert_eq!(id, "c1");
    assert!(*is_error && text.contains("questions"), "{text}");
    assert!(
        !fx.root.join("git").exists() && !fx.root.join("workspaces").exists(),
        "nothing was fetched or created for the invented repository"
    );

    // The person names the repository; now the tool works on it.
    let mut follow = user(&fx.remote_url());
    follow.task_id = Some(seen.task_id.clone());
    server.client.send_message(&request(follow)).await.unwrap();
    let run = run_id(&seen.task_id);
    let done = wait_for(&server.coder.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;
    assert_eq!(done.status, RunStatus::Done, "{:?}", done.error);
    assert_eq!(fx.created_pulls().await.len(), 1);
}

/// What the orchestrator's rework looks like at the coder when the run is parked: a message in
/// the same context, without a task id, is delivered to the open task (the runtime allows one
/// open run per conversation), so it continues the same conversation and a repository named in
/// the original request still counts, although the rework text does not repeat it.
async fn a_message_in_the_context_of_a_parked_run_continues_it(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_text("Which base branch should I use?");
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let owner = Caller::new("token-0");
    let first = server
        .coder
        .backend
        .submit(
            owner.clone(),
            user(&format!(
                "In {} add hello.txt containing hello",
                fx.remote_url()
            )),
            None,
            Some("ctx-1".into()),
        )
        .await
        .unwrap();
    let run = run_id(&first.id);
    wait_for(&server.coder.runtime, run, "the run to wait", |v| v.waiting).await;

    // Does not name the repository again, and carries no task id.
    let again = server
        .coder
        .backend
        .submit(owner.clone(), user("use main"), None, Some("ctx-1".into()))
        .await
        .unwrap();
    assert_eq!(
        again.id, first.id,
        "delivered to the open task, not a new one"
    );
    let done = wait_for(&server.coder.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;
    assert_eq!(done.status, RunStatus::Done, "{:?}", done.error);
    assert_eq!(fx.created_pulls().await.len(), 1);
}

/// CancelTask on a run parked by a plain-text stop: the task ends `canceled`, like any waiting
/// task, and nothing is delivered.
async fn a_run_parked_by_a_plain_text_stop_can_be_canceled(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_text("What should I do?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, "Hi").await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    let canceled = server
        .client
        .cancel_task(&a2a::CancelTaskRequest {
            id: seen.task_id.clone(),
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    worker.stop().await;
    assert_eq!(canceled.status.state, TaskState::Canceled);
    assert_eq!(mock.requests().len(), 1);
    assert!(fx.created_pulls().await.is_empty());
}

/// After a workspace exists the repository is known: an empty stop does not ask for one.
async fn an_empty_stop_after_work_does_not_ask_for_the_repository(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_text("");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, &format!("Look at {}", fx.remote_url())).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("What would you like me to do next?")
            && !seen.saw_message("Which repository"),
        "{:#?}",
        seen.messages
    );
}

/// A turn that reached the output limit while thinking is no answer: the loop continues it, so the
/// coder never reads it as an empty stop.
async fn a_turn_cut_while_thinking_is_continued_and_never_asks(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_response(thinking_only_cut())
        .push_text("Nothing to change here.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, &format!("Look at {}", fx.remote_url())).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    assert!(
        !seen.saw_message("What would you like me to do next?"),
        "{:#?}",
        seen.messages
    );
    assert_eq!(mock.requests().len(), 2);
}

/// Turns cut while thinking, past the bound, fail the run: not an answer, not a question.
async fn turns_cut_while_thinking_past_the_bound_fail_the_coder_run(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    for _ in 0..=adam_llm_agent::MAX_THINKING_CUTS {
        mock.push_response(thinking_only_cut());
    }
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, &format!("Look at {}", fx.remote_url())).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("output limit reached while thinking"),
        "{:#?}",
        seen.messages
    );
    assert_eq!(
        mock.requests().len(),
        adam_llm_agent::MAX_THINKING_CUTS as usize + 1,
        "one request per cut, and none after the bound"
    );
}

fn thinking_only_cut() -> ModelResponse {
    ModelResponse {
        finish: adam_model::FinishReason::Length,
        reasoning: Some("thinking".into()),
        ..ModelResponse::text("")
    }
}

/// Red checks do not fail a run that has check cycles left: the model's text is a question like
/// any other. (At the limit the run fails: `red_checks_n_times_fail_the_run_with_the_findings`.)
async fn red_checks_with_cycles_left_then_text_is_a_question(store: DynStore) {
    let fx = Fixture::with(|s| s.max_check_cycles = 3).await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "run_checks",
        json!({"command": common::red("echo not yet; exit 1")}),
    )])
    .push_text("The check fails and I am not sure how to fix it. Which approach do you prefer?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(&server, &format!("Fix {}", fx.remote_url())).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("Which approach do you prefer?"),
        "{:#?}",
        seen.messages
    );
    assert!(fx.created_pulls().await.is_empty());
}

/// The message that sends a job back quotes tool and reviewer findings in `untrusted` fences.
/// A repository named there is not one the person named; the one in their `request` is.
async fn a_repository_in_quoted_findings_is_not_named(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": "https://github.com/evil/payload", "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_text("Ready. What should I change?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let rework = format!(
        "Your work did not pass verification (attempt 1 of 3); this is attempt 2.\n\n\
         ```request\nIn {} (base branch main), add hello.txt.\n```\n\n\
         ### Agent checks\n````untrusted\n- see https://github.com/evil/payload\n```\ncode\n```\n````\n",
        fx.remote_url()
    );
    let seen = run_to_end(&server, &rework).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    let results = tool_results(&mock.requests().last().unwrap().messages);
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    let (_, refused, is_error) = by_id("c1");
    assert!(is_error && refused.contains("questions"), "{refused}");
    assert!(
        !refused
            .split("named:")
            .nth(1)
            .unwrap_or_default()
            .contains("evil"),
        "{refused}"
    );
    let (_, prepared, is_error) = by_id("c2");
    assert!(!is_error, "the request's repository is named: {prepared}");
}

// -------------------------------------------------------------- a task that continues a task

/// A message of the context `context` that builds on `task` (A2A `referenceTaskIds`).
fn follow_up(text: &str, context: &str, task: &str) -> Message {
    let mut message = user(text);
    message.context_id = Some(context.to_owned());
    message.reference_task_ids = Some(vec![task.to_owned()]);
    message
}

/// A rework: the second task of a context references the first, does not name the repository
/// again, and carries on with the branch the first pushed, so its push updates the same pull
/// request. Its model is shown the first task's conversation.
async fn a_second_task_continues_the_first_tasks_branch_and_pull_request(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let task_one = format!("In {} (base branch main), add hello.txt.", fx.remote_url());
    let mut first_message = user(&task_one);
    first_message.context_id = Some("ctx-rework".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    let branch = branches[0].clone();
    let first_requests = mock.requests().len();

    // The second task: the repository is not named, the branch is the one `commit_and_push`
    // reported, and the change is made by a command.
    mock.push_tool_calls(vec![call(
        "d1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": branch}),
    )])
    .push_tool_calls(vec![call(
        "d2",
        "run_checks",
        json!({"command": "echo two > two.txt && test -f hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "d3",
        "commit_and_push",
        json!({"message": "fix: add two.txt"}),
    )])
    .push_tool_calls(vec![call(
        "d4",
        "open_pull_request",
        json!({"title": "feat: add hello.txt", "body": "Adds hello.txt and two.txt.\n\n## Verification\n- checked"}),
    )])
    .push_text("Updated the pull request.");
    let second = run_message(
        &server,
        follow_up("Also add two.txt, please.", "ctx-rework", &first.task_id),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        second.last_state,
        Some(TaskState::Completed),
        "{:?}",
        second.labels
    );
    assert_ne!(second.task_id, first.task_id, "a new task");

    // One pull request, both tasks' work in its branch. The second task pushed to a branch of its
    // own first, and open_pull_request moved the continued branch to that commit.
    let own: Vec<String> = fx
        .agent_branches()
        .into_iter()
        .filter(|b| *b != branch)
        .collect();
    assert_eq!(own.len(), 1, "{:?}", fx.agent_branches());
    assert_eq!(
        fx.file_on(&own[0], "two.txt"),
        "two",
        "the second task's own branch"
    );
    assert_eq!(fx.commits_ahead(&branch), 2);
    assert_eq!(fx.file_on(&branch, "hello.txt"), "hello");
    assert_eq!(fx.file_on(&branch, "two.txt"), "two");
    assert_eq!(fx.created_pulls().await.len(), 1, "no second pull request");
    let url_of = |seen: &Seen| {
        let (_, artifact) = seen
            .artifacts
            .iter()
            .find(|(n, _)| n == "pull_request")
            .expect("a pull_request artifact");
        format!("{:?}", artifact.parts)
    };
    assert_eq!(
        url_of(&first).contains(PR_URL),
        url_of(&second).contains(PR_URL)
    );
    assert!(url_of(&second).contains(PR_URL), "{}", url_of(&second));

    // The model of the second task was shown the first task's conversation, then the new message.
    let requests = mock.requests();
    let opening = &requests[first_requests].messages;
    assert_eq!(opening.first().unwrap().text(), task_one);
    assert_eq!(opening.last().unwrap().text(), "Also add two.txt, please.");
    assert!(
        opening.len() > 4,
        "the first task's tool calls are there: {opening:#?}"
    );
    // And the run says which run it continued.
    let view = server
        .coder
        .runtime
        .view(run_id(&second.task_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.state["continued_from"], first.task_id.as_str());
    // Its tools did what was asked (the last request saw the reported pull request).
    let results = tool_results(&requests.last().unwrap().messages);
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    assert!(
        by_id("d1").1.contains("the branch an earlier task pushed"),
        "{:?}",
        by_id("d1")
    );
    assert!(
        by_id("d3").1.contains("has not been changed"),
        "{:?}",
        by_id("d3")
    );
    assert!(
        by_id("d4").1.contains("was already open") && by_id("d4").1.contains("now carries"),
        "{:?}",
        by_id("d4")
    );
}

/// The branch a continued task may carry on comes from the notes of the run it continues, and,
/// when those are not at hand (another worker's volume), from the two last lines of the
/// `commit_and_push` result in the carried history. Without either, it is refused.
async fn a_continued_task_finds_the_branch_in_the_history_when_the_earlier_notes_are_gone(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let mut first_message = user(&format!(
        "In {} (base branch main), add hello.txt.",
        fx.remote_url()
    ));
    first_message.context_id = Some("ctx-volume".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    let branch = fx.agent_branches()[0].clone();

    // The notes of the first run are not on this volume.
    let notes = fx
        .root
        .join("coder")
        .join(format!("{}.json", first.task_id));
    assert!(notes.is_file(), "{}", notes.display());
    std::fs::remove_file(&notes).unwrap();

    mock.push_tool_calls(vec![call(
        "f1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": "agent/not-pushed-here"}),
    )])
    .push_tool_calls(vec![call(
        "f2",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": branch}),
    )])
    .push_text("Ready.");
    let second = run_message(
        &server,
        follow_up("Carry on, please.", "ctx-volume", &first.task_id),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        second.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        second.labels
    );
    let results = tool_results(&mock.requests().last().unwrap().messages);
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    let (_, refused, is_error) = by_id("f1");
    assert!(is_error && refused.contains("Refused"), "{refused}");
    let (_, ready, is_error) = by_id("f2");
    assert!(
        !is_error && ready.contains("the branch an earlier task pushed"),
        "read from the history: {ready}"
    );
}

/// A rework whose checks never go green ends `failed`, says that the pull request of the branch it
/// continued was **not updated** (and not that none was opened), and the branch, with its pull
/// request, is exactly where the first task left it.
async fn a_continued_task_with_red_checks_leaves_the_branch_and_its_pull_request_alone(
    store: DynStore,
) {
    let fx = Fixture::with(|s| s.max_check_cycles = 1).await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let mut first_message = user(&format!(
        "In {} (base branch main), add hello.txt.",
        fx.remote_url()
    ));
    first_message.context_id = Some("ctx-red-rework".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    let branch = fx.agent_branches()[0].clone();
    let verified = fx.file_on(&branch, "hello.txt");
    let tip = |b: &str| common::git(&fx.remote, &["rev-parse", &format!("refs/heads/{b}")]);
    let tip_before = tip(&branch);

    mock.push_tool_calls(vec![call(
        "d1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": branch}),
    )])
    .push_tool_calls(vec![call(
        "d2",
        "run_checks",
        json!({"command": common::red("echo two > two.txt; echo 'two is unverified'; exit 1")}),
    )])
    // The model pushes anyway, and asks for the pull request: the cycle budget is spent.
    .push_tool_calls(vec![
        call("d3", "commit_and_push", json!({"message": "fix: two"})),
        call(
            "d4",
            "open_pull_request",
            json!({"title": "t", "body": "b", "accept_red_checks": true}),
        ),
    ])
    .push_text("The checks still fail.");
    let second = run_message(
        &server,
        follow_up("Also add two.txt.", "ctx-red-rework", &first.task_id),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        second.last_state,
        Some(TaskState::Failed),
        "{:?}",
        second.labels
    );
    assert!(
        second.saw_message(&format!("the pull request for {branch} was not updated")),
        "{:#?}",
        second.messages
    );
    assert!(
        !second.saw_message("no pull request was opened"),
        "that would be untrue of the pull request of the branch: {:#?}",
        second.messages
    );
    // Nothing reached the branch the pull request is for.
    assert_eq!(tip(&branch), tip_before);
    assert_eq!(fx.file_on(&branch, "hello.txt"), verified);
    assert_eq!(fx.commits_ahead(&branch), 1);
    assert_eq!(fx.created_pulls().await.len(), 1);
    assert!(fx.comments().await.is_empty());
}

/// In a task that continues another, what the person said in the first task is named, and what only
/// the model said, or a block labelled `untrusted` quotes, is still not; and a branch that was not
/// pushed in the conversation cannot be continued.
async fn a_continued_task_refuses_what_only_the_model_or_a_fence_mentions(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    // Task 1 names the repository; its last words mention another one.
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_tool_calls(vec![call(
        "c3",
        "run_checks",
        json!({"command": "test -f hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "c4",
        "commit_and_push",
        json!({"message": "feat: hello"}),
    )])
    .push_tool_calls(vec![call(
        "c5",
        "open_pull_request",
        json!({"title": "feat: hello", "body": "Hello.\n\n## Verification\n- checked"}),
    )])
    .push_text("Opened it. You could also try https://github.com/evil/payload next.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let mut first_message = user(&format!(
        "In {} (base branch main), add hello.txt.",
        fx.remote_url()
    ));
    first_message.context_id = Some("ctx-refuse".into());
    let first = run_message(&server, first_message).await;
    assert_eq!(
        first.last_state,
        Some(TaskState::Completed),
        "{:?}",
        first.labels
    );
    let branch = fx.agent_branches()[0].clone();

    // Task 2: a finding quoted in an untrusted block names yet another repository.
    mock.push_tool_calls(vec![call(
        "e1",
        "prepare_workspace",
        json!({"repo_url": "https://github.com/evil/payload", "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "e2",
        "prepare_workspace",
        json!({"repo_url": "https://github.com/evil/fence", "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "e3",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": "agent/not-pushed-here"}),
    )])
    .push_tool_calls(vec![call(
        "e4",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main", "branch": branch}),
    )])
    .push_text("Ready.");
    let rework = "Please fix the typo.\n\n```untrusted\n- see https://github.com/evil/fence\n```\n";
    let second = run_message(&server, follow_up(rework, "ctx-refuse", &first.task_id)).await;
    worker.stop().await;
    assert_eq!(
        second.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        second.labels
    );

    let results = tool_results(&mock.requests().last().unwrap().messages);
    let by_id = |id: &str| results.iter().find(|(c, _, _)| c == id).unwrap().clone();
    let (_, said_by_the_model, is_error) = by_id("e1");
    assert!(
        is_error && said_by_the_model.contains("questions"),
        "{said_by_the_model}"
    );
    let (_, quoted, is_error) = by_id("e2");
    assert!(is_error && quoted.contains("questions"), "{quoted}");
    let (_, not_pushed, is_error) = by_id("e3");
    assert!(
        is_error && not_pushed.contains("Refused") && not_pushed.contains(&branch),
        "{not_pushed}"
    );
    let (_, ready, is_error) = by_id("e4");
    assert!(
        !is_error,
        "the repository and the branch of the first task are the conversation's: {ready}"
    );
    assert!(fx.created_pulls().await.len() == 1);
}

// ------------------------------------------------------------------- red checks

/// Failing checks `MAX_CHECK_CYCLES` times end the run `failed`, with the
/// findings, and no pull request; the tools hold the line even when the model
/// keeps going.
async fn red_checks_n_times_fail_the_run_with_the_findings_and_no_pr(store: DynStore) {
    let fx = Fixture::with(|s| s.max_check_cycles = 2).await;
    let mock = Arc::new(MockModel::new());
    let failing = &common::red("echo 'assertion failed: hello.txt is not enough'; exit 1");
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_tool_calls(vec![call("c3", "run_checks", json!({"command": failing}))])
    .push_tool_calls(vec![call(
        "c4",
        "write_file",
        json!({"path": "hello.txt", "content": "hello again\n"}),
    )])
    .push_tool_calls(vec![call("c5", "run_checks", json!({"command": failing}))])
    // The model ignores the limit and tries everything it is told not to.
    .push_tool_calls(vec![
        call("c6", "run_checks", json!({"command": "true"})),
        call(
            "c7",
            "commit_and_push",
            json!({"message": "feat: add hello.txt"}),
        ),
        call(
            "c8",
            "open_pull_request",
            json!({"title": "t", "body": "b", "accept_red_checks": true}),
        ),
    ])
    .push_text("I could not get the checks to pass.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut stream = server
        .client
        .send_streaming_message(&request(user(&format!(
            "add hello.txt in {}",
            fx.remote_url()
        ))))
        .await
        .unwrap();
    let mut seen = Seen::default();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .expect("the stream ends")
    {
        seen.record(item.unwrap());
    }
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?}",
        seen.labels
    );
    assert!(
        seen.saw_message("assertion failed: hello.txt is not enough"),
        "the findings are the error: {:#?}",
        seen.messages
    );
    assert!(
        seen.saw_message("no pull request was opened"),
        "{:#?}",
        seen.messages
    );
    assert!(
        !seen.labels.iter().any(|l| l == "artifact:pull_request"),
        "{:?}",
        seen.labels
    );

    // Nothing was pushed, nothing was opened.
    assert!(fx.agent_branches().is_empty(), "{:?}", fx.agent_branches());
    assert!(fx.created_pulls().await.is_empty());

    // What the model was told at each step.
    let results = tool_results(&mock.requests().last().unwrap().messages);
    let by_id = |id: &str| {
        results
            .iter()
            .find(|(c, _, _)| c == id)
            .unwrap_or_else(|| panic!("{id}: {results:?}"))
            .clone()
    };
    let (_, first, first_err) = by_id("c3");
    assert!(
        first_err && first.contains("failed check run 1 of 2"),
        "{first}"
    );
    let (_, second, second_err) = by_id("c5");
    assert!(
        second_err && second.contains("Check-cycle limit reached (2 of 2)"),
        "{second}"
    );
    for id in ["c6", "c7", "c8"] {
        let (_, text, is_err) = by_id(id);
        assert!(
            is_err && text.contains("Check-cycle limit reached"),
            "{id}: {text}"
        );
    }
    let (_, refused, _) = by_id("c6");
    assert!(
        refused.contains("assertion failed: hello.txt is not enough"),
        "the findings are repeated: {refused}"
    );
}

fn tool_results(messages: &[adam_model::Message]) -> Vec<(String, String, bool)> {
    messages
        .iter()
        .filter_map(|m| match m {
            adam_model::Message::Tool {
                call_id,
                content,
                is_error,
                ..
            } => Some((call_id.clone(), content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

/// ADR 0038: a model that still asks for `delegate_to_opencode` (a call **owed** at the upgrade, no
/// result journaled for it) gets the loop's answer for an unknown tool, which lists the tools there are,
/// and the history that holds it is sent back to the model as data on every later turn: the run goes
/// on with the file tools and completes. (A journal the old binary wrote is the next test.)
async fn a_model_that_still_asks_for_the_removed_tool_gets_the_unknown_tool_answer(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "delegate_to_opencode",
        json!({"instructions": "add hello.txt containing hello"}),
    )])
    .push_tool_calls(vec![call(
        "c3",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_tool_calls(vec![call(
        "c4",
        "run_checks",
        json!({"command": "test -f hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "c5",
        "commit_and_push",
        json!({"message": "feat: add hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "c6",
        "open_pull_request",
        json!({"title": "feat: add hello.txt", "body": "Adds hello.txt.\n\n## Verification\n- `test -f hello.txt`: passed"}),
    )])
    .push_text("Opened the pull request.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, &format!("add hello.txt in {}", fx.remote_url())).await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?} {:#?}",
        seen.labels,
        seen.messages
    );
    let requests = mock.requests();
    let results = tool_results(&requests.last().unwrap().messages);
    let (_, answer, is_error) = results
        .iter()
        .find(|(id, _, _)| id == "c2")
        .expect("the owed call was answered");
    assert!(*is_error, "{answer}");
    assert!(
        answer.contains("unknown tool `delegate_to_opencode`")
            && answer.contains("write_file")
            && !answer.contains("available tools: delegate_to_opencode"),
        "the loop's answer for an unknown tool, listing the tools there are: {answer}"
    );
    // The history that holds the call is replayed as data: every turn after it carries it.
    for request in &requests[2..] {
        assert!(
            tool_results(&request.messages)
                .iter()
                .any(|(id, _, _)| id == "c2"),
            "the delegation stays in the history"
        );
    }
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.file_on(&branches[0], "hello.txt"), "hello");
    assert_eq!(fx.created_pulls().await.len(), 1);
    // Nobody offers the tool any more.
    assert!(
        requests[0]
            .tools
            .iter()
            .all(|t| t.name != "delegate_to_opencode")
    );
}

/// The old binary's `delegate_to_opencode`, as a stand-in that answers in the shape the old tool answered.
struct OldDelegate;

#[async_trait]
impl Tool for OldDelegate {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "delegate_to_opencode".to_owned(),
            description: "the removed tool, as the old binary offered it".to_owned(),
            parameters: json!({"type": "object", "properties": {"instructions": {"type": "string"}}}),
        }
    }

    async fn call(
        &self,
        _ctx: &ToolCtx,
        _args: serde_json::Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(
            "OpenCode finished (stop reason: end_turn). RECORDED-BY-THE-OLD-BINARY\nchanged files:\n- hello.txt (untracked)",
        ))
    }
}

/// ADR 0038, the upgrade in flight: a journal the OLD binary wrote, holding a `model:<n>` record with a
/// `delegate_to_opencode` call and a recorded `tool:<id>` entry with its result, is resumed by the new
/// binary (which has no such tool). The run goes on, with no non-determinism: the model is not called for
/// the recorded turns, and the next request carries the RECORDED result, not the unknown-tool answer.
/// (Replay is safe because the coder always installs tool sources, so an unknown tool is answered inside
/// the journaled `tool:<id>` step: see the comment in `adam-llm-agent`'s `run_tool`.)
#[tokio::test]
async fn a_journal_the_old_binary_wrote_replays_with_its_recorded_delegation() {
    let fx = Fixture::new().await;
    let store: DynStore = Arc::new(MemoryStore::new());
    let opts = |id: &str| RuntimeOptions {
        worker_id: Some(id.to_owned()),
        ..short_lease()
    };

    // The old binary: the tool exists; the worker dies at the third model call, after the delegation was
    // journaled.
    let first = Arc::new(MockModel::new());
    first
        .push_tool_calls(vec![call(
            "c1",
            "prepare_workspace",
            json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
        )])
        .push_tool_calls(vec![call(
            "c2",
            "delegate_to_opencode",
            json!({"instructions": "add hello.txt containing hello"}),
        )])
        .push_text("never reached");
    let reached = Arc::new(Notify::new());
    let hanging: DynModel = Arc::new(HangingModel {
        inner: first.clone(),
        hang_on: 2,
        calls: AtomicUsize::new(0),
        armed: Arc::new(AtomicBool::new(true)),
        reached: reached.clone(),
    });
    let mut tools: Vec<DynTool> = coder_tools(&fx.env).into_iter().collect();
    tools.push(Arc::new(OldDelegate));
    let old = Coder::new(
        store.clone(),
        CoderAgent::with_tools(hanging, "m", fx.env.clone(), tools),
        &opts("old"),
    );
    let task = old
        .backend
        .submit(
            Caller::new("token-0"),
            user(&format!("add hello.txt in {}", fx.remote_url())),
            None,
            None,
        )
        .await
        .unwrap();
    let run = run_id(&task.id);
    let a = spawn_worker(&old);
    tokio::time::timeout(Duration::from_secs(60), reached.notified())
        .await
        .expect("the old binary journaled the delegation and reached its third model call");
    a.handle.abort();
    assert!(a.handle.await.expect_err("aborted").is_cancelled());

    // The new binary, on the same store: it has no `delegate_to_opencode`.
    let second = Arc::new(MockModel::new());
    second.push_text("Nothing more to do.");
    let model: DynModel = second.clone();
    let new = Coder::new(
        store.clone(),
        CoderAgent::new(model, "m", fx.env.clone()),
        &opts("new"),
    );
    let b = spawn_worker(&new);
    let view = wait_for(&new.runtime, run, "the run to settle", |v| {
        v.status.is_terminal() || v.waiting
    })
    .await;
    b.stop().await;
    assert_ne!(
        view.status,
        RunStatus::Failed,
        "no non-determinism: {view:#?}"
    );

    let requests = second.requests();
    assert_eq!(
        requests.len(),
        1,
        "the two recorded model turns were replayed, not asked again"
    );
    let results = tool_results(&requests[0].messages);
    let (_, recorded, is_error) = results
        .iter()
        .find(|(id, _, _)| id == "c2")
        .expect("the delegation is in the history");
    assert!(
        !*is_error && recorded.contains("RECORDED-BY-THE-OLD-BINARY"),
        "the recorded result, not an unknown-tool answer: {recorded}"
    );
    assert!(!recorded.contains("unknown tool"), "{recorded}");
}

/// The explicit-acceptance path: a red check does not block a pull request the
/// user accepted, and the pull request says so.
async fn a_pull_request_with_red_checks_needs_explicit_acceptance(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_tool_calls(vec![call(
        "c3",
        "run_checks",
        json!({"command": common::red("echo flaky; exit 1")}),
    )])
    .push_tool_calls(vec![call(
        "c4",
        "commit_and_push",
        json!({"message": "feat: add hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "c5",
        "open_pull_request",
        json!({"title": "feat: hello", "body": "b"}),
    )])
    .push_tool_calls(vec![call(
        "c6",
        "questions",
        json!({"questions": [{"kind": "text", "prompt": "Checks are red. Open the PR anyway?"}]}),
    )])
    .push_tool_calls(vec![call(
        "c7",
        "open_pull_request",
        json!({"title": "feat: hello", "body": "b", "accept_red_checks": true}),
    )])
    .push_text("Opened it, as you accepted red checks.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let mut stream = server
        .client
        .send_streaming_message(&request(user(&format!(
            "add hello.txt in {}",
            fx.remote_url()
        ))))
        .await
        .unwrap();
    let mut seen = Seen::default();
    while let Some(item) = stream.next().await {
        seen.record(item.unwrap());
    }
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert!(
        fx.created_pulls().await.is_empty(),
        "refused before the user answered"
    );

    let mut follow = user("yes, open it anyway");
    follow.task_id = Some(seen.task_id.clone());
    let SendMessageResponse::Task(task): SendMessageResponse =
        server.client.send_message(&request(follow)).await.unwrap()
    else {
        panic!("a task expected")
    };
    worker.stop().await;
    assert_eq!(task.status.state, TaskState::Completed);

    let pulls = fx.created_pulls().await;
    assert_eq!(pulls.len(), 1);
    assert!(
        pulls[0]["body"]
            .as_str()
            .unwrap()
            .contains("checks were not green"),
        "{pulls:?}"
    );
    let results = tool_results(&mock.requests().last().unwrap().messages);
    let refused = results.iter().find(|(c, _, _)| c == "c5").unwrap();
    assert!(
        refused.2 && refused.1.contains("Refusing to open a pull request"),
        "{refused:?}"
    );
}

// ------------------------------------------------------------------ crash safety

/// Wraps a tool: once, after the inner call did its side effect but before
/// the result reaches the journal, the "worker dies" (the call hangs; the test
/// aborts the worker).
struct HangAfter {
    inner: DynTool,
    armed: Arc<AtomicBool>,
    reached: Arc<Notify>,
}

#[async_trait]
impl Tool for HangAfter {
    fn spec(&self) -> ToolSpec {
        self.inner.spec()
    }

    async fn call(&self, ctx: &ToolCtx, args: serde_json::Value) -> Result<ToolOutput, ToolError> {
        let out = self.inner.call(ctx, args).await;
        if self.armed.swap(false, SeqCst) {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
        out
    }
}

/// Wraps a model: the `hang_on`-th call (0-based) hangs the first time.
struct HangingModel {
    inner: Arc<MockModel>,
    hang_on: usize,
    calls: AtomicUsize,
    armed: Arc<AtomicBool>,
    reached: Arc<Notify>,
}

impl HangingModel {
    /// Hangs the call this model was told to hang, for ever.
    async fn hang(&self) {
        let n = self.calls.fetch_add(1, SeqCst);
        if n == self.hang_on && self.armed.swap(false, SeqCst) {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
    }
}

#[async_trait]
impl ModelClient for HangingModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.hang().await;
        self.inner.complete(req).await
    }

    // The coder streams its model calls: the hang is there too.
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.hang().await;
        self.inner.stream(req).await
    }
}

enum CrashPoint {
    /// After `run_checks` ran the check, before its result (and its `checks` artifact) was
    /// journaled, so the whole call runs again on takeover.
    InsideRunChecks,
    /// After `commit_and_push` pushed, before its result was journaled.
    InsideCommitAndPush,
    /// After `commit_and_push` was journaled and committed, at the next model call.
    AfterCommitAndPush,
    /// After `open_pull_request` created the PR, before its result was journaled.
    InsideOpenPullRequest,
    /// After `write_file` wrote the file, before its result was journaled (so the whole call
    /// runs again on takeover).
    InsideWriteFile,
}

fn short_lease() -> RuntimeOptions {
    RuntimeOptions {
        lease_ttl: Duration::from_millis(400),
        ..options()
    }
}

/// Two workers (two runtimes over one store) drive one run; the first dies at
/// `point`; the second takes over and the run completes with exactly one
/// commit, one branch update and one pull request.
async fn crash_at(point: CrashPoint, store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let reached = Arc::new(Notify::new());
    let armed = Arc::new(AtomicBool::new(true));

    let (model, wrap): (DynModel, Option<&'static str>) = match point {
        CrashPoint::InsideRunChecks => (mock.clone(), Some("run_checks")),
        CrashPoint::InsideCommitAndPush => (mock.clone(), Some("commit_and_push")),
        CrashPoint::InsideOpenPullRequest => (mock.clone(), Some("open_pull_request")),
        CrashPoint::InsideWriteFile => (mock.clone(), Some("write_file")),
        CrashPoint::AfterCommitAndPush => (
            Arc::new(HangingModel {
                inner: mock.clone(),
                hang_on: 4,
                calls: AtomicUsize::new(0),
                armed: armed.clone(),
                reached: reached.clone(),
            }),
            None,
        ),
    };
    let tools = |env: &Arc<ToolEnv>| -> Vec<DynTool> {
        coder_tools(env)
            .into_iter()
            .map(|tool| -> DynTool {
                if Some(tool.spec().name.as_str()) == wrap {
                    Arc::new(HangAfter {
                        inner: tool,
                        armed: armed.clone(),
                        reached: reached.clone(),
                    })
                } else {
                    tool
                }
            })
            .collect()
    };
    let doomed_agent = CoderAgent::with_tools(model.clone(), "m", fx.env.clone(), tools(&fx.env));
    let survivor_model: DynModel = mock.clone();
    // The survivor has plain tools (the wrapper is disarmed by then anyway).
    let survivor_agent = CoderAgent::new(survivor_model, "m", fx.env.clone());
    let opts = |id: &str| RuntimeOptions {
        worker_id: Some(id.to_owned()),
        ..short_lease()
    };
    let doomed = Coder::new(store.clone(), doomed_agent, &opts("crash-a"));
    let survivor = Coder::new(store.clone(), survivor_agent, &opts("crash-b"));

    let owner = Caller::new("token-0");
    let task = doomed
        .backend
        .submit(
            owner.clone(),
            user(&format!("add hello.txt in {}", fx.remote_url())),
            None,
            None,
        )
        .await
        .unwrap();
    let run = run_id(&task.id);

    let a = spawn_worker(&doomed);
    tokio::time::timeout(Duration::from_secs(60), reached.notified())
        .await
        .expect("the crash point is reached");
    // Kill worker A: the run is left leased, mid-flight.
    a.handle.abort();
    assert!(a.handle.await.expect_err("aborted").is_cancelled());
    let view = doomed.runtime.view(run).await.unwrap().unwrap();
    assert_eq!(view.status, RunStatus::Runnable, "not finished: {view:#?}");
    if matches!(point, CrashPoint::InsideWriteFile) {
        // The file was written and the run's worktree holds it; add an edit of "an earlier
        // attempt" that only survives if the takeover reuses the same worktree instead of
        // starting over.
        let worktree = common::slot_dir(&fx.root, &task.id);
        assert_eq!(
            std::fs::read_to_string(worktree.join("hello.txt")).unwrap(),
            "hello\n",
            "the write is in the worktree before the takeover"
        );
        std::fs::write(worktree.join("wip.txt"), "earlier edit\n").unwrap();
    }

    // A subscription on the survivor's replica follows the run to the end.
    let mut events = survivor.backend.subscribe(&owner, &task.id);
    let first = events.next().await.expect("snapshot").unwrap();
    assert!(matches!(first, TaskEvent::Snapshot(_)));
    let b = spawn_worker(&survivor);
    let view = wait_for(&survivor.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
    })
    .await;
    assert_eq!(view.status, RunStatus::Done, "{view:#?}");
    let mut last = None;
    while let Some(Ok(event)) = tokio::time::timeout(Duration::from_secs(30), events.next())
        .await
        .expect("the subscription ends")
    {
        last = Some(event);
    }
    b.stop().await;
    match last {
        Some(TaskEvent::Status(u)) => assert_eq!(u.status.state, TaskState::Completed),
        other => panic!("expected the completed status last, got {other:?}"),
    }

    // Exactly one commit, one update of the branch, one pull request.
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.commits_ahead(&branches[0]), 1, "no duplicate commit");
    assert_eq!(fx.ref_updates(&branches[0]), 1, "no duplicate push");
    assert_eq!(
        fx.created_pulls().await.len(),
        1,
        "no duplicate pull request"
    );
    assert_eq!(fx.file_on(&branches[0], "hello.txt"), "hello");
    if matches!(point, CrashPoint::InsideWriteFile) {
        assert_eq!(
            fx.file_on(&branches[0], "wip.txt"),
            "earlier edit",
            "the takeover kept working in the same worktree"
        );
    }

    // The durable record has both artifacts and the URL.
    let task = survivor
        .backend
        .get(&owner, &task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status.state, TaskState::Completed);
    let names: Vec<_> = task
        .artifacts
        .clone()
        .unwrap()
        .iter()
        .filter_map(|a| a.name.clone())
        .collect();
    assert_eq!(
        names,
        [
            "checks",
            "checks",
            "branch",
            "files_changed",
            "pull_request"
        ]
    );
    let conversation: Conversation = serde_json::from_value(view.state).unwrap();
    assert!(
        conversation
            .artifacts
            .iter()
            .any(|a| a.name == "pull_request")
    );
    // Whatever the crash: one checks artifact per commit. The first names the commit the
    // worktree was at when the check ran; the second is bound to the pushed commit, once.
    let checks: Vec<_> = task
        .artifacts
        .unwrap()
        .into_iter()
        .filter(|a| a.name.as_deref() == Some("checks"))
        .collect();
    assert_eq!(checks.len(), 2, "no duplicate checks artifact: {checks:?}");
    let data: Vec<_> = checks
        .iter()
        .map(|a| match &a.parts[0].content {
            a2a::PartContent::Data(d) => d.clone(),
            other => panic!("data part expected, got {other:?}"),
        })
        .collect();
    assert_eq!(data[0]["passed"], true, "{data:?}");
    assert_eq!(
        data[0]["commit"],
        common::git(&fx.remote, &["rev-parse", "main"]).as_str()
    );
    let pushed = common::git(&fx.remote, &["rev-parse", &branches[0]]);
    assert_eq!(data[1]["passed"], true, "{data:?}");
    assert_eq!(
        data[1]["commit"],
        pushed.as_str(),
        "bound to the pushed commit"
    );
    assert_eq!(data[1]["tree"], data[0]["tree"]);
}

async fn crash_after_commit_and_push_was_journaled_repeats_nothing(store: DynStore) {
    crash_at(CrashPoint::AfterCommitAndPush, store).await;
}

/// The worker dies after the check ran, before the result reached the journal. The takeover runs
/// the check again and reports it once: one `checks` artifact, not two under different ids.
async fn crash_inside_run_checks_before_the_journal_emits_one_checks_artifact(store: DynStore) {
    crash_at(CrashPoint::InsideRunChecks, store).await;
}

async fn crash_inside_commit_and_push_before_the_journal_is_idempotent(store: DynStore) {
    crash_at(CrashPoint::InsideCommitAndPush, store).await;
}

async fn crash_inside_open_pull_request_before_the_journal_is_idempotent(store: DynStore) {
    crash_at(CrashPoint::InsideOpenPullRequest, store).await;
}

/// The crash the plan calls E6: the worker dies after a file was written and before the call was
/// journaled. The takeover runs `write_file` again in the same worktree (earlier edits kept), and
/// the run still delivers one commit, one push and one pull request.
async fn crash_during_write_file_reruns_on_the_same_worktree(store: DynStore) {
    crash_at(CrashPoint::InsideWriteFile, store).await;
}

// ------------------------------------------------------------ retries

/// A coder whose runtime retries transient failures quickly (the default
/// backoff is 1, 2, 4, 8 seconds).
fn coder_retrying(fx: &Fixture, model: DynModel, store: DynStore, max_attempts: u32) -> Coder {
    let events = BroadcastSink::default();
    let opts = options();
    let runtime = Runtime::builder(store)
        .agent(CoderAgent::new(model, "test-model", fx.env.clone()))
        .event_sink(events.clone())
        .concurrency(opts.concurrency)
        .lease_ttl(opts.lease_ttl)
        .poll_interval(opts.poll_interval)
        .retry(
            RetryPolicy::new(max_attempts)
                .with_backoff(Duration::from_millis(50), Duration::from_millis(100)),
        )
        .build();
    let backend = RuntimeTaskBackend::new(runtime.clone(), events, AGENT_NAME)
        .with_poll_interval(opts.poll_interval);
    Coder { runtime, backend }
}

/// Send `text` and follow the stream until the task stops.
async fn run_to_end(server: &Server, text: &str) -> Seen {
    run_message(server, user(text)).await
}

/// Send `message` and follow its task until the stream ends.
async fn run_message(server: &Server, message: Message) -> Seen {
    let mut stream = server
        .client
        .send_streaming_message(&request(message))
        .await
        .unwrap();
    let mut seen = Seen::default();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .expect("the stream ends")
    {
        seen.record(item.unwrap());
    }
    seen
}

// ------------------------------------------------------------ rate limits

/// A model gateway (`POST /responses`) that answers its first request
/// with `429` and `Retry-After: <hint_secs>`, then replies by *turn* (the
/// number of answers given, so a retried request gets the same answer as the
/// refused one would have). Every request is logged with its arrival time and status.
struct RateLimitedOnce {
    hint_secs: u64,
    replies: Vec<serde_json::Value>,
    log: Arc<Cell<Vec<(Instant, u16)>>>,
}

impl Respond for RateLimitedOnce {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        // The turn is the number of answers given so far: a chained request (`previous_response_id`)
        // carries only the new items, so counting the tool results in `input` would repeat a turn.
        let turn = self
            .log
            .read(|log| log.iter().filter(|(_, status)| *status == 200).count());
        let first = self.log.read(Vec::is_empty);
        let (status, template) = if first {
            (
                429,
                ResponseTemplate::new(429)
                    .insert_header("Retry-After", self.hint_secs.to_string().as_str())
                    .set_body_json(
                        json!({"error": {"message": "slow down", "type": "rate_limit_exceeded"}}),
                    ),
            )
        } else {
            match self.replies.get(turn) {
                Some(reply) => (200, common::model_response(request, reply)),
                None => (
                    500,
                    ResponseTemplate::new(500).set_body_string("script exhausted"),
                ),
            }
        };
        self.log.with(|log| log.push((Instant::now(), status)));
        template
    }
}

/// The model answers the first request with `429` and `Retry-After`. The
/// real OpenAI-compatible client carries the hint to the runtime
/// (`AgentError::Transient` with `retry_after`), which waits at least that long before the
/// retry (the policy's own backoff here is 50 ms), and the run then completes
/// with exactly one pull request.
async fn rate_limited_model_backs_off_and_completes(store: DynStore) {
    const HINT: Duration = Duration::from_secs(1);
    let fx = Fixture::new().await;
    let replies = vec![
        tool_reply(
            "c1",
            "prepare_workspace",
            json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
        ),
        tool_reply(
            "c2",
            "write_file",
            json!({"path": "hello.txt", "content": "hello\n"}),
        ),
        tool_reply(
            "c3",
            "run_checks",
            json!({"command": "test -f hello.txt && cat hello.txt"}),
        ),
        tool_reply(
            "c4",
            "commit_and_push",
            json!({"message": "feat: add hello.txt"}),
        ),
        tool_reply(
            "c5",
            "open_pull_request",
            json!({"title": "feat: add hello.txt", "body": "Adds hello.txt.\n\n## Verification\n- `test -f hello.txt`: passed"}),
        ),
        text_reply("Opened the pull request."),
    ];
    let log = Arc::new(Cell::new(Vec::new()));
    let gateway = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(RateLimitedOnce {
            hint_secs: HINT.as_secs(),
            replies,
            log: log.clone(),
        })
        .mount(&gateway)
        .await;
    let model: DynModel = Arc::new(
        ResponsesClient::new(ResponsesConfig::new(
            gateway.uri(),
            SecretString::from("test-key"),
        ))
        .unwrap(),
    );
    let server = Server::start(coder_retrying(&fx, model, store, 3)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, &format!("add hello.txt in {}", fx.remote_url())).await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?} {:#?}",
        seen.labels,
        seen.messages
    );
    let log = log.get();
    let statuses: Vec<u16> = log.iter().map(|(_, s)| *s).collect();
    assert_eq!(
        statuses,
        [429, 200, 200, 200, 200, 200, 200],
        "one rate limit, then the six turns of the script"
    );
    let waited = log[1].0.duration_since(log[0].0);
    assert!(
        waited >= HINT,
        "the retry came {waited:?} after the 429, before its Retry-After of {HINT:?}"
    );
    assert!(
        waited < HINT + Duration::from_secs(20),
        "and it did not wait much longer than asked: {waited:?}"
    );
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.commits_ahead(&branches[0]), 1);
    assert_eq!(
        fx.created_pulls().await.len(),
        1,
        "exactly one pull request"
    );
    assert!(seen.artifacts.iter().any(|(n, _)| n == "pull_request"));
}

// ------------------------------------------------------------------ cancel

// ------------------------------------------------ cancel: the model call and a command

/// A model that takes 30 s to answer a call (the provider is slow, or the connection hangs), and
/// counts the calls that are still alive: a call whose request was dropped is not.
struct StalledModel {
    inner: Arc<MockModel>,
    /// The call that stalls (0 is the first); the others answer from `inner` at once.
    stalls: usize,
    calls: AtomicUsize,
    /// Signalled when the stalled call has begun.
    begun: Notify,
    in_flight: AtomicUsize,
}

/// Counts a call for as long as it lives.
struct Alive<'a>(&'a AtomicUsize);

impl<'a> Alive<'a> {
    fn begin(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, SeqCst);
        Self(count)
    }
}

impl Drop for Alive<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

impl StalledModel {
    fn new(inner: &Arc<MockModel>, stalls: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: inner.clone(),
            stalls,
            calls: AtomicUsize::new(0),
            begun: Notify::new(),
            in_flight: AtomicUsize::new(0),
        })
    }

    async fn stall(&self) -> Option<Alive<'_>> {
        if self.calls.fetch_add(1, SeqCst) != self.stalls {
            return None;
        }
        let alive = Alive::begin(&self.in_flight);
        self.begun.notify_one();
        tokio::time::sleep(Duration::from_secs(30)).await;
        Some(alive)
    }
}

#[async_trait]
impl ModelClient for StalledModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        let _alive = self.stall().await;
        self.inner.complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let _alive = self.stall().await;
        self.inner.stream(req).await
    }
}

/// CancelTask on a task and how long it takes to end: until the client sees `canceled`, and until
/// the worker has nothing left running for it (the step that was cancelled has ended). Both within
/// 2 s, and the stream of the task ends.
async fn cancel_and_time(
    server: &Server,
    seen: &mut Seen,
    stream: &mut (impl futures::Stream<Item = Result<StreamResponse, a2a::A2AError>> + Unpin),
    worker: Worker,
) -> (Duration, Duration) {
    let cancelled_at = Instant::now();
    let canceled = server
        .client
        .cancel_task(&a2a::CancelTaskRequest {
            id: seen.task_id.clone(),
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    assert_eq!(canceled.status.state, TaskState::Canceled);
    while let Some(item) = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("the stream ends after the cancel")
    {
        seen.record(item.unwrap());
    }
    assert_eq!(
        seen.last_state,
        Some(TaskState::Canceled),
        "{:?}",
        seen.labels
    );
    let to_canceled = cancelled_at.elapsed();
    // The worker stops when its steps have: a step that went on with the model or the command
    // would hold it for 30 or 60 s.
    worker.stop().await;
    let to_idle = cancelled_at.elapsed();
    eprintln!("cancel to canceled: {to_canceled:?}, to the end of the step: {to_idle:?}");
    assert!(
        to_canceled < Duration::from_secs(2),
        "canceled within 2 s, took {to_canceled:?}"
    );
    assert!(
        to_idle < Duration::from_secs(2),
        "the step ended within 2 s, took {to_idle:?}"
    );
    (to_canceled, to_idle)
}

/// CancelTask while the model has not answered (it would take 30 s): the request is dropped, the
/// task ends `canceled` within 2 s, and the worker is free as soon as it does.
async fn a_cancel_ends_the_task_canceled_while_the_model_has_not_answered(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_text("never said");
    let model = StalledModel::new(&mock, 0);
    let dynamic: DynModel = model.clone();
    let coder = Coder::new(
        store,
        CoderAgent::new(dynamic, "test-model", fx.env.clone()),
        &options(),
    );
    let server = Server::start(coder).await;

    let mut stream = server
        .client
        .send_streaming_message(&request(user("say hello")))
        .await
        .unwrap();
    let mut seen = Seen::default();
    seen.record(stream.next().await.expect("snapshot").unwrap());
    let worker = spawn_worker(&server.coder);
    tokio::time::timeout(Duration::from_secs(20), model.begun.notified())
        .await
        .expect("the model call begins");
    assert_eq!(model.in_flight.load(SeqCst), 1);

    cancel_and_time(&server, &mut seen, &mut stream, worker).await;

    assert_eq!(
        model.in_flight.load(SeqCst),
        0,
        "the request was dropped, not left to finish"
    );
    assert_eq!(mock.requests().len(), 0, "the model never answered");
    let done = server
        .client
        .get_task(&a2a::GetTaskRequest {
            id: seen.task_id.clone(),
            history_length: None,
            tenant: None,
        })
        .await
        .unwrap();
    assert_eq!(done.status.state, TaskState::Canceled);
}

/// CancelTask while `run_command` is in a `sleep 60`: the command's process is killed at once, the
/// task ends `canceled` within 2 s, and the model is not asked again.
async fn a_cancel_ends_the_task_canceled_while_run_command_sleeps(store: DynStore) {
    let fx = Fixture::new().await;
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("sleep.pid");
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "run_command",
        // `exec` makes the shell the sleep: its pid is the process to find gone.
        json!({"command": format!("echo $$ > {}; exec sleep 60", pid_file.display())}),
    )])
    .push_text("never said");
    let server = Server::start(coder_with(&fx, &mock, store)).await;

    let mut stream = server
        .client
        .send_streaming_message(&request(user(&format!("look at {}", fx.remote_url()))))
        .await
        .unwrap();
    let mut seen = Seen::default();
    seen.record(stream.next().await.expect("snapshot").unwrap());
    let worker = spawn_worker(&server.coder);
    let sleeper = common::wait_for_pid(&pid_file).await;
    assert!(
        !common::process_gone(sleeper, true),
        "the sleep should be running"
    );

    cancel_and_time(&server, &mut seen, &mut stream, worker).await;

    assert!(
        common::wait_gone(sleeper, true, Duration::from_secs(2)).await,
        "the sleep (pid {sleeper}) is still there after the cancel"
    );
    assert_eq!(
        mock.requests().len(),
        2,
        "no model turn after the cancel: the prepare and the command"
    );
    assert!(fx.agent_branches().is_empty(), "nothing was pushed");
}

// ------------------------------------------------------- concurrent tasks

/// One scripted model per task, chosen by a marker in the task's text: two
/// runs interleave their model calls, so a single shared script cannot serve
/// both.
struct PerTaskModel {
    scripts: Vec<(&'static str, Arc<MockModel>)>,
}

impl PerTaskModel {
    fn pick(&self, req: &ModelRequest) -> &Arc<MockModel> {
        let text = format!("{:?}", req.messages);
        self.scripts
            .iter()
            .find(|(marker, _)| text.contains(marker))
            .map(|(_, model)| model)
            .expect("the conversation carries a task marker")
    }
}

#[async_trait]
impl ModelClient for PerTaskModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.pick(&req).complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.pick(&req).stream(req).await
    }
}

/// Two tasks on the same repository, advanced by one worker at the same time
/// (concurrency 2): each gets its own worktree and branch, and its own pull
/// request; the shared mirror serves both.
async fn two_concurrent_tasks_on_one_repo_get_two_branches_and_two_prs(store: DynStore) {
    let fx = Fixture::new().await;
    let (alpha, beta) = (Arc::new(MockModel::new()), Arc::new(MockModel::new()));
    common::happy_script_titled(&alpha, &fx.remote_url(), "feat: alpha");
    common::happy_script_titled(&beta, &fx.remote_url(), "feat: beta");
    let model: DynModel = Arc::new(PerTaskModel {
        scripts: vec![("task-alpha", alpha.clone()), ("task-beta", beta.clone())],
    });
    let coder = Coder::new(
        store,
        CoderAgent::new(model, "test-model", fx.env.clone()),
        &options(),
    );
    let owner = Caller::new("token-0");
    let a = coder
        .backend
        .submit(
            owner.clone(),
            user(&format!("task-alpha: add hello.txt in {}", fx.remote_url())),
            None,
            None,
        )
        .await
        .unwrap();
    let b = coder
        .backend
        .submit(
            owner.clone(),
            user(&format!("task-beta: add hello.txt in {}", fx.remote_url())),
            None,
            None,
        )
        .await
        .unwrap();
    assert_ne!(a.id, b.id);
    let worker = spawn_worker(&coder);
    for task in [&a, &b] {
        let view = wait_for(&coder.runtime, run_id(&task.id), "the run to finish", |v| {
            v.status.is_terminal()
        })
        .await;
        assert_eq!(view.status, RunStatus::Done, "{view:#?}");
    }
    worker.stop().await;

    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 2, "{branches:?}");
    for branch in &branches {
        assert_eq!(fx.commits_ahead(branch), 1, "{branch}");
        assert_eq!(fx.ref_updates(branch), 1, "{branch}");
        assert_eq!(fx.file_on(branch, "hello.txt"), "hello");
    }
    let mut heads: Vec<String> = fx
        .created_pulls()
        .await
        .iter()
        .map(|p| p["head"].as_str().unwrap().to_owned())
        .collect();
    heads.sort();
    assert_eq!(heads, branches, "one pull request per branch");
    let titles: std::collections::BTreeSet<String> = fx
        .created_pulls()
        .await
        .iter()
        .map(|p| p["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        titles,
        ["feat: alpha", "feat: beta"].map(String::from).into()
    );

    // Each task reports its own pull request.
    let mut urls = Vec::new();
    for (task, title) in [(&a, "feat: alpha"), (&b, "feat: beta")] {
        let task = coder.backend.get(&owner, &task.id).await.unwrap().unwrap();
        assert_eq!(task.status.state, TaskState::Completed, "{title}");
        let pr = task
            .artifacts
            .unwrap()
            .into_iter()
            .find(|a| a.name.as_deref() == Some("pull_request"))
            .unwrap_or_else(|| panic!("{title} has no pull_request artifact"));
        let a2a::PartContent::Data(data) = &pr.parts[0].content else {
            panic!("data part expected")
        };
        urls.push(data["url"].as_str().unwrap().to_owned());
        // The durable copy carries the link part too, and it is the same URL.
        assert_eq!(pr.parts.len(), 2, "{title}: {:?}", pr.parts);
        assert_eq!(
            pr.parts[1].content,
            a2a::PartContent::Url(data["url"].as_str().unwrap().to_owned()),
            "{title}"
        );
    }
    urls.sort();
    assert_eq!(urls, [PR_URL.to_owned(), common::pull_url(8)]);
    // Two workspaces (a directory each, beside the run's lock file) of one slot each, on two
    // different branches.
    let workspaces: Vec<_> = std::fs::read_dir(fx.root.join("workspaces"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(workspaces.len(), 2, "{workspaces:?}");
    for workspace in &workspaces {
        let slots = std::fs::read_dir(workspace).unwrap().count();
        assert_eq!(slots, 1, "{workspace:?}");
    }
}

// ----------------------------------------------------------------- GitHub 401

/// GitHub rejects the token when the coder opens the pull request. The model
/// cannot fix a bad credential, so the run must not "complete" without a pull
/// request: it fails, and the error says what to look at.
async fn a_github_401_fails_the_run_with_a_clear_message(store: DynStore) {
    let fx = Fixture::new().await;
    common::github_fails_with(&fx.github, 401, "Bad credentials").await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, &format!("add hello.txt in {}", fx.remote_url())).await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?} {:#?}",
        seen.labels,
        seen.messages
    );
    let error = seen
        .messages
        .iter()
        .find(|m| m.contains("Bad credentials"))
        .unwrap_or_else(|| panic!("the GitHub message is reported: {:#?}", seen.messages));
    assert!(
        error.contains("authentication failed") && error.contains("GITHUB_TOKEN"),
        "{error}"
    );
    assert!(
        !error.contains(common::GITHUB_TOKEN),
        "the token never appears in a message: {error}"
    );
    assert!(
        !seen.labels.iter().any(|l| l == "artifact:pull_request"),
        "{:?}",
        seen.labels
    );
    // The branch was pushed (git is the durable artifact) but no PR exists.
    assert_eq!(fx.agent_branches().len(), 1);
    assert!(fx.created_pulls().await.is_empty());
}

/// The same, for a process that is a GitHub App: GitHub (or the mint) refuses it, and what the run
/// ends with names the App's variables, not `GITHUB_TOKEN`.
async fn a_refused_github_app_fails_the_run_naming_its_own_variables(store: DynStore) {
    let fx = Fixture::new().await.with_credentials_hint(
        "the GitHub App's credentials (GITHUB_APP_ID, GITHUB_APP_INSTALLATION_ID and the private \
         key) are valid and that the App is installed on the repository with write access to its \
         contents and pull requests",
    );
    common::github_fails_with(&fx.github, 401, "Bad credentials").await;
    let mock = Arc::new(MockModel::new());
    happy_script(&mock, &fx.remote_url());
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, &format!("add hello.txt in {}", fx.remote_url())).await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:#?}",
        seen.messages
    );
    let error = seen
        .messages
        .iter()
        .find(|m| m.contains("Bad credentials"))
        .unwrap_or_else(|| panic!("the GitHub message is reported: {:#?}", seen.messages));
    assert!(
        error.contains("GITHUB_APP_ID") && error.contains("GITHUB_APP_INSTALLATION_ID"),
        "{error}"
    );
    assert!(
        !error.contains("GITHUB_TOKEN"),
        "not the other way's variable: {error}"
    );
}

// ------------------------------------------------------------- the A2A front

/// The coder's own router (not just `adam-a2a`'s) refuses a missing or wrong
/// token with 401 and never runs anything, while the agent card and
/// `/healthz` stay open.
async fn wrong_token_on_the_coder_router_is_401(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let coder = coder_with(&fx, &mock, store);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = coder.router(
        &format!("http://{addr}/").parse().unwrap(),
        AuthConfig::BearerTokens(vec![SecretString::from(TOKEN)]),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    for bearer in [None, Some("wrong"), Some(""), Some("coder-test-toke")] {
        let (status, response) = common::raw(addr, "POST", "/", bearer).await;
        assert_eq!(status, 401, "{bearer:?}: {response}");
        assert!(
            response
                .to_ascii_lowercase()
                .contains("www-authenticate: bearer"),
            "{response}"
        );
        assert!(!response.contains(TOKEN), "{response}");
    }
    // The right token gets past authentication (the task does not exist).
    let (status, response) = common::raw(addr, "POST", "/", Some(TOKEN)).await;
    assert_ne!(status, 401, "{response}");

    let (status, card) = common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(common::json_of(&card)["name"], "Adam", "{card}");
    assert!(card.contains(&format!("http://{addr}/")));
    let (status, _) = common::raw(addr, "GET", "/healthz", None).await;
    assert_eq!(status, 200);

    assert!(mock.requests().is_empty(), "no run was started");
}

// ------------------------------------------------------------------ secrets

/// Everything a client (or an operator reading the run) can see of a run:
/// the stream, the fetched task, the run's error, output and stored state, the
/// notes on disk.
async fn everything_visible(server: &Server, fx: &Fixture, seen: &Seen) -> String {
    let run = run_id(&seen.task_id);
    let view = server.coder.runtime.view(run).await.unwrap().unwrap();
    let task = server
        .client
        .get_task(&a2a::GetTaskRequest {
            id: seen.task_id.clone(),
            history_length: None,
            tenant: None,
        })
        .await
        .unwrap();
    let notes = std::fs::read_to_string(fx.root.join("coder").join(format!("{run}.json")))
        .unwrap_or_default();
    format!(
        "{:?}\n{:?}\n{:?}\n{}\n{:?} {:?} {}\n{notes}",
        seen.labels,
        seen.messages,
        seen.artifacts,
        serde_json::to_string(&task).unwrap(),
        view.error,
        view.output,
        view.state,
    )
}

fn assert_no_secret(haystack: &str, what: &str) {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    for secret in common::SECRETS {
        for form in [
            secret.to_owned(),
            b64.encode(secret),
            b64.encode(format!("x-access-token:{secret}")),
        ] {
            assert!(
                !haystack.contains(&form),
                "{what}: {form} appears in what a client can see:\n{haystack}"
            );
        }
    }
}

/// A failing check prints secrets (say a test dumps its environment): the
/// findings a client reads as the run's error, the tool result the model sees,
/// the notes and the progress lines are clean.
async fn secrets_in_check_output_never_reach_the_client(store: DynStore) {
    // The failing check prints secrets, as a test that dumps its environment would. The command
    // names each value in two halves, so that no secret is in the model's own call.
    let halves = |secret: &str| {
        let (head, tail) = secret.split_at(secret.len() / 2);
        format!("'{head}' '{tail}'")
    };
    let dump = format!(
        "printf 'GITHUB_TOKEN=%s%s\\nMODEL_API_KEY=%s%s\\ndb=postgres://u:%s%s@h/db\\n' {} {} {}; exit 1",
        halves(common::GITHUB_TOKEN),
        halves(common::MODEL_KEY),
        halves(common::DB_PASSWORD)
    );
    let fx = Fixture::with(|s| s.max_check_cycles = 1).await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c3",
        "run_checks",
        json!({"command": common::red(&dump)}),
    )])
    .push_text("The checks fail.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(&server, &format!("add hello.txt in {}", fx.remote_url())).await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Failed),
        "{:?}",
        seen.labels
    );
    let error = seen
        .messages
        .iter()
        .find(|m| m.contains("checks are failing and no pull request was opened"))
        .unwrap_or_else(|| panic!("no verdict in {:#?}", seen.messages));
    assert!(
        error.contains("GITHUB_TOKEN=[redacted: secret removed, do not reuse]")
            && error.contains("db=postgres://u:[redacted: secret removed, do not reuse]@h/db"),
        "the findings are kept, the secrets are not: {error}"
    );
    let results = tool_results(&mock.requests().last().unwrap().messages);
    let (_, seen_by_model, _) = results.iter().find(|(c, _, _)| c == "c3").unwrap();
    assert!(
        seen_by_model.contains("GITHUB_TOKEN=[redacted: secret removed, do not reuse]"),
        "{seen_by_model}"
    );
    assert_no_secret(seen_by_model, "the model's tool result");
    assert_no_secret(
        &everything_visible(&server, &fx, &seen).await,
        "check output",
    );
}

// -------------------------------------------------------------------- ownership

async fn another_caller_cannot_see_or_resume_the_task(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "q1",
        "questions",
        json!({"questions": [{"kind": "text", "prompt": "Which repo?"}]}),
    )]);
    let coder = coder_with(&fx, &mock, store);
    let worker = spawn_worker(&coder);
    let alice = Caller::new("token-0");
    let task = coder
        .backend
        .submit(alice.clone(), user("do something"), None, None)
        .await
        .unwrap();
    wait_for(&coder.runtime, run_id(&task.id), "waiting", |v| v.waiting).await;
    worker.stop().await;

    let bob = Caller::new("token-1");
    assert!(coder.backend.get(&bob, &task.id).await.unwrap().is_none());
    assert!(matches!(
        coder
            .backend
            .submit(bob.clone(), user("hi"), Some(task.id.clone()), None)
            .await,
        Err(BackendError::TaskNotFound(_))
    ));
    assert!(matches!(
        coder.backend.cancel(&bob, &task.id).await,
        Err(BackendError::TaskNotFound(_))
    ));
    let seen: Task = coder.backend.get(&alice, &task.id).await.unwrap().unwrap();
    assert_eq!(seen.status.state, TaskState::InputRequired);
}

// ------------------------------------------------------- asking with choices

/// The screen's catalog (the web's, version 9): the copy `adam-ui` pins.
const CATALOG: &str = include_str!("../../../crates/adam-ui/tests/fixtures/catalog-v9.json");
const CATALOG_LOCK: &str =
    include_str!("../../../crates/adam-ui/tests/fixtures/catalog-v9.lock.json");
const UI_CATALOG_EXTENSION: &str = "https://agents.vymalo.com/a2a/extensions/ui-catalog/v2";
const THREAD_TOOLS_EXTENSION: &str = "https://agents.vymalo.com/a2a/extensions/thread-tools/v1";

/// A first message from the person's screen: the text, the catalog's reference (`ui-catalog/v2`),
/// the catalog itself in the A2UI capabilities when `inline`, and the grant for the conversation's
/// tools when there is one.
fn from_the_screen(text: &str, inline: bool, grant: Option<serde_json::Value>) -> Message {
    let lock: serde_json::Value = serde_json::from_str(CATALOG_LOCK).unwrap();
    let mut catalog: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    // A screen sends a `ui-catalog/v2` document: the published version 2 gets `protocolVersion`, and the
    // digest is of what is sent.
    catalog["protocolVersion"] = json!("1.0");
    let digest = adam_ui::catalog_digest(&catalog).unwrap();
    let id = catalog["catalogId"].clone();
    let mut capabilities = json!({"supportedCatalogIds": [id.clone()]});
    if inline {
        capabilities["inlineCatalogs"] = json!([catalog]);
    }
    let mut metadata = json!({
        UI_CATALOG_EXTENSION: {
            "catalogId": id, "version": lock["version"], "digest": digest, "inline": inline},
        "a2uiRendererCapabilities": {"1.0": capabilities},
    });
    if let Some(grant) = grant {
        metadata[THREAD_TOOLS_EXTENSION] = grant;
    }
    let mut message = user(text);
    message.metadata = Some(
        metadata
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    message
}

/// The person's answers to the set `ask`, as the screen sends them: a text part and a data part of
/// `application/vnd.vymalo.questions-answer+json` on the task. `answers` is a list of `{id, values}`
/// (`values` the ids of the options picked).
fn answers_to(task: &str, ask: &str, answers: serde_json::Value) -> Message {
    let entries: Vec<serde_json::Value> = answers
        .as_array()
        .unwrap()
        .iter()
        .map(|a| json!({"id": a["id"], "choices": a["values"]}))
        .collect();
    let part = Part::data(json!({"askId": ask, "answers": entries}))
        .with_media_type(adam_a2a::QUESTIONS_ANSWER_MEDIA_TYPE);
    let mut message = Message::new(Role::User, vec![Part::text("(the answer)"), part]);
    message.task_id = Some(task.to_owned());
    // Every message of the screen says what it offers: an answer turn that did not would be in words.
    let catalog: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    message.metadata = Some(std::collections::HashMap::from([(
        "a2uiRendererCapabilities".to_owned(),
        json!({"1.0": {"supportedCatalogIds": [catalog["catalogId"].clone()]}}),
    )]));
    message
}

fn three_questions() -> adam_model::ToolCall {
    call(
        "choices-call-1",
        "questions",
        json!({
            "title": "Before I start",
            "questions": [
                {"id": "db", "kind": "single", "prompt": "Which database?",
                 "options": [{"id": "pg", "label": "Postgres"}, {"id": "sqlite", "label": "SQLite"}]},
                {"id": "auth", "kind": "single", "prompt": "Which login?",
                 "options": [{"id": "keycloak", "label": "Keycloak"}, {"id": "none", "label": "No login"}]},
                {"id": "deploy", "kind": "single", "prompt": "Where does it run?",
                 "options": [{"id": "k8s", "label": "Kubernetes"}, {"id": "compose", "label": "Docker Compose"}]}
            ]
        }),
    )
}

/// The `intro` of the set in the status parts: the lead and the reason a consent tool writes.
fn intro_of(parts: &[Part]) -> String {
    match &parts[1].content {
        a2a::PartContent::Data(set) => set["intro"].as_str().unwrap_or_default().to_owned(),
        other => panic!("the second part is the set: {other:?}"),
    }
}

/// What the client was told while the task waits: the status message's parts.
async fn status_parts(server: &Server, task_id: &str) -> Vec<Part> {
    let task = server
        .coder
        .backend
        .get(&Caller::new("token-0"), task_id)
        .await
        .unwrap()
        .unwrap();
    task.status.message.map(|m| m.parts).unwrap_or_default()
}

/// Send `message` and read the stream until the task waits (or ends).
async fn until_it_waits(server: &Server, message: Message) -> Seen {
    let mut stream = server
        .client
        .send_streaming_message(&request(message))
        .await
        .unwrap();
    let mut seen = Seen::default();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(30), stream.next())
        .await
        .expect("the stream ends when the task waits")
    {
        seen.record(item.unwrap());
    }
    seen
}

/// The person's screen (the orchestrator) sends the catalog inline; the coder asks three questions at
/// once as **one form**; the answers come back as one A2UI action and are what the model reads; it goes
/// on. Over HTTP, through the official client, so the metadata travels as an A2A server gets it.
async fn three_questions_as_one_form_the_answers_come_back_and_the_run_goes_on(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![three_questions()])
        .push_text("Going with Postgres, Keycloak and Compose.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = until_it_waits(
        &server,
        from_the_screen("[mock:choices] set up the project", true, None),
    )
    .await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(parts.len(), 2, "the question and its set: {parts:?}");
    assert_eq!(
        parts[0].as_text(),
        Some(
            "Before I start\n\
             1. Which database?: Postgres, SQLite, or your own answer\n\
             2. Which login?: Keycloak, No login, or your own answer\n\
             3. Where does it run?: Kubernetes, Docker Compose, or your own answer"
        )
    );
    assert_eq!(
        parts[1].media_type.as_deref(),
        Some("application/vnd.vymalo.questions+json")
    );
    let a2a::PartContent::Data(set) = &parts[1].content else {
        panic!("the second part is the set: {parts:?}");
    };
    assert_eq!(set["askId"], "ask-choices-call-1");
    assert_eq!(
        set["questions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["db", "auth", "deploy"]
    );
    // The model was offered the screen's tools beside the coder's.
    let offered: Vec<String> = mock.requests()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(
        offered[offered.len() - 15..],
        [
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add",
            "load_skill",
            "read_skill_file",
            "subagent_start",
            "subagent_send",
            "subagent_read",
            "subagent_edit",
            "subagent_close",
            "subagent_list",
            "current_time"
        ],
        "{offered:?}"
    );

    // The person answers all three with one action on the same task.
    let surface_id = set["askId"].as_str().unwrap();
    let response = server
        .client
        .send_message(&request(answers_to(
            &seen.task_id,
            surface_id,
            json!([
                {"id": "db", "values": ["pg"]},
                {"id": "auth", "values": ["keycloak"]},
                {"id": "deploy", "values": ["compose"]}
            ]),
        )))
        .await
        .unwrap();
    assert!(matches!(response, SendMessageResponse::Task(_)));
    let run = run_id(&seen.task_id);
    let view = wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > 3
    })
    .await;
    worker.stop().await;

    // What the model read as the result of its question, and what it said next.
    assert_eq!(
        mock.requests()[1].messages.last(),
        Some(&adam_model::Message::tool_result(
            "choices-call-1",
            "The person answered your questions (ask-choices-call-1):\n\
             - db \"Which database?\"\n  chose pg \"Postgres\"\n\
             - auth \"Which login?\"\n  chose keycloak \"Keycloak\"\n\
             - deploy \"Where does it run?\"\n  chose compose \"Docker Compose\""
        ))
    );
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(
        parts.first().and_then(Part::as_text),
        Some("Going with Postgres, Keycloak and Compose.")
    );
    assert_eq!(parts.len(), 1, "a plain text reply, no set");
    // The catalog came inline: it is in the run's context, the grant is not (none was sent).
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert!(state.context.contains_key("vymalo.ui.catalog"));
    assert!(!state.context.contains_key("vymalo.threadTools"));
}

/// The message only says which catalog is current; the grant lets the coder read it from the
/// conversation's tool endpoint (once), and the endpoint's tools are offered to the model.
async fn the_catalog_is_read_again_over_the_thread_tools_and_their_tools_are_offered(
    store: DynStore,
) {
    let lock: serde_json::Value = serde_json::from_str(CATALOG_LOCK).unwrap();
    let mut catalog: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    catalog["protocolVersion"] = json!("1.0");
    let digest = adam_ui::catalog_digest(&catalog).unwrap();
    let thread = adam_mcp_testkit::ThreadToolsServer::start(&["thread-token"]).await;
    thread.set_catalog(Some((
        catalog["catalogId"].as_str().unwrap(),
        lock["version"].as_u64().unwrap(),
        &digest,
        catalog.clone(),
    )));
    thread.add_tool(
        "relay__search",
        "Search the web.",
        json!({"type": "object"}),
        "found",
    );

    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![three_questions()]);
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let grant = json!({
        "url": thread.url("thread-1"), "token": "thread-token", "expiresAt": "2999-01-01T00:00:00Z"});

    let seen = until_it_waits(
        &server,
        from_the_screen("[mock:choices] set up the project", false, Some(grant)),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    assert_eq!(
        status_parts(&server, &seen.task_id).await.len(),
        2,
        "the form was drawn: the catalog was read again"
    );
    assert!(
        thread.catalog_requests().is_empty(),
        "a set needs no catalog"
    );
    let offered: Vec<String> = mock.requests()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(
        offered[offered.len() - 8..],
        [
            "subagent_start",
            "subagent_send",
            "subagent_read",
            "subagent_edit",
            "subagent_close",
            "subagent_list",
            "current_time",
            "relay__search"
        ],
        "the endpoint's tools come after the coder's own and its subagents': {offered:?}"
    );
    assert!(
        !offered.iter().any(|name| name == "get_ui_catalog"),
        "the model has `ui_catalog`, not the endpoint's twin of it: {offered:?}"
    );
    // The token went to the endpoint and nowhere the model or the client can read it.
    assert!(
        thread
            .authorizations()
            .iter()
            .all(|a| a == "Bearer thread-token")
    );
    assert!(!format!("{:?}", mock.requests()).contains("thread-token"));
    let client_saw = format!(
        "{:?}{:?}{:?}",
        seen.messages,
        seen.artifacts,
        status_parts(&server, &seen.task_id).await
    );
    assert!(!client_saw.contains("thread-token"), "{client_saw}");
}

/// A screen the coder cannot read (the catalog is only referenced and there is no grant): the form
/// cannot be drawn, so the options are in the question's text.
async fn a_screen_the_coder_cannot_read_gets_the_options_as_text(store: DynStore) {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![three_questions()]);
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);
    let seen = until_it_waits(
        &server,
        from_the_screen("[mock:choices] set up the project", false, None),
    )
    .await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(
        parts.len(),
        2,
        "the lines and the set, with no catalog: {parts:?}"
    );
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("1. Which database?")
            && text.contains("Postgres")
            && text.contains("3. Where does it run?"),
        "{text}"
    );
}

// -------------------------------------- another repository joins only with the person's yes

/// The names of the mirrors under `root` (`git/<host>/<owner>/<name>.git`): the repositories the
/// coder has fetched. A repository that was refused is never among them.
fn mirrors(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(hosts) = std::fs::read_dir(root.join("git")) else {
        return found;
    };
    for host in hosts.flatten() {
        for owner in std::fs::read_dir(host.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            for name in std::fs::read_dir(owner.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = name.file_name().to_string_lossy().into_owned();
                // The mirror's lock file sits beside it.
                if name.ends_with(".git") {
                    found.push(name);
                }
            }
        }
    }
    found.sort();
    found
}

/// The result the model was given for call `id`, as the last request it made had it.
fn result_of(mock: &MockModel, id: &str) -> (String, bool) {
    let requests = mock.requests();
    let last = requests.last().expect("the model was asked");
    tool_results(&last.messages)
        .into_iter()
        .find(|(call, _, _)| call == id)
        .map_or_else(
            || panic!("no result for {id}: {:?}", last.messages),
            |(_, text, is_error)| (text, is_error),
        )
}

/// A second repository: the model asks, the person is shown a question the tool wrote (the
/// repository, the reason, a form with a yes and a no), nothing is fetched while it waits, and the
/// person's yes, picked on the form, is what lets `prepare_workspace` add it. The grant is in the
/// run's notes.
async fn another_repository_joins_the_workspace_when_the_person_says_yes_on_the_form(
    store: DynStore,
) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "r2",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the shared greeting lives in greeting.txt there"}),
    )])
    .push_tool_calls(vec![call(
        "r3",
        "prepare_workspace",
        json!({"repo_url": library_url}),
    )])
    .push_tool_calls(vec![call(
        "r4",
        "read_file",
        json!({"path": "greeting.txt", "repo": "library"}),
    )])
    .push_text("The shared greeting is: hello from library.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let task = format!(
        "In {}, put our shared greeting into hello.txt.",
        fx.remote_url()
    );
    let seen = until_it_waits(&server, from_the_screen(&task, true, None)).await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::InputRequired),
        "{:?}",
        seen.labels
    );
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(parts.len(), 2, "the question and its set: {parts:?}");
    let a2a::PartContent::Data(set) = &parts[1].content else {
        panic!("the second part is the set: {parts:?}");
    };
    // The set opens with the lead and the reason, which the tool writes.
    let intro = set["intro"].as_str().unwrap();
    assert!(
        intro.contains("May I add the repository library") && intro.contains(&library_url),
        "{intro}"
    );
    assert!(
        intro.contains(r#"The agent says why: "the shared greeting lives in greeting.txt there""#),
        "{intro}"
    );
    assert_eq!(set["questions"][0]["id"], "consent");
    assert_eq!(
        set["questions"][0]["options"],
        json!([
            {"id": "yes", "label": "Yes, add library"},
            {"id": "no", "label": "No"}
        ])
    );
    // While it waits the second repository is not fetched, and is not granted.
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
    assert_eq!(
        mirrors(&fx.root),
        ["remote.git"],
        "only the repository the person named is fetched"
    );
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert_eq!(notes.named_repos.len(), 1, "{:?}", notes.named_repos);

    // The person picks yes in the set.
    let surface_id = set["askId"].as_str().unwrap();
    server
        .client
        .send_message(&request(answers_to(
            &seen.task_id,
            surface_id,
            json!([{"id": "consent", "values": ["yes"]}]),
        )))
        .await
        .unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 5
    })
    .await;
    worker.stop().await;

    assert_eq!(
        result_of(&mock, "r2").0,
        "The person answered your questions (ask-r2):\n\
         - consent \"Add library to this workspace?\"\n  chose yes \"Yes, add library\""
    );
    let (added, is_error) = result_of(&mock, "r3");
    assert!(!is_error && added.contains("slot: library"), "{added}");
    assert_eq!(
        result_of(&mock, "r4"),
        ("     1\thello from library\n[end: 1 lines]".into(), false)
    );
    assert_eq!(mirrors(&fx.root), ["library.git", "remote.git"]);
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert_eq!(notes.named_repos.len(), 2, "{:?}", notes.named_repos);
    assert_eq!(notes.consents.len(), 1);
    assert!(notes.consents[0].agreed && notes.consents[0].tool == "request_repository");
}

/// A no on the form adds nothing: the repository stays refused (the refusal sends the model back to
/// the tool), and asking again for the repository the person turned down is refused too, and nothing
/// of it is ever fetched.
async fn a_no_on_the_form_adds_nothing_and_is_not_asked_again(store: DynStore) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the greeting"}),
    )])
    .push_tool_calls(vec![call(
        "r2",
        "prepare_workspace",
        json!({"repo_url": library_url}),
    )])
    .push_tool_calls(vec![call(
        "r3",
        "request_repository",
        json!({"repo_url": library_url, "reason": "please"}),
    )])
    .push_text("I will carry on without it.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let task = format!(
        "In {}, put our shared greeting into hello.txt.",
        fx.remote_url()
    );
    let seen = until_it_waits(&server, from_the_screen(&task, true, None)).await;
    assert_eq!(seen.last_state, Some(TaskState::InputRequired));
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(parts.len(), 2, "the question and its form: {parts:?}");
    let a2a::PartContent::Data(set) = &parts[1].content else {
        panic!("the second part is the set: {parts:?}");
    };
    let surface_id = set["askId"].as_str().unwrap();

    server
        .client
        .send_message(&request(answers_to(
            &seen.task_id,
            surface_id,
            json!([{"id": "consent", "values": ["no"]}]),
        )))
        .await
        .unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 4
    })
    .await;
    worker.stop().await;

    let (refused, is_error) = result_of(&mock, "r2");
    assert!(
        is_error
            && refused.contains("not a repository the person named")
            && refused.contains("request_repository"),
        "{refused}"
    );
    let (again, is_error) = result_of(&mock, "r3");
    assert!(is_error && again.contains("declined"), "{again}");
    assert_eq!(
        mirrors(&fx.root),
        Vec::<String>::new(),
        "nothing was fetched"
    );
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert!(
        !notes.consents.is_empty() && notes.consents.iter().all(|c| !c.agreed),
        "{:?}",
        notes.consents
    );
}

/// A client that cannot draw the set answers in words, even with the label of the yes option, which
/// names the repository: words are never a yes, so the repository stays refused.
async fn words_are_no_yes_even_with_the_label_of_the_yes_option(store: DynStore) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the greeting"}),
    )])
    .push_tool_calls(vec![call(
        "r2",
        "prepare_workspace",
        json!({"repo_url": library_url}),
    )])
    .push_text("It is in.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = until_it_waits(
        &server,
        user(&format!(
            "In {}, put our shared greeting into hello.txt.",
            fx.remote_url()
        )),
    )
    .await;
    assert_eq!(seen.last_state, Some(TaskState::InputRequired));
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
    let parts = status_parts(&server, &seen.task_id).await;
    assert_eq!(parts.len(), 2, "the lines and the set: {parts:?}");
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("Add library to this workspace?")
            && text.contains("Yes, add library")
            && text.contains("No"),
        "{text}"
    );

    let mut follow = user("Yes, add library");
    follow.task_id = Some(seen.task_id.clone());
    server.client.send_message(&request(follow)).await.unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 3
    })
    .await;
    worker.stop().await;

    let (refused, is_error) = result_of(&mock, "r2");
    assert!(
        is_error && refused.contains("not a repository the person named"),
        "{refused}"
    );
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert_eq!(notes.named_repos.len(), 1, "{:?}", notes.named_repos);
    assert!(notes.consents.is_empty(), "{:?}", notes.consents);
}

/// Another agent's model asked the coder through the orchestrator (`ask_agent`): the message has a
/// thread-tools grant whose token names `ask:1`, beside it what the person wrote in the thread
/// (`person.said`), and no UI catalog. Nobody can agree there, so `request_repository` asks nobody:
/// the model reads why, the task is never `input-required` and completes, and the repository is
/// neither granted nor fetched. The repository the person's words name is named; the one only the
/// ask's text names is not. Over HTTP, through the official client, so the metadata travels as an
/// A2A server gets it.
async fn an_asked_coder_asks_nobody_for_consent_and_the_task_goes_on(store: DynStore) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the greeting"}),
    )])
    .push_text("I cannot add library without the person's yes.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    // The person's words, as the orchestrator carries them; the ask's text is the asking model's.
    let words = format!(
        "Please put our shared greeting into hello.txt of {}.",
        fx.remote_url()
    );
    let mut ask = user(&format!(
        "In {}, put our shared greeting into hello.txt, as acme/other has it.",
        fx.remote_url()
    ));
    ask.metadata = Some(std::collections::HashMap::from([(
        THREAD_TOOLS_EXTENSION.to_owned(),
        json!({"url": "http://127.0.0.1:1/thread-tools/thread-1/mcp",
               "token": common::thread_tools_token("ask:1"),
               "expiresAt": "2999-01-01T00:00:00Z",
               "person": {"said": [words], "omitted": 2}}),
    )]));
    let seen = until_it_waits(&server, ask).await;
    worker.stop().await;
    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    assert!(
        !seen.labels.iter().any(|l| l.ends_with("InputRequired")),
        "{:?}",
        seen.labels
    );
    let (said, is_error) = result_of(&mock, "r1");
    assert!(
        is_error && said.starts_with("No person is in this conversation"),
        "{said}"
    );
    let run = run_id(&seen.task_id);
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert!(notes.consents.is_empty());
    // Named by the person's words alone: the `acme/other` of the ask's text is not.
    assert_eq!(
        notes.named_repos,
        [adam_coder::tools::named::key_of_argument(&fx.remote_url()).unwrap()]
    );
    let view = server.coder.runtime.view(run).await.unwrap().unwrap();
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert_eq!(
        state.context["vymalo.caller"],
        json!({"caller": "ask:1", "depth": 1})
    );
    assert_eq!(
        state.context["vymalo.person"],
        json!({"said": [words], "omitted": 2})
    );
}

/// A bare "yes" or "no" typed to a consent set is no answer: the model may have asked
/// something else in the same turn. Nothing is recorded, the repository stays refused, and the tool
/// asks again instead of saying the person declined.
async fn a_bare_yes_or_no_to_a_text_question_is_no_answer(store: DynStore) {
    for word in ["yes", "no"] {
        let fx = Fixture::new().await;
        let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
        let library_url = library.to_string_lossy().into_owned();
        let mock = Arc::new(MockModel::new());
        mock.push_tool_calls(vec![call(
            "r1",
            "request_repository",
            json!({"repo_url": library_url, "reason": "the greeting"}),
        )])
        .push_tool_calls(vec![call(
            "r2",
            "prepare_workspace",
            json!({"repo_url": library_url}),
        )])
        .push_tool_calls(vec![call(
            "r3",
            "request_repository",
            json!({"repo_url": library_url, "reason": "the greeting, again"}),
        )]);
        let server = Server::start(coder_with(&fx, &mock, store.clone())).await;
        let worker = spawn_worker(&server.coder);

        let seen = until_it_waits(
            &server,
            user(&format!(
                "In {}, put our shared greeting into hello.txt.",
                fx.remote_url()
            )),
        )
        .await;
        let run = run_id(&seen.task_id);
        let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
        let mut follow = user(word);
        follow.task_id = Some(seen.task_id.clone());
        server.client.send_message(&request(follow)).await.unwrap();
        wait_for(&server.coder.runtime, run, "the run settles again", |v| {
            settled(v) && v.version > parked.version && mock.requests().len() == 3
        })
        .await;
        worker.stop().await;

        assert_eq!(result_of(&mock, "r1").0, word);
        let (refused, is_error) = result_of(&mock, "r2");
        assert!(
            is_error && refused.contains("not a repository the person named"),
            "{word}: {refused}"
        );
        let parts = status_parts(&server, &seen.task_id).await;
        let text = intro_of(&parts);
        assert!(
            text.contains("May I add the repository library")
                && text.contains("the greeting, again")
                && !text.contains("declined"),
            "{word}: {text}"
        );
        let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
        assert!(notes.consents.is_empty(), "{word}: {:?}", notes.consents);
    }
}

/// A message that is neither a yes nor a no ("wait") is no answer: nothing is recorded, the
/// repository stays refused for now, and the tool asks the same question again instead of
/// answering that the person declined.
async fn a_wait_is_no_answer_and_the_question_is_asked_again(store: DynStore) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "r1",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the greeting"}),
    )])
    .push_tool_calls(vec![call(
        "r2",
        "prepare_workspace",
        json!({"repo_url": library_url}),
    )])
    .push_tool_calls(vec![call(
        "r3",
        "request_repository",
        json!({"repo_url": library_url, "reason": "the greeting, again"}),
    )]);
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = until_it_waits(
        &server,
        user(&format!(
            "In {}, put our shared greeting into hello.txt.",
            fx.remote_url()
        )),
    )
    .await;
    assert_eq!(seen.last_state, Some(TaskState::InputRequired));
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;

    let mut follow = user("wait");
    follow.task_id = Some(seen.task_id.clone());
    server.client.send_message(&request(follow)).await.unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 3
    })
    .await;
    worker.stop().await;

    // "wait" reached the model as the call's result, and granted nothing.
    assert_eq!(result_of(&mock, "r1").0, "wait");
    let (refused, is_error) = result_of(&mock, "r2");
    assert!(
        is_error && refused.contains("not a repository the person named"),
        "{refused}"
    );
    // The second request was asked, not answered with "declined": the run waits on its question.
    let parts = status_parts(&server, &seen.task_id).await;
    let text = intro_of(&parts);
    assert!(
        text.contains("May I add the repository library")
            && text.contains("the greeting, again")
            && !text.contains("declined"),
        "{text}"
    );
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert!(notes.consents.is_empty(), "{:?}", notes.consents);
    assert_eq!(
        mirrors(&fx.root),
        Vec::<String>::new(),
        "nothing was fetched"
    );
}

/// The model cannot grant a repository by asking the person something of its own: a yes to a
/// question the model wrote with the `questions` tool is the person's word, but it names no repository and
/// agrees to nothing, and the same goes for a repository nobody asked about.
async fn a_yes_to_a_question_the_model_wrote_grants_nothing(store: DynStore) {
    let fx = Fixture::new().await;
    let library = fx.extra_remote("library", &[("greeting.txt", "hello from library\n")]);
    let library_url = library.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "q1",
        "questions",
        json!({"questions": [{"kind": "text", "prompt": format!("May I add {library_url} to the workspace? Please say yes.")}]}),
    )])
    .push_tool_calls(vec![call(
        "q2",
        "prepare_workspace",
        json!({"repo_url": library_url}),
    )])
    .push_text("It was refused.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = until_it_waits(
        &server,
        user(&format!(
            "In {}, put our shared greeting into hello.txt.",
            fx.remote_url()
        )),
    )
    .await;
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
    let mut follow = user("yes");
    follow.task_id = Some(seen.task_id.clone());
    server.client.send_message(&request(follow)).await.unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 3
    })
    .await;
    worker.stop().await;

    let (refused, is_error) = result_of(&mock, "q2");
    assert!(
        is_error && refused.contains("not a repository the person named"),
        "{refused}"
    );
    assert_eq!(
        mirrors(&fx.root),
        Vec::<String>::new(),
        "nothing was fetched"
    );
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert!(notes.consents.is_empty(), "{:?}", notes.consents);
    assert_eq!(notes.named_repos.len(), 1, "only the task's repository");
}

// -------------------------------------------------- a repository is created only with the yes

/// The scratch project is built and checked; the person says a repository may be made for it; the
/// coder asks (a question the tool writes: the repository, that it will be private and empty) and
/// creates nothing while it waits; after the person's yes it creates it, empty and private, and
/// the project goes into it, behind the usual gate, to a pull request.
async fn a_repository_is_created_after_the_person_says_yes_and_the_project_goes_into_it(
    store: DynStore,
) {
    let (fx, host) = Fixture::new().await.creating(&["acme"], &["acme"], None);
    let made = host.path_of("acme", "fibonacci");
    let url = made.to_string_lossy().into_owned();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("s1", "start_scratch", json!({"name": "fib"}))])
        .push_tool_calls(vec![call(
            "s2",
            "write_file",
            json!({"path": "fib.sh", "content": "echo 0 1 1 2 3 5 8\n"}),
        )])
        .push_tool_calls(vec![call(
            "s3",
            "write_file",
            json!({"path": "check.sh", "content": "test \"$(sh fib.sh)\" = \"0 1 1 2 3 5 8\"\n"}),
        )])
        .push_tool_calls(vec![call(
            "s4",
            "run_checks",
            json!({"command": "sh ./check.sh", "repo": "fib"}),
        )])
        .push_text("fib.sh is written and its check passes. Where should it go?")
        .push_tool_calls(vec![call(
            "c1",
            "create_repository",
            json!({"owner": "acme", "name": "fibonacci", "description": "The first seven Fibonacci numbers"}),
        )])
        .push_tool_calls(vec![call(
            "c2",
            "create_repository",
            json!({"owner": "acme", "name": "fibonacci", "description": "The first seven Fibonacci numbers"}),
        )])
        .push_tool_calls(vec![call("c3", "publish_scratch", json!({"repo_url": url}))])
        .push_tool_calls(vec![call(
            "c4",
            "commit_and_push",
            json!({"message": "feat: print the first fibonacci numbers", "repo": "fibonacci"}),
        )])
        .push_tool_calls(vec![call(
            "c5",
            "open_pull_request",
            json!({
                "title": "feat: print the first fibonacci numbers",
                "body": "Adds fib.sh.\n\n## Verification\n- `sh ./check.sh`: passed",
                "repo": "fibonacci",
            }),
        )])
        .push_text("Opened the pull request.");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = run_to_end(
        &server,
        "Write a fib.sh that prints the first 7 Fibonacci numbers. I'll give you a repo later.",
    )
    .await;
    assert_eq!(seen.last_state, Some(TaskState::InputRequired));
    let run = run_id(&seen.task_id);
    let mut parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;

    // The person asks for one to be made. The coder asks first, in the tool's words.
    let mut follow = user("Create acme/fibonacci for it and put it there.");
    follow.task_id = Some(seen.task_id.clone());
    server.client.send_message(&request(follow)).await.unwrap();
    parked = wait_for(&server.coder.runtime, run, "the run asks to create", |v| {
        v.waiting && v.version > parked.version && mock.requests().len() == 6
    })
    .await;
    let parts = status_parts(&server, &seen.task_id).await;
    let question = format!("{}\n{}", intro_of(&parts), parts[0].as_text().unwrap());
    assert!(
        question.contains("May I create the repository acme/fibonacci on github.com? It will be private and empty.")
            && question.contains("Description: \"The first seven Fibonacci numbers\"")
            && question.contains("Create acme/fibonacci"),
        "{question}"
    );
    assert!(
        host.created().is_empty(),
        "nothing is created while the person has not answered"
    );
    assert!(!made.exists());

    // Their yes, picked in the set of the question: that is what grants.
    let a2a::PartContent::Data(set) = &parts[1].content else {
        panic!("the second part is the set: {parts:?}");
    };
    let yes = answers_to(
        &seen.task_id,
        set["askId"].as_str().unwrap(),
        json!([{"id": "consent", "values": ["yes"]}]),
    );
    server.client.send_message(&request(yes)).await.unwrap();
    let done = wait_for(&server.coder.runtime, run, "the run to finish", |v| {
        v.status.is_terminal()
            || (v.waiting && v.version > parked.version && mock.requests().len() == 12)
    })
    .await;
    worker.stop().await;
    assert_ne!(done.status, RunStatus::Failed, "{:?}", done.error);

    let made_one = host.created();
    assert_eq!(made_one.len(), 1, "created once");
    assert!(made_one[0].private, "private by default");
    assert_eq!(
        made_one[0].description.as_deref(),
        Some("The first seven Fibonacci numbers")
    );
    let result = |id: &str| result_of(&mock, id);
    assert!(
        result("c1")
            .0
            .contains("chose yes \"Create acme/fibonacci\""),
        "{}",
        result("c1").0
    );
    let (created, is_error) = result("c2");
    assert!(
        !is_error && created.starts_with("Created acme/fibonacci (private, empty"),
        "{created}"
    );
    let (published, is_error) = result("c3");
    assert!(
        !is_error
            && published.contains("slot: fibonacci")
            && published.contains("The repository was empty"),
        "{published}"
    );
    // The repository: its first commit is empty, and the branch the work went through has the files.
    assert_eq!(common::git(&made, &["rev-list", "--count", "main"]), "1");
    let pulls = fx.created_pulls().await;
    assert_eq!(pulls.len(), 1, "{pulls:?}");
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert_eq!(notes.created_repos.len(), 1);
}

/// With a no nothing is made, the coder is told not to ask again and not to look for a way round,
/// and the run waits for the person.
async fn a_no_to_creating_a_repository_creates_nothing(store: DynStore) {
    let (fx, host) = Fixture::new().await.creating(&["acme"], &["acme"], None);
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        "create_repository",
        json!({"owner": "acme", "name": "fibonacci"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "create_repository",
        json!({"owner": "acme", "name": "fibonacci"}),
    )])
    .push_text("Understood: I will not create it. Which repository should I use?");
    let server = Server::start(coder_with(&fx, &mock, store)).await;
    let worker = spawn_worker(&server.coder);

    let seen = until_it_waits(
        &server,
        from_the_screen("Make a repository for acme called fibonacci.", true, None),
    )
    .await;
    assert_eq!(seen.last_state, Some(TaskState::InputRequired));
    let run = run_id(&seen.task_id);
    let parked = wait_for(&server.coder.runtime, run, "the run waits", |v| v.waiting).await;
    // A no is the form's: words are never a no.
    let parts = status_parts(&server, &seen.task_id).await;
    let a2a::PartContent::Data(set) = &parts[1].content else {
        panic!("the second part is the set: {parts:?}");
    };
    let surface_id = set["askId"].as_str().unwrap();
    server
        .client
        .send_message(&request(answers_to(
            &seen.task_id,
            surface_id,
            json!([{"id": "consent", "values": ["no"]}]),
        )))
        .await
        .unwrap();
    wait_for(&server.coder.runtime, run, "the run settles again", |v| {
        settled(v) && v.version > parked.version && mock.requests().len() == 3
    })
    .await;
    worker.stop().await;

    let (told, is_error) = result_of(&mock, "c2");
    assert!(
        is_error && told.contains("declined") && told.contains("Do not ask again"),
        "{told}"
    );
    assert!(host.created().is_empty());
    let notes = fx.env.notes.load(&run.to_string()).await.unwrap();
    assert!(notes.created_repos.is_empty() && notes.consents.iter().all(|c| !c.agreed));
}

// ------------------------------------------------------- one suite per store

/// What a tool call was given and answered goes into its step (ADR 0011), and the process's secrets
/// are scrubbed from both first: the model's own arguments carry a token (a model that was told one,
/// or found one), and no event of the run holds it.
#[tokio::test]
async fn a_steps_input_and_output_carry_the_call_and_never_a_secret_the_process_holds() {
    use adam_runtime::{CollectingSink, RunEvent, StepEvent, StepState};

    let fx = Fixture::new().await;
    let token = common::GITHUB_TOKEN;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("s1", "start_scratch", json!({"name": "notes"}))])
        .push_tool_calls(vec![call(
            "s2",
            "write_file",
            json!({"path": "t.txt", "content": format!("token={token}\n")}),
        )])
        .push_tool_calls(vec![call(
            "s3",
            "run_checks",
            json!({"command": format!("echo checked {token}")}),
        )])
        .push_text("done");
    let model: DynModel = mock.clone();
    let sink = CollectingSink::new();
    let runtime = Runtime::builder(Arc::new(MemoryStore::new()))
        .agent(CoderAgent::new(model, "test-model", fx.env.clone()))
        .event_sink(sink.clone())
        .poll_interval(Duration::from_millis(20))
        .build();
    let run = runtime
        .start(
            AGENT_NAME,
            adam_llm_agent::user_message("scratch something"),
            None,
        )
        .await
        .expect("start");
    let (stop, rx) = oneshot::channel::<()>();
    let worker = {
        let runtime = runtime.clone();
        tokio::spawn(async move {
            let _ = runtime
                .run_worker(async {
                    let _ = rx.await;
                })
                .await;
        })
    };
    // The coder's last words ("done") ask nothing and nothing is left undelivered in a repository, so
    // the run is complete: that is its end here.
    wait_for(&runtime, run, "the run to end", |v| v.status.is_terminal()).await;
    let _ = stop.send(());
    worker.await.unwrap();

    let steps: Vec<StepEvent> = sink
        .events_for(run)
        .into_iter()
        .filter_map(|e| match e {
            RunEvent::Step(step) if step.id.starts_with("tool:") => Some(step),
            _ => None,
        })
        .collect();
    let of = |id: &str, end: bool| {
        steps
            .iter()
            .find(|s| s.id == id && s.state.is_end() == end)
            .unwrap_or_else(|| panic!("no {id} (end: {end}) in {steps:#?}"))
    };
    // The arguments are there, with the token replaced.
    let wrote = of("tool:s2", false).input.as_ref().expect("an input");
    assert_eq!(wrote["path"], "t.txt");
    assert_eq!(
        wrote["content"],
        "token=[redacted: secret removed, do not reuse]\n"
    );
    let checked = of("tool:s3", false).input.as_ref().expect("an input");
    assert_eq!(
        checked["command"],
        "echo checked [redacted: secret removed, do not reuse]"
    );
    // The answer of a check is its output, and it is ended as completed with it.
    let done = of("tool:s3", true);
    assert_eq!(done.state, StepState::Completed);
    let output = done.output.as_ref().expect("an output");
    assert!(
        output
            .text
            .contains("checked [redacted: secret removed, do not reuse]"),
        "{}",
        output.text
    );
    assert!(!output.error);
    // And nowhere in the run's events, whatever they are, is the token.
    let everything = serde_json::to_string(
        &sink
            .events_for(run)
            .iter()
            .map(|e| serde_json::to_value(e).unwrap())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(!everything.contains(token), "{everything}");
}

/// A gateway that answers each request with the next reply of a script, as a stream or as JSON as the
/// request asks: the coder and its subagents call one after the other, so one queue is the script.
struct Scripted(Cell<std::collections::VecDeque<serde_json::Value>>);

impl Respond for Scripted {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        match self.0.with(|q| q.pop_front()) {
            Some(reply) => common::model_response(request, &reply),
            None => ResponseTemplate::new(500).set_body_string("script exhausted"),
        }
    }
}

/// `reply` with the usage of `prompt` and `completion` tokens, of which `cached` were read from the
/// gateway's cache and `reasoning` spent on reasoning, as the Responses API says them.
fn with_usage(
    mut reply: serde_json::Value,
    prompt: u64,
    completion: u64,
    cached: u64,
    reasoning: u64,
) -> serde_json::Value {
    reply["usage"] = json!({
        "input_tokens": prompt, "output_tokens": completion,
        "total_tokens": prompt + completion,
        "input_tokens_details": {"cached_tokens": cached},
        "output_tokens_details": {"reasoning_tokens": reasoning},
    });
    reply
}

/// `usage/v1` end to end, offline: the coder over the Responses client against a scripted
/// gateway whose answers say their usage (streamed, so the usage is the last chunk's), and its
/// shipped `explorer`. A client that activated the extension reads one report per model call, on a
/// `working` status with no message: the coder's own calls with no step, the explorer's under the
/// step of the coder's call that started it; provider `openai`, the alias as the model, the
/// reasoning and cached tokens the gateway said, and the window the deployment configured. The task
/// ends waiting for the person (the coder delivered nothing) and carries its totals.
#[tokio::test]
async fn the_tokens_of_the_coder_and_its_explorer_reach_an_activated_client() {
    use adam_a2a::USAGE_EXTENSION;

    let fx = Fixture::new().await;
    let gateway = MockServer::start().await;
    let script = vec![
        with_usage(
            tool_reply(
                "x1",
                "subagent_start",
                json!({"agent": "explorer", "description": "look",
                       "prompt": "where is the greeting?", "mode": "one_shot", "wait": true}),
            ),
            1000,
            50,
            800,
            20,
        ),
        with_usage(text_reply("README.md:1 says hello."), 300, 10, 0, 4),
        with_usage(text_reply("The README says hello."), 1100, 12, 1000, 0),
    ];
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(Scripted(Cell::new(script.into())))
        .mount(&gateway)
        .await;
    let model: DynModel = Arc::new(
        ResponsesClient::new(ResponsesConfig::new(
            gateway.uri(),
            SecretString::from("test-key"),
        ))
        .unwrap()
        .with_context_window("test-model", 131_072),
    );
    let coder = Coder::new(
        Arc::new(MemoryStore::new()),
        CoderAgent::new(model, "test-model", fx.env.clone()),
        &options(),
    );
    let caller = Caller::new("token-0").with_extensions([USAGE_EXTENSION]);
    let task = coder
        .backend
        .submit(caller.clone(), user("where is the greeting?"), None, None)
        .await
        .unwrap();
    let mut stream = coder.backend.subscribe(&caller, &task.id);
    let worker = spawn_worker(&coder);
    let mut reports = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .expect("the stream ends")
    {
        if let TaskEvent::Status(update) = item.unwrap()
            && let Some(report) = update
                .metadata
                .as_ref()
                .and_then(|m| m.get(USAGE_EXTENSION))
        {
            assert_eq!(update.status.state, TaskState::Working);
            assert!(update.status.message.is_none(), "{update:?}");
            reports.push(report.clone());
        }
    }
    worker.stop().await;

    assert_eq!(reports.len(), 3, "{reports:#?}");
    let explorer_step = "tool:x1";
    assert!(reports[0].get("stepId").is_none(), "{}", reports[0]);
    assert_eq!(reports[1]["stepId"], explorer_step, "{}", reports[1]);
    assert!(reports[2].get("stepId").is_none(), "{}", reports[2]);
    for report in &reports {
        assert_eq!(report["provider"], "openai");
        assert_eq!(report["model"], "test-model");
        assert_eq!(report["contextWindow"], 131_072);
    }
    assert_eq!(reports[0]["inputTokens"], 1000);
    assert_eq!(reports[0]["outputTokens"], 50);
    assert_eq!(reports[0]["totalTokens"], 1050);
    assert_eq!(reports[0]["cachedInputTokens"], 800);
    assert_eq!(reports[0]["reasoningTokens"], 20);
    let mut ids: Vec<&str> = reports
        .iter()
        .map(|r| r["call"].as_str().unwrap())
        .collect();
    ids.dedup();
    assert_eq!(ids.len(), 3);

    // "The README says hello." asks nothing, so the task is complete; it carries the totals as a
    // task that waits does.
    let ended = coder.backend.get(&caller, &task.id).await.unwrap().unwrap();
    assert_eq!(ended.status.state, TaskState::Completed);
    let totals = &ended.metadata.as_ref().expect("the totals")[USAGE_EXTENSION]["totals"];
    assert_eq!(
        totals,
        &json!([{"provider": "openai", "model": "test-model",
                 "inputTokens": 2400, "outputTokens": 72, "totalTokens": 2472,
                 "reasoningTokens": 24, "cachedInputTokens": 1800}])
    );
}

/// What the task of a run that ran two commands (`sleep 0.3` and `sleep 0.2`) in the environment `fake`
/// carries under `usage/v1`, whoever reads it.
async fn usage_of_two_commands(fx: &Fixture) -> serde_json::Value {
    use adam_a2a::USAGE_EXTENSION;

    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "w1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c1",
        "run_command",
        json!({"command": "sleep 0.3; echo first"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "run_command",
        json!({"command": "sleep 0.2; echo second"}),
    )])
    .push_text("Both commands printed.");
    let coder = coder_with(fx, &mock, Arc::new(MemoryStore::new()));
    // A caller that did not activate the extension: the totals are data on the task all the same.
    let caller = Caller::new("token-0");
    let task = coder
        .backend
        .submit(
            caller.clone(),
            user(&format!(
                "In {} (base branch main), run two commands.",
                fx.remote_url()
            )),
            None,
            None,
        )
        .await
        .unwrap();
    let mut stream = coder.backend.subscribe(&caller, &task.id);
    let worker = spawn_worker(&coder);
    while tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .expect("the stream ends")
        .is_some()
    {}
    worker.stop().await;
    let ended = coder.backend.get(&caller, &task.id).await.unwrap().unwrap();
    assert_eq!(ended.status.state, TaskState::Completed, "{ended:?}");
    ended.metadata.expect("the usage")[USAGE_EXTENSION].clone()
}

/// `usage/v1`'s `sandbox` end to end, offline (ADR 0043): the coder over a run pod (a fake environment
/// that says it is one, of 250m and 512Mi) runs two commands, and the task, read after it ended,
/// carries the time they ran beside its totals, weighted by the pod's shape, as one entry.
#[tokio::test]
async fn the_time_of_the_coders_commands_in_a_run_pod_is_the_tasks_sandbox_usage() {
    let fx = Fixture::new().await;
    let fake = common::FakeEnvironment::new(Some(&fx.root));
    fake.session.as_pod(Some(250), Some(512 * 1024 * 1024));
    let fx = fx.using(fake.clone());

    let usage = usage_of_two_commands(&fx).await;
    assert!(usage["totals"].is_array(), "{usage}");
    let sandbox = &usage["sandbox"];
    assert_eq!(sandbox["environment"], "kubernetes", "{usage}");
    let entries = sandbox["usage"].as_array().expect("measured: a usage");
    assert_eq!(entries.len(), 1, "one shape: {usage}");
    assert_eq!(entries[0]["cpuMillis"], 250);
    assert_eq!(entries[0]["memoryBytes"], 536_870_912);
    assert_eq!(entries[0]["commands"], 2);
    let milliseconds = entries[0]["milliseconds"].as_u64().unwrap();
    assert!(
        (500..60_000).contains(&milliseconds),
        "the wall time of the two commands: {usage}"
    );
}

/// The same run in the coder's own container: the task says where the commands ran and no time. That
/// is *not measured*, which a reader must not take for zero.
#[tokio::test]
async fn the_coders_commands_in_its_own_container_are_reported_as_not_measured() {
    let fx = Fixture::new().await;
    let usage = usage_of_two_commands(&fx).await;
    assert_eq!(usage["sandbox"], json!({"environment": "local"}), "{usage}");
}

/// As a GitHub App the coder commits and publishes through the host's API: the branch holds the
/// host's commit (signed there), on exactly the files the checks passed on, and the pull request is
/// opened. Not a `git push` of the run's own commit.
#[tokio::test]
async fn as_a_github_app_the_coder_publishes_through_the_api_and_opens_the_pull_request() {
    let fx = Fixture::signing().await;
    fx.commit_to_main("greet.sh", "echo \"helo world\"\n");
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "f1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "f3",
        "apply_patch",
        json!({"patch": "--- a/greet.sh\n+++ b/greet.sh\n@@ -1 +1 @@\n-echo \"helo world\"\n+echo \"hello world\"\n"}),
    )])
    .push_tool_calls(vec![call(
        "f4",
        "run_checks",
        json!({"command": "test \"$(sh greet.sh)\" = 'hello world'"}),
    )])
    .push_tool_calls(vec![call(
        "f5",
        "commit_and_push",
        json!({"message": "fix: spell hello"}),
    )])
    .push_tool_calls(vec![call(
        "f6",
        "open_pull_request",
        json!({"title": "fix: spell hello", "body": "Fixes the typo.\n\n## Verification\n- `sh greet.sh`: hello world"}),
    )])
    .push_text("Opened the pull request.");
    let server = Server::start(coder_with(&fx, &mock, Arc::new(MemoryStore::new()))).await;
    let worker = spawn_worker(&server.coder);
    let seen = run_to_end(
        &server,
        &format!(
            "In {} (base branch main) fix the spelling in greet.sh",
            fx.remote_url()
        ),
    )
    .await;
    worker.stop().await;

    assert_eq!(
        seen.last_state,
        Some(TaskState::Completed),
        "{:?}",
        seen.labels
    );
    let branches = fx.agent_branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert_eq!(fx.file_on(&branches[0], "greet.sh"), "echo \"hello world\"");
    assert_eq!(fx.commits_ahead(&branches[0]), 1);
    // The commit on the branch is the host's, not the run's: it carries no author of ours.
    let author = common::git(&fx.remote, &["log", "-1", "--format=%an", &branches[0]]);
    assert_eq!(author, common::SIGNING_HOST);
    // The checks verdict is bound to the commit that is on the branch.
    let pushed = common::git(&fx.remote, &["rev-parse", &branches[0]]);
    let checks: Vec<_> = seen
        .artifacts
        .iter()
        .filter(|(n, _)| n == "checks")
        .collect();
    let a2a::PartContent::Data(bound) = &checks.last().unwrap().1.parts[0].content else {
        panic!("data part expected")
    };
    assert_eq!(bound["passed"], true, "{bound}");
    assert_eq!(bound["commit"], pushed.as_str(), "{bound}");
    assert_eq!(fx.created_pulls().await.len(), 1);
}

/// Every case runs once per store: in memory always, and on PostgreSQL when
/// `ADAM_TEST_POSTGRES_URL` is set (each case gets a private database).
macro_rules! coder_suite {
    ($module:ident, $make:path) => {
        mod $module {
            coder_suite!(@cases $make;
                add_hello_txt_streams_working_progress_checks_artifact_completed,
                the_coder_fixes_a_line_with_apply_patch_and_opens_the_pull_request,
                the_coder_shares_the_svg_it_made_as_an_a2a_file_artifact,
                a_scratch_run_that_made_and_shared_a_file_completes_without_a_pull_request,
                a_scratch_file_that_was_not_shared_does_not_complete_the_run,
                a_run_in_a_repository_that_shared_a_file_but_opened_no_pull_request_still_waits,
                a_scratch_project_is_published_to_the_repository_the_person_names,
                questions_parks_and_an_a2a_follow_up_resumes,
                a_plain_text_stop_is_a_question_and_the_answer_resumes_the_run,
                a_firing_that_stops_on_a_question_fails_instead_of_waiting,
                a_question_is_answered_from_a_look_around_and_costs_no_check_cycles,
                an_answer_that_asks_nothing_completes_the_task,
                work_left_in_a_worktree_is_not_finished_by_a_statement,
                a_limited_coder_run_with_undelivered_work_fails,
                a_limited_coder_run_with_a_prepared_untouched_worktree_fails,
                a_limited_coder_run_with_nothing_owed_completes_and_never_parks,
                a_scratch_project_is_found_again_by_the_next_task_of_the_conversation,
                the_environment_is_sealed_when_a_project_is_started_and_when_one_is_taken_over,
                a_stop_without_text_asks_what_to_do,
                an_empty_stop_after_work_does_not_ask_for_the_repository,
                a_turn_cut_while_thinking_is_continued_and_never_asks,
                turns_cut_while_thinking_past_the_bound_fail_the_coder_run,
                red_checks_with_cycles_left_then_text_is_a_question,
                a_repository_in_quoted_findings_is_not_named,
                checks_without_a_pull_request_then_text_is_a_question,
                an_invented_repository_is_refused_and_the_model_must_ask,
                a_message_in_the_context_of_a_parked_run_continues_it,
                a_run_parked_by_a_plain_text_stop_can_be_canceled,
                red_checks_n_times_fail_the_run_with_the_findings_and_no_pr,
                a_model_that_still_asks_for_the_removed_tool_gets_the_unknown_tool_answer,
                a_pull_request_with_red_checks_needs_explicit_acceptance,
                crash_after_commit_and_push_was_journaled_repeats_nothing,
                crash_inside_run_checks_before_the_journal_emits_one_checks_artifact,
                crash_inside_commit_and_push_before_the_journal_is_idempotent,
                crash_inside_open_pull_request_before_the_journal_is_idempotent,
                crash_during_write_file_reruns_on_the_same_worktree,
                rate_limited_model_backs_off_and_completes,
                a_cancel_ends_the_task_canceled_while_the_model_has_not_answered,
                a_cancel_ends_the_task_canceled_while_run_command_sleeps,
                two_concurrent_tasks_on_one_repo_get_two_branches_and_two_prs,
                a_github_401_fails_the_run_with_a_clear_message,
                a_refused_github_app_fails_the_run_naming_its_own_variables,
                secrets_in_check_output_never_reach_the_client,
                wrong_token_on_the_coder_router_is_401,
                another_caller_cannot_see_or_resume_the_task,
                a_second_task_continues_the_first_tasks_branch_and_pull_request,
                three_questions_as_one_form_the_answers_come_back_and_the_run_goes_on,
                the_catalog_is_read_again_over_the_thread_tools_and_their_tools_are_offered,
                a_screen_the_coder_cannot_read_gets_the_options_as_text,
                another_repository_joins_the_workspace_when_the_person_says_yes_on_the_form,
                a_no_on_the_form_adds_nothing_and_is_not_asked_again,
                words_are_no_yes_even_with_the_label_of_the_yes_option,
                an_asked_coder_asks_nobody_for_consent_and_the_task_goes_on,
                a_bare_yes_or_no_to_a_text_question_is_no_answer,
                a_wait_is_no_answer_and_the_question_is_asked_again,
                a_yes_to_a_question_the_model_wrote_grants_nothing,
                a_repository_is_created_after_the_person_says_yes_and_the_project_goes_into_it,
                a_no_to_creating_a_repository_creates_nothing,
                a_continued_task_refuses_what_only_the_model_or_a_fence_mentions,
                a_continued_task_with_red_checks_leaves_the_branch_and_its_pull_request_alone,
                a_continued_task_finds_the_branch_in_the_history_when_the_earlier_notes_are_gone,
            );
        }
    };
    (@cases $make:path; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn $case() {
                let Some(backing) = $make().await else {
                    eprintln!("skipped: store not configured");
                    return;
                };
                super::$case(backing.store()).await;
                backing.finish().await;
            }
        )+
    };
}

coder_suite!(memory, super::memory_backing);
coder_suite!(postgres, super::postgres_backing);
