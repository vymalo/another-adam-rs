//! Shared fixture: a local bare git repository as the remote, a mock GitHub for
//! pull requests, and helpers to script the model. Everything is offline.
#![allow(dead_code)]

use adam_cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use a2a::{Message as A2aMessage, Part, Role};
use adam_a2a_runtime::vymalo_inbound;
use adam_code_host_github::GitHub;
use adam_coder::{CoderSettings, Redactor, ToolEnv};
use adam_model::ToolCall;
use adam_runtime::Inbound;
use adam_workspace::{
    CodeHost, CreatedRepository, DynCodeHost, DynEnvironment, DynGitCredentials, EnvDescription,
    EnvError, EnvKind, EnvProgress, EnvSession, EnvStep, Environment, ExecId, ExecSpec,
    GitCredentials, LocalSession, MergePullRequest, MergedPullRequest, NewPullRequest,
    NewRepository, OwnerKind, PreparedCommand, PullRequest, RepoRef, RunWorkspace, SandboxShape,
    ScopedToken, WorkspaceError, Workspaces,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub mod pg;

/// Kills the process group `0` leads when it goes out of scope, so that a test that fails leaves
/// nothing running.
pub struct GroupGuard(pub u32);

impl Drop for GroupGuard {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-s", "KILL", "--"])
            .arg(format!("-{}", self.0))
            .status();
    }
}

/// What somebody types (or a client sends as a text part): the message as the A2A layer makes it.
/// Whatever it says, it is not a form's answer.
pub fn typed_message(text: &str) -> Inbound {
    let message = A2aMessage::new(Role::User, vec![Part::text(text)]);
    vymalo_inbound(&message).expect("text reads as text")
}

/// The token of a thread-tools grant as the orchestrator mints it for `caller` (`main`, or `ask:<n>`
/// for an agent another agent asked): a JWS whose claims say who the message was sent for. The
/// signature is not read by the agent.
pub fn thread_tools_token(caller: &str) -> String {
    use base64::Engine as _;
    let segment = |v: Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string().as_bytes())
    };
    let depth = u8::from(caller != "main");
    format!(
        "{}.{}.c2lnbmF0dXJl",
        segment(json!({"alg": "HS256", "typ": "JWT", "kid": "0123456789abcdef"})),
        segment(
            json!({"iss": "orch", "aud": "thread-tools", "sub": "thread-1", "job": 1,
                       "agt": "coder", "caller": caller, "depth": depth, "jti": "m-1",
                       "iat": 1_790_856_000, "exp": 1_790_863_200})
        ),
    )
}

/// A message the orchestrator sends with a thread-tools grant for `caller` and no UI catalog: the
/// message as the A2A layer makes it. The endpoint refuses every connection,
/// so the run is offered none of its tools.
pub fn message_for(caller: &str, text: &str) -> Inbound {
    let mut message = A2aMessage::new(Role::User, vec![Part::text(text)]);
    message.metadata = Some(HashMap::from([(
        adam_a2a::THREAD_TOOLS_EXTENSION.to_owned(),
        json!({"url": "http://127.0.0.1:1/thread-tools/thread-1/mcp",
               "token": thread_tools_token(caller), "expiresAt": "2999-01-01T00:00:00Z"}),
    )]));
    vymalo_inbound(&message).expect("text reads as text")
}

/// A message the orchestrator sends to an agent another agent asked, the `n`-th asked in the job:
/// the grant for `ask:<n>` and, beside it, what the person wrote in the thread (`person.said`,
/// oldest first), as the A2A layer makes it. `text` is the asking model's words.
pub fn message_for_asked_told(n: u32, said: &[&str], text: &str) -> Inbound {
    let mut message = A2aMessage::new(Role::User, vec![Part::text(text)]);
    message.metadata = Some(HashMap::from([(
        adam_a2a::THREAD_TOOLS_EXTENSION.to_owned(),
        json!({"url": "http://127.0.0.1:1/thread-tools/thread-1/mcp",
               "token": thread_tools_token(&format!("ask:{n}")), "expiresAt": "2999-01-01T00:00:00Z",
               "person": {"said": said}}),
    )]));
    vymalo_inbound(&message).expect("text reads as text")
}

/// The person answers the set `ask` (`ask-<call id>`): the answer as a client sends it, a text part
/// and a data part of `application/vnd.vymalo.questions-answer+json`, read by the A2A layer itself.
/// `answers` is a list of `{id, values, other?, text?}` (`values` the ids of the options picked,
/// `text` the written answer of a text question); `note` is the person's note on the first one.
pub fn form_answer(ask: &str, answers: Value, note: Option<&str>) -> Inbound {
    let entries: Vec<Value> = answers
        .as_array()
        .expect("a list of answers")
        .iter()
        .enumerate()
        .map(|(n, answer)| {
            let mut entry = json!({ "id": answer["id"] });
            if let Some(values) = answer["values"].as_array().filter(|v| !v.is_empty()) {
                entry["choices"] = json!(values);
            }
            if let Some(other) = answer.get("other") {
                entry["other"] = other.clone();
            }
            if let Some(text) = answer.get("text") {
                entry["value"] = text.clone();
            }
            if let (0, Some(note)) = (n, note) {
                entry["description"] = json!(note);
            }
            entry
        })
        .collect();
    let part = Part::data(json!({ "askId": ask, "answers": entries }))
        .with_media_type(adam_a2a::QUESTIONS_ANSWER_MEDIA_TYPE);
    let message = A2aMessage::new(Role::User, vec![Part::text("(the answer)"), part]);
    vymalo_inbound(&message).expect("an answer reads as text")
}

/// A check command that fails in a run's worktree and passes on the checkout of the base
/// (`.adam-base`), so that its failure is the run's and costs a check cycle: `then` is what it
/// does when it fails. A plain `exit 1` fails on the base too, which is a pre-existing failure.
pub fn red(then: &str) -> String {
    format!("case \"$PWD\" in */.adam-base/*) exit 0;; esac; {then}")
}

/// The first pull request the mock GitHub creates.
pub const PR_URL: &str = "https://github.com/octo/widgets/pull/7";

/// Token of the fixture; every test can assert it never leaks.
pub const GITHUB_TOKEN: &str = "ghp_FAKEtoken0123456789abcdefghijklmnop";

/// The other secrets a coder process holds; the fixture registers all of them
/// with the redactor, and tests plant them where they must never surface.
pub const MODEL_KEY: &str = "sk-live-0123456789abcdefSECRETKEY";
pub const A2A_TOKEN: &str = "coder-test-token";
pub const DB_PASSWORD: &str = "pg-pa55w0rd-very-secret";
/// A token longer than the redaction mark: what an output that scrubbing shrinks under the view
/// needs (a shorter secret grows it, since the mark is longer).
pub const LONG_TOKEN: &str = "ghp_FAKElongtoken0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJK";

/// Every secret value above.
pub const SECRETS: [&str; 5] = [GITHUB_TOKEN, MODEL_KEY, A2A_TOKEN, DB_PASSWORD, LONG_TOKEN];

/// The directory of the slot of the fixture's repository (`remote.git`) in a run's workspace: the
/// repository's name.
pub const SLOT: &str = "remote";

/// The worktree of the repository `remote.git` in the workspace of `run`, under `root`:
/// `<root>/workspaces/<run>/remote`.
pub fn slot_dir(root: &Path, run: &str) -> PathBuf {
    root.join("workspaces").join(run).join(SLOT)
}

/// URL of pull request `number` of the mock repository.
pub fn pull_url(number: u64) -> String {
    format!("https://github.com/octo/widgets/pull/{number}")
}

/// Hermetic git for setting up and inspecting the remote; panics on failure.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.com")
        .env("GIT_COMMITTER_NAME", "Seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// The pull requests the mock GitHub has, by head branch: `number` starts at 7
/// and grows per new head. Creating a pull request for a head that has one
/// returns it again (GitHub would answer 422; the client resolves both the
/// same way).
#[derive(Default)]
struct Pulls {
    by_head: Cell<BTreeMap<String, u64>>,
}

impl Pulls {
    fn create(&self, head: &str) -> u64 {
        self.by_head.with(|heads| {
            let next = 7 + heads.len() as u64;
            *heads.entry(head.to_owned()).or_insert(next)
        })
    }

    fn get(&self, head: &str) -> Option<u64> {
        self.by_head.read(|state| state.get(head).copied())
    }
}

fn branch_of(head: &str) -> &str {
    head.split_once(':').map_or(head, |(_, b)| b)
}

fn api_pull(number: u64, branch: &str, base: &str) -> Value {
    json!({
        "number": number,
        "html_url": pull_url(number),
        "head": {"ref": branch},
        "base": {"ref": base},
        "state": "open",
    })
}

struct ListPulls {
    pulls: Arc<Pulls>,
}

impl Respond for ListPulls {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let head = request
            .url
            .query_pairs()
            .find(|(k, _)| k == "head")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        let base = request
            .url
            .query_pairs()
            .find(|(k, _)| k == "base")
            .map_or_else(|| "main".to_owned(), |(_, v)| v.into_owned());
        let branch = branch_of(&head);
        let open: Vec<Value> = self
            .pulls
            .get(branch)
            .map(|n| api_pull(n, branch, &base))
            .into_iter()
            .collect();
        ResponseTemplate::new(200).set_body_json(open)
    }
}

struct CreatePull {
    pulls: Arc<Pulls>,
}

impl Respond for CreatePull {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let head = body["head"].as_str().unwrap_or_default();
        let base = body["base"].as_str().unwrap_or("main");
        let number = self.pulls.create(head);
        ResponseTemplate::new(201).set_body_json(api_pull(number, head, base))
    }
}

/// A mock GitHub for `octo/widgets`: lists and creates pull requests.
pub async fn mock_github() -> MockServer {
    let github = MockServer::start().await;
    mount_repository(&github, "octo/widgets").await;
    github
}

/// Make `github` list and create pull requests, and take comments on them, for the repository
/// `slug` (`owner/name`), with its own pull requests.
pub async fn mount_repository(github: &MockServer, slug: &str) {
    let pulls = Arc::new(Pulls::default());
    Mock::given(method("GET"))
        .and(path(format!("/repos/{slug}/pulls")))
        .respond_with(ListPulls {
            pulls: pulls.clone(),
        })
        .mount(github)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/repos/{slug}/pulls")))
        .respond_with(CreatePull { pulls })
        .mount(github)
        .await;
    // Comments on a pull request (the issue's comments).
    Mock::given(method("POST"))
        .and(wiremock::matchers::path_regex(format!(
            r"^/repos/{}/issues/\d+/comments$",
            slug.replace('.', r"\.")
        )))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 1})))
        .mount(github)
        .await;
}

/// Make `github` serve the git data API of the repository `slug` (`owner/name`) over the bare
/// repository `remote`, the way GitHub does it: the commits, trees, blobs and branches that a client
/// makes through the API are real objects and refs of `remote`, so a later `git fetch` of the repository
/// finds them. Every commit is made under [`SIGNING_HOST`] (GitHub signs a commit that has no author).
/// A branch that is not a fast-forward is refused with 422, and one that does not exist is a 404 on
/// the update, as on GitHub.
pub async fn mount_git_data(github: &MockServer, slug: &str, remote: &Path) {
    let base = slug.replace('.', r"\.");
    let remote = remote.to_path_buf();
    for (verb, pattern, route) in [
        ("GET", format!(r"^/repos/{base}/git/commits/[0-9a-f]+$"), 0),
        ("POST", format!(r"^/repos/{base}/git/blobs$"), 1),
        ("POST", format!(r"^/repos/{base}/git/trees$"), 2),
        ("POST", format!(r"^/repos/{base}/git/commits$"), 3),
        ("POST", format!(r"^/repos/{base}/git/refs$"), 4),
        ("PATCH", format!(r"^/repos/{base}/git/refs/heads/.+$"), 5),
    ] {
        Mock::given(method(verb))
            .and(wiremock::matchers::path_regex(pattern))
            .respond_with(GitData {
                remote: remote.clone(),
                route,
            })
            .mount(github)
            .await;
    }
}

/// One route of [`mount_git_data`].
struct GitData {
    remote: PathBuf,
    route: u8,
}

/// `git` on the bare repository, without the panic: its stdout, or `None` when it failed.
fn plumbing_try(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(byte) = text
                .get(at + 1..at + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Respond for GitData {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        use base64::Engine as _;
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let remote = self.remote.as_path();
        let failure = |status: u16, message: &str| {
            ResponseTemplate::new(status).set_body_json(json!({"message": message}))
        };
        match self.route {
            // GET commits/<sha>: the commit and its tree.
            0 => {
                let sha = request.url.path().rsplit('/').next().unwrap_or_default();
                match plumbing_try(
                    remote,
                    &["rev-parse", "--verify", &format!("{sha}^{{tree}}")],
                ) {
                    Some(tree) => ResponseTemplate::new(200)
                        .set_body_json(json!({"sha": sha, "tree": {"sha": tree}})),
                    None => failure(404, "Not Found"),
                }
            }
            // POST blobs.
            1 => {
                let content = body["content"].as_str().unwrap_or_default();
                let bytes = if body["encoding"] == "base64" {
                    base64::engine::general_purpose::STANDARD
                        .decode(content)
                        .unwrap_or_default()
                } else {
                    content.as_bytes().to_vec()
                };
                let sha = plumbing(
                    remote,
                    &["hash-object", "-w", "--stdin"],
                    Some(&bytes),
                    None,
                );
                ResponseTemplate::new(201).set_body_json(json!({"sha": sha}))
            }
            // POST trees: `base_tree` with each entry written (text inline, or by blob) or removed.
            2 => {
                let scratch = tempfile::tempdir().unwrap();
                let index = scratch.path().join("index");
                let base_tree = body["base_tree"].as_str().unwrap_or_default();
                if plumbing_try(remote, &["cat-file", "-e", base_tree]).is_none() {
                    return failure(422, "base_tree does not exist");
                }
                plumbing(remote, &["read-tree", base_tree], None, Some(&index));
                for entry in body["tree"].as_array().into_iter().flatten() {
                    let path = entry["path"].as_str().unwrap_or_default();
                    let mode = entry["mode"].as_str().unwrap_or("100644");
                    if let Some(text) = entry["content"].as_str() {
                        let blob = plumbing(
                            remote,
                            &["hash-object", "-w", "--stdin"],
                            Some(text.as_bytes()),
                            None,
                        );
                        plumbing(
                            remote,
                            &[
                                "update-index",
                                "--add",
                                "--cacheinfo",
                                &format!("{mode},{blob},{path}"),
                            ],
                            None,
                            Some(&index),
                        );
                    } else if let Some(blob) = entry["sha"].as_str() {
                        plumbing(
                            remote,
                            &[
                                "update-index",
                                "--add",
                                "--cacheinfo",
                                &format!("{mode},{blob},{path}"),
                            ],
                            None,
                            Some(&index),
                        );
                    } else {
                        // A null sha removes the path.
                        plumbing(
                            remote,
                            &["update-index", "--force-remove", path],
                            None,
                            Some(&index),
                        );
                    }
                }
                let tree = plumbing(remote, &["write-tree"], None, Some(&index));
                ResponseTemplate::new(201).set_body_json(json!({"sha": tree}))
            }
            // POST commits: a commit made by the host, as GitHub does for a request with no author.
            3 => {
                let tree = body["tree"].as_str().unwrap_or_default();
                let message = body["message"].as_str().unwrap_or_default();
                let mut args = vec!["commit-tree".to_owned(), tree.to_owned()];
                for parent in body["parents"].as_array().into_iter().flatten() {
                    args.push("-p".to_owned());
                    args.push(parent.as_str().unwrap_or_default().to_owned());
                }
                args.extend(["-m".to_owned(), message.to_owned()]);
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let sha = plumbing(remote, &args, None, None);
                ResponseTemplate::new(201).set_body_json(json!({"sha": sha}))
            }
            // POST refs: a new branch.
            4 => {
                let name = body["ref"].as_str().unwrap_or_default();
                let sha = body["sha"].as_str().unwrap_or_default();
                if plumbing_try(remote, &["rev-parse", "--verify", "-q", name]).is_some() {
                    return failure(422, "Reference already exists");
                }
                plumbing(remote, &["update-ref", name, sha], None, None);
                ResponseTemplate::new(201)
                    .set_body_json(json!({"ref": name, "object": {"sha": sha}}))
            }
            // PATCH refs/heads/<branch>: only a fast-forward unless `force`.
            _ => {
                let path = request.url.path();
                let branch =
                    percent_decoded(path.split("/git/refs/heads/").nth(1).unwrap_or_default());
                let name = format!("refs/heads/{branch}");
                let sha = body["sha"].as_str().unwrap_or_default();
                let Some(current) = plumbing_try(remote, &["rev-parse", "--verify", "-q", &name])
                else {
                    return failure(404, "Not Found");
                };
                let forced = body["force"].as_bool().unwrap_or(false);
                if !forced
                    && plumbing_try(remote, &["merge-base", "--is-ancestor", &current, sha])
                        .is_none()
                {
                    return failure(422, "Update is not a fast forward");
                }
                plumbing(remote, &["update-ref", &name, sha], None, None);
                ResponseTemplate::new(200)
                    .set_body_json(json!({"ref": name, "object": {"sha": sha}}))
            }
        }
    }
}

/// Make the mock GitHub answer every API call with `status` from now on.
pub async fn github_fails_with(github: &MockServer, status: u16, message: &str) {
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(status).set_body_json(json!({"message": message})))
        .with_priority(1)
        .mount(github)
        .await;
}

/// Make the mock GitHub refuse every comment on a pull request with `status` from now on.
pub async fn comments_fail_with(github: &MockServer, status: u16) {
    Mock::given(method("POST"))
        .and(wiremock::matchers::path_regex(
            r"^/repos/octo/widgets/issues/\d+/comments$",
        ))
        .respond_with(
            ResponseTemplate::new(status).set_body_json(json!({"message": "comments are closed"})),
        )
        .with_priority(1)
        .mount(github)
        .await;
}

/// The real [`GitHub`] client pointed at the mock, but answering for a
/// `github.com` repository slug: `GitHub` refuses local paths, and the test
/// remote is one.
struct GithubBehindMock {
    inner: GitHub,
    slug: RepoRef,
    /// The bare repository that stands for the host's copy: when set, the host signs, making each
    /// commit on it under its own identity (`GitHub`, like GitHub does for an App with no author).
    signing_remote: Option<PathBuf>,
}

/// The identity the host signs with in these tests.
pub const SIGNING_HOST: &str = "GitHub";

/// `git` on the bare repository, with an optional index file and input; panics with git's stderr.
fn plumbing(dir: &Path, args: &[&str], stdin: Option<&[u8]>, index: Option<&Path>) -> String {
    use std::io::Write as _;
    use std::process::Stdio;
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", SIGNING_HOST)
        .env("GIT_AUTHOR_EMAIL", "noreply@github.com")
        .env("GIT_COMMITTER_NAME", SIGNING_HOST)
        .env("GIT_COMMITTER_EMAIL", "noreply@github.com")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let mut child = cmd.spawn().expect("git runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.unwrap_or_default())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[async_trait]
impl CodeHost for GithubBehindMock {
    async fn open_pull_request(
        &self,
        mut pr: NewPullRequest,
    ) -> Result<PullRequest, WorkspaceError> {
        pr.repo = RepoRef::new(self.slug.url.clone(), pr.repo.base_branch.clone());
        self.inner.open_pull_request(pr).await
    }

    async fn find_pull_request(
        &self,
        repo: &RepoRef,
        head: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        // The mock repository's base is whatever the caller works against; the slug stands in
        // for the repository only.
        let repo = RepoRef::new(self.slug.url.clone(), repo.base_branch.clone());
        self.inner.find_pull_request(&repo, head).await
    }

    async fn find_pull_request_on_head(
        &self,
        repo: &RepoRef,
        head: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        let repo = RepoRef::new(self.slug.url.clone(), repo.base_branch.clone());
        self.inner.find_pull_request_on_head(&repo, head).await
    }

    async fn comment_on_pull_request(
        &self,
        _repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<(), WorkspaceError> {
        self.inner
            .comment_on_pull_request(&self.slug, number, body)
            .await
    }

    async fn create_signed_commit(
        &self,
        new: adam_workspace::NewSignedCommit,
    ) -> Result<String, WorkspaceError> {
        use adam_workspace::TreeChangeKind;
        let Some(remote) = &self.signing_remote else {
            return Err(WorkspaceError::Unsupported(
                "this host does not sign".into(),
            ));
        };
        let scratch = tempfile::tempdir().unwrap();
        let index = scratch.path().join("index");
        plumbing(remote, &["read-tree", &new.parent], None, Some(&index));
        for change in &new.changes {
            match &change.kind {
                TreeChangeKind::Write { mode, content } => {
                    let blob = plumbing(
                        remote,
                        &["hash-object", "-w", "--stdin"],
                        Some(content),
                        None,
                    );
                    plumbing(
                        remote,
                        &[
                            "update-index",
                            "--add",
                            "--cacheinfo",
                            &format!("{mode},{blob},{}", change.path),
                        ],
                        None,
                        Some(&index),
                    );
                }
                TreeChangeKind::Delete => {
                    plumbing(
                        remote,
                        &["update-index", "--index-info"],
                        Some(format!("0 {}\t{}\n", "0".repeat(40), change.path).as_bytes()),
                        Some(&index),
                    );
                }
            }
        }
        let tree = plumbing(remote, &["write-tree"], None, Some(&index));
        Ok(plumbing(
            remote,
            &["commit-tree", &tree, "-p", &new.parent, "-m", &new.message],
            None,
            None,
        ))
    }

    async fn move_branch(
        &self,
        _repo: &RepoRef,
        branch: &str,
        commit: &str,
    ) -> Result<(), WorkspaceError> {
        let Some(remote) = &self.signing_remote else {
            return Err(WorkspaceError::Unsupported(
                "this host does not sign".into(),
            ));
        };
        plumbing(
            remote,
            &["update-ref", &format!("refs/heads/{branch}"), commit],
            None,
            None,
        );
        Ok(())
    }

    async fn merge_pull_request(
        &self,
        mut merge: MergePullRequest,
    ) -> Result<MergedPullRequest, WorkspaceError> {
        merge.repo = RepoRef::new(self.slug.url.clone(), merge.repo.base_branch.clone());
        self.inner.merge_pull_request(merge).await
    }

    async fn pull_request_status(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<adam_workspace::PullRequestStatus, WorkspaceError> {
        let repo = RepoRef::new(self.slug.url.clone(), repo.base_branch.clone());
        self.inner.pull_request_status(&repo, number).await
    }
}

/// Make the mock GitHub answer for pull request `number` of `slug`, open, from `branch` of that very
/// repository, with every check passed (`mergeable_state` `clean`): the repository itself, the read of
/// the pull request, the merge (`PUT .../merge`, answered with `merge_sha`) and the delete of its
/// branch.
pub async fn mount_mergeable(
    github: &MockServer,
    slug: &str,
    number: u64,
    branch: &str,
    merge_sha: &str,
) {
    mount_pull(github, slug, number, branch, "abc123", "clean").await;
    mount_merge(github, slug, number, branch, merge_sha).await;
}

/// The repository `slug` and its pull request `number`, open, from `branch` of that very repository,
/// whose head is `sha` and whose `mergeable_state` is `state`.
pub async fn mount_pull(
    github: &MockServer,
    slug: &str,
    number: u64,
    branch: &str,
    sha: &str,
    state: &str,
) {
    mount_pull_from(github, slug, number, branch, slug, sha, state).await;
}

/// [`mount_pull`] for a head that is in the repository `head_repo` (another one: a fork).
pub async fn mount_pull_from(
    github: &MockServer,
    slug: &str,
    number: u64,
    branch: &str,
    head_repo: &str,
    sha: &str,
    state: &str,
) {
    mount_pull_to(github, slug, number, branch, head_repo, sha, state, "main").await;
}

/// [`mount_pull_from`] for a pull request against the branch `base`.
#[allow(clippy::too_many_arguments)]
pub async fn mount_pull_to(
    github: &MockServer,
    slug: &str,
    number: u64,
    branch: &str,
    head_repo: &str,
    sha: &str,
    state: &str,
    base: &str,
) {
    Mock::given(method("GET"))
        .and(path(format!("/repos/{slug}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"full_name": slug})))
        .mount(github)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/{slug}/pulls/{number}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "number": number,
            "html_url": pull_url(number),
            "state": "open",
            "merged": false,
            "mergeable_state": state,
            "head": {"ref": branch, "sha": sha, "repo": {"full_name": head_repo}},
            "base": {"ref": base, "repo": {"full_name": slug}},
        })))
        .mount(github)
        .await;
    // A CI that passed, unless a test says otherwise (`mount_checks` wins over this one).
    mount_checks_at(
        github,
        slug,
        sha,
        json!({"state": "success", "total_count": 1}),
        json!({"total_count": 1, "check_runs": [
            {"name": "build", "status": "completed", "conclusion": "success"}
        ]}),
        10,
    )
    .await;
}

/// Pull request `number` of `octo/widgets` as the fixture's remote has it **now**: open, from the
/// first `agent/` branch there, whose head is that branch's tip, in the repository `head_repo`.
struct PullOfTheRemote {
    remote: PathBuf,
    number: u64,
    head_repo: String,
}

impl Respond for PullOfTheRemote {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let branches = git(
            &self.remote,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/agent",
            ],
        );
        let branch = branches.lines().next().unwrap_or_default().to_owned();
        let sha = git(&self.remote, &["rev-parse", &branch]);
        ResponseTemplate::new(200).set_body_json(json!({
            "number": self.number,
            "html_url": pull_url(self.number),
            "state": "open",
            "merged": false,
            "mergeable_state": "clean",
            "head": {"ref": branch, "sha": sha, "repo": {"full_name": self.head_repo}},
            "base": {"ref": "main", "repo": {"full_name": "octo/widgets"}},
        }))
    }
}

/// The statuses and check runs the mock GitHub reports for commit `sha` of `slug`.
pub async fn mount_checks(github: &MockServer, slug: &str, sha: &str, status: Value, runs: Value) {
    mount_checks_at(github, slug, sha, status, runs, 5).await;
}

async fn mount_checks_at(
    github: &MockServer,
    slug: &str,
    sha: &str,
    status: Value,
    runs: Value,
    priority: u8,
) {
    Mock::given(method("GET"))
        .and(path(format!("/repos/{slug}/commits/{sha}/status")))
        .respond_with(ResponseTemplate::new(200).set_body_json(status))
        .with_priority(priority)
        .mount(github)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/{slug}/commits/{sha}/check-runs")))
        .respond_with(ResponseTemplate::new(200).set_body_json(runs))
        .with_priority(priority)
        .mount(github)
        .await;
}

/// The merge of pull request `number` of `slug` (`PUT .../merge`, answered with `merge_sha`) and
/// the delete of its branch `branch`.
pub async fn mount_merge(
    github: &MockServer,
    slug: &str,
    number: u64,
    branch: &str,
    merge_sha: &str,
) {
    Mock::given(method("PUT"))
        .and(path(format!("/repos/{slug}/pulls/{number}/merge")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"sha": merge_sha, "merged": true})),
        )
        .mount(github)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/repos/{slug}/git/refs/heads/{branch}")))
        .respond_with(ResponseTemplate::new(204))
        .mount(github)
        .await;
}

/// Credentials that act for a list of accounts (what a GitHub App's are): the fixture's token, and
/// `acts_for` says `accounts`.
pub struct ActingFor {
    pub inner: ScopedToken,
    pub accounts: Vec<String>,
}

#[async_trait]
impl GitCredentials for ActingFor {
    async fn token_for(&self, repo: &RepoRef) -> Result<secrecy::SecretString, WorkspaceError> {
        self.inner.token_for(repo).await
    }

    async fn acts_for(&self) -> Result<Option<Vec<String>>, WorkspaceError> {
        Ok(Some(self.accounts.clone()))
    }
}

/// A code host that can create repositories: every other call goes to the fixture's host, and a
/// created repository is an empty bare repository under `<tmp>/created/<owner>/<name>.git` whose
/// path is its clone URL (what a local remote is here). It records what it was asked.
pub struct CreatingHost {
    inner: DynCodeHost,
    root: PathBuf,
    organizations: Vec<String>,
    login: Option<String>,
    created: Cell<Vec<NewRepository>>,
    taken: Cell<Vec<String>>,
    clone_url: Cell<Option<String>>,
    /// Creations to answer with a transient error, after which the repository **was made** (the
    /// answer was lost on its way): what a timeout looks like.
    answer_lost: Cell<u32>,
    owner_kinds_asked: Cell<Vec<String>>,
}

impl CreatingHost {
    /// The repositories it was asked to create, in order.
    pub fn created(&self) -> Vec<NewRepository> {
        self.created.get()
    }

    /// Say that `owner/name` exists already, on the host, from before the run.
    pub fn take(&self, owner: &str, name: &str) {
        self.taken
            .with(|state| state.push(format!("{owner}/{name}")));
    }

    /// The next `times` creations make the repository and then fail with a transient error, as a
    /// host does whose answer never arrives.
    pub fn answer_is_lost(&self, times: u32) {
        self.answer_lost.set(times);
    }

    /// Answer creations with `url` as the clone URL (no repository is made there).
    pub fn clone_url_is(&self, url: &str) {
        self.clone_url.set(Some(url.to_owned()));
    }

    /// The owners it was asked the kind of.
    pub fn owner_kinds_asked(&self) -> Vec<String> {
        self.owner_kinds_asked.get()
    }

    /// Where the repository `owner/name` is made.
    pub fn path_of(&self, owner: &str, name: &str) -> PathBuf {
        self.root
            .join("created")
            .join(owner)
            .join(format!("{name}.git"))
    }
}

#[async_trait]
impl CodeHost for CreatingHost {
    async fn open_pull_request(&self, pr: NewPullRequest) -> Result<PullRequest, WorkspaceError> {
        self.inner.open_pull_request(pr).await
    }

    async fn find_pull_request(
        &self,
        repo: &RepoRef,
        head: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        self.inner.find_pull_request(repo, head).await
    }

    async fn find_pull_request_on_head(
        &self,
        repo: &RepoRef,
        head: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        self.inner.find_pull_request_on_head(repo, head).await
    }

    async fn comment_on_pull_request(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<(), WorkspaceError> {
        self.inner.comment_on_pull_request(repo, number, body).await
    }

    async fn create_repository(
        &self,
        new: NewRepository,
    ) -> Result<CreatedRepository, WorkspaceError> {
        let loc = new.repo.locate()?;
        let full_name = format!("{}/{}", loc.owner, loc.name);
        if self.taken.read(|state| state.contains(&full_name)) {
            return Err(WorkspaceError::Invalid(
                "name already exists on this account".to_owned(),
            ));
        }
        let clone_url = match self.clone_url.get() {
            Some(url) => url,
            None => {
                let path = self.path_of(&loc.owner, &loc.name);
                std::fs::create_dir_all(&path).unwrap();
                git(
                    &path,
                    &["init", "--bare", "--quiet", "--initial-branch=main"],
                );
                path.to_string_lossy().into_owned()
            }
        };
        self.taken.with(|state| state.push(full_name.clone()));
        self.created.with(|state| state.push(new));
        let unanswered = self.answer_lost.with(|lost| {
            let lose = *lost > 0;
            if lose {
                *lost -= 1;
            }
            lose
        });
        if unanswered {
            return Err(WorkspaceError::Transient {
                message: "the host did not answer".to_owned(),
                source: None,
            });
        }
        Ok(CreatedRepository {
            html_url: format!("https://example.invalid/{full_name}"),
            full_name,
            clone_url,
            default_branch: "main".to_owned(),
        })
    }

    async fn find_repository(
        &self,
        repo: &RepoRef,
    ) -> Result<Option<CreatedRepository>, WorkspaceError> {
        let loc = repo.locate()?;
        let full_name = format!("{}/{}", loc.owner, loc.name);
        if !self.taken.read(|state| state.contains(&full_name)) {
            return Ok(None);
        }
        let clone_url = match self.clone_url.get() {
            Some(url) => url,
            None => self
                .path_of(&loc.owner, &loc.name)
                .to_string_lossy()
                .into_owned(),
        };
        Ok(Some(CreatedRepository {
            html_url: format!("https://example.invalid/{full_name}"),
            full_name,
            clone_url,
            default_branch: "main".to_owned(),
        }))
    }

    async fn owner_kind(
        &self,
        owner: &str,
        _host_repo: &RepoRef,
    ) -> Result<OwnerKind, WorkspaceError> {
        self.owner_kinds_asked
            .with(|state| state.push(owner.to_owned()));
        Ok(if self.organizations.iter().any(|o| o == owner) {
            OwnerKind::Organization
        } else {
            OwnerKind::User
        })
    }

    async fn authenticated_login(
        &self,
        _host_repo: &RepoRef,
    ) -> Result<Option<String>, WorkspaceError> {
        Ok(self.login.clone())
    }
}

pub struct Fixture {
    pub tmp: TempDir,
    /// The bare remote.
    pub remote: PathBuf,
    /// Workspace root (mirrors, worktrees, notes).
    pub root: PathBuf,
    pub github: MockServer,
    pub env: Arc<ToolEnv>,
}

impl Fixture {
    /// A fixture: a bare remote with `README.md`, a mock GitHub and tools over them.
    pub async fn new() -> Self {
        Self::with(|_| {}).await
    }

    /// Like [`new`](Self::new), adjusting the settings first.
    pub async fn with(tweak: impl FnOnce(&mut CoderSettings)) -> Self {
        Self::build(false, tweak).await
    }

    /// A fixture whose host signs, as GitHub does for a GitHub App: the coder acts as the App's bot
    /// (`another-coder[bot]`) and publishes through the API ([`CoderSettings::signed_commits`]).
    pub async fn signing() -> Self {
        Self::build(true, |settings| {
            settings.signed_commits = true;
            settings.identity = adam_workspace::GitIdentity::new(
                "another-coder[bot]",
                "424242+another-coder[bot]@users.noreply.github.com",
            );
        })
        .await
    }

    async fn build(signing: bool, tweak: impl FnOnce(&mut CoderSettings)) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let remote = tmp.path().join("remote.git");
        let seed = tmp.path().join("seed");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(&seed).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        // Record every ref update, so duplicate pushes/commits are visible.
        git(&remote, &["config", "core.logAllRefUpdates", "always"]);
        git(&seed, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(seed.join("README.md"), "widgets\n").unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "--quiet", "-m", "seed"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "--quiet", "origin", "main"]);

        let github = mock_github().await;

        let root = tmp.path().join("work");
        let creds = Arc::new(ScopedToken::new("github.com", GITHUB_TOKEN));
        // What the binary does, with `ALLOW_LOCAL_REPOS=true` (the remote here
        // is a local bare repository).
        let workspaces = Workspaces::new(root.clone(), creds.clone())
            .allow_hosts(["github.com"])
            .allow_local(true);
        let code_host: DynCodeHost = Arc::new(GithubBehindMock {
            inner: GitHub::new(creds)
                .expect("client")
                .with_api_base(github.uri()),
            slug: RepoRef::new("https://github.com/octo/widgets.git", "main"),
            signing_remote: signing.then(|| remote.clone()),
        });

        let mut settings = CoderSettings::new();
        // A fixture is a deployment that lets a person pick any tier (`MAX_ACCESS_TIER=bypass`),
        // so that a test of a tier is a test of the tier; the cap itself is `capped_at`.
        settings.max_access_tier = adam_a2a::AccessTier::Bypass;
        tweak(&mut settings);
        let env = Arc::new(
            ToolEnv::new(workspaces, code_host, settings).with_redactor(Redactor::new(SECRETS)),
        );
        Self {
            tmp,
            remote,
            root,
            github,
            env,
        }
    }

    /// The same fixture with an owner that may create repositories (`CREATE_REPO_OWNERS=acme`), so
    /// that `coder_tools` offers `create_repository` (it does not with the default settings, which
    /// name nobody).
    #[must_use]
    pub fn offering_creation(mut self) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .settings
            .create_repo_owners = vec!["acme".to_owned()];
        self
    }

    /// The same fixture whose credentials act for `accounts`, as a GitHub App's do
    /// ([`GitCredentials::acts_for`]): what `create_repository` reads when `CREATE_REPO_OWNERS` is
    /// empty, and what a bare repository name is resolved against.
    #[must_use]
    pub fn acting_for(mut self, accounts: &[&str]) -> Self {
        let creds: DynGitCredentials = Arc::new(ActingFor {
            inner: ScopedToken::new("github.com", GITHUB_TOKEN),
            accounts: accounts.iter().map(|a| (*a).to_owned()).collect(),
        });
        let workspaces = Workspaces::new(self.root.clone(), creds)
            .allow_hosts(["github.com"])
            .allow_local(true);
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .workspaces = workspaces;
        self
    }

    /// The same fixture that also lets the workspaces use repositories on `hosts` (beside
    /// `github.com`), as `ALLOWED_REPO_HOSTS` does.
    #[must_use]
    pub fn also_allowing(mut self, hosts: &[&str]) -> Self {
        let creds: DynGitCredentials = Arc::new(ScopedToken::new("github.com", GITHUB_TOKEN));
        let workspaces = Workspaces::new(self.root.clone(), creds)
            .allow_hosts(std::iter::once("github.com").chain(hosts.iter().copied()))
            .allow_local(true);
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .workspaces = workspaces;
        self
    }

    /// The same fixture that also reaches http repositories on `127.0.0.1` (a git server of the test),
    /// with the token valid there as for `github.com`.
    #[must_use]
    pub fn reaching_local_http(mut self) -> Self {
        let creds: DynGitCredentials =
            Arc::new(ScopedToken::new("github.com", GITHUB_TOKEN).and_host("127.0.0.1"));
        let workspaces = Workspaces::new(self.root.clone(), creds)
            .allow_hosts(["github.com", "127.0.0.1"])
            .allow_local(true);
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .workspaces = workspaces;
        self
    }

    /// The same fixture for a deployment that verifies people (`PERSON_MODE` is not `off`): its
    /// workspaces keep a mirror for each person, and a run with no verified person gets none.
    #[must_use]
    pub fn keeping_a_mirror_for_each_person(mut self) -> Self {
        let env = Arc::get_mut(&mut self.env).expect("the tools are not shared yet");
        env.workspaces = env.workspaces.clone().with_person_mirrors();
        self
    }

    /// The same fixture for a deployment that asks what the person may do on a repository before it
    /// clones or pushes (`PERSON_LEASE_KEY_FILE`), through `access`.
    #[must_use]
    pub fn asking_what_the_person_may_do(mut self, access: Arc<adam_person::PersonAccess>) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .person_access = Some(access);
        self
    }

    /// A second bare remote with the same history, as another repository the person may or may not
    /// reach. Its address is the returned path.
    pub fn another_remote(&self, name: &str) -> PathBuf {
        let other = self.tmp.path().join(name);
        git(
            self.tmp.path(),
            &[
                "clone",
                "--quiet",
                "--bare",
                self.remote.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        other
    }

    /// The same fixture whose agent and deployment declare `references` (read and never written).
    #[must_use]
    pub fn referencing(mut self, references: Vec<adam::agent_fs::ReferenceDef>) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .references = adam_coder::tools::References::of(references).expect("valid references");
        self
    }

    /// The same fixture whose deployment caps the access tiers at `max` (`MAX_ACCESS_TIER`).
    #[must_use]
    pub fn capped_at(self, max: adam_a2a::AccessTier) -> Self {
        self.tweaked(|settings| settings.max_access_tier = max)
    }

    /// The same fixture with its settings adjusted (before anything shares the tools).
    #[must_use]
    pub fn tweaked(mut self, tweak: impl FnOnce(&mut CoderSettings)) -> Self {
        tweak(
            &mut Arc::get_mut(&mut self.env)
                .expect("the tools are not shared yet")
                .settings,
        );
        self
    }

    /// The same fixture whose code host is `host` (a double that records what it is asked).
    #[must_use]
    pub fn hosted_by(mut self, host: DynCodeHost) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .code_host = host;
        self
    }

    /// The same fixture with the processes of runs going through `environment`.
    #[must_use]
    pub fn using(mut self, environment: DynEnvironment) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .environment = environment;
        self
    }

    /// The tools of a **restarted** process over the same volume, code host, settings and run
    /// environment: everything the old process held in memory is gone, and what is on the volume (the
    /// run's workspace and notes) and in the environment (the pod) is as it was.
    pub fn restarted(&self) -> Arc<ToolEnv> {
        let creds = Arc::new(ScopedToken::new("github.com", GITHUB_TOKEN));
        let workspaces = Workspaces::new(self.root.clone(), creds)
            .allow_hosts(["github.com"])
            .allow_local(true);
        Arc::new(
            ToolEnv::new(
                workspaces,
                self.env.code_host.clone(),
                self.env.settings.clone(),
            )
            .with_redactor(Redactor::new(SECRETS))
            .with_environment(self.env.environment.clone()),
        )
    }

    /// The same fixture whose tools wait up to `wait` for an environment that is not available now
    /// (`RUN_POD_WAIT_SECS`), instead of failing at the first `Unavailable`.
    #[must_use]
    pub fn waiting_for_slots(mut self, wait: std::time::Duration) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .unavailable_wait = Some(wait);
        self
    }

    /// The same fixture whose code host can create repositories ([`CreatingHost`]), for the
    /// organisations `organizations` (any other owner is a user), acting as `login` (`None`: an
    /// installation, which has no user), and for the owners `owners` (`CREATE_REPO_OWNERS`).
    #[must_use]
    pub fn creating(
        mut self,
        owners: &[&str],
        organizations: &[&str],
        login: Option<&str>,
    ) -> (Self, Arc<CreatingHost>) {
        let env = Arc::get_mut(&mut self.env).expect("the tools are not shared yet");
        let host = Arc::new(CreatingHost {
            inner: env.code_host.clone(),
            root: self.tmp.path().to_owned(),
            organizations: organizations.iter().map(|o| (*o).to_owned()).collect(),
            login: login.map(str::to_owned),
            created: Cell::default(),
            taken: Cell::default(),
            clone_url: Cell::default(),
            answer_lost: Cell::default(),
            owner_kinds_asked: Cell::default(),
        });
        env.code_host = host.clone();
        env.settings.create_repo_owners = owners.iter().map(|o| (*o).to_owned()).collect();
        (self, host)
    }

    /// The same fixture whose tools tell a run that GitHub rejected its credentials to check `hint`
    /// (what a process with a GitHub App says instead of `GITHUB_TOKEN`).
    #[must_use]
    pub fn with_credentials_hint(mut self, hint: &'static str) -> Self {
        Arc::get_mut(&mut self.env)
            .expect("the tools are not shared yet")
            .credentials_hint = hint;
        self
    }

    /// The same tools as `env` but with the production repository policy:
    /// only `github.com`, no local paths (`ALLOW_LOCAL_REPOS` unset), in a
    /// workspace root of its own.
    pub fn production_env(&self) -> Arc<ToolEnv> {
        let creds = Arc::new(ScopedToken::new("github.com", GITHUB_TOKEN));
        let workspaces = Workspaces::new(self.tmp.path().join("production-work"), creds)
            .allow_hosts(["github.com"])
            .allow_local(false);
        Arc::new(
            ToolEnv::new(
                workspaces,
                self.env.code_host.clone(),
                self.env.settings.clone(),
            )
            .with_redactor(Redactor::new(SECRETS)),
        )
    }

    pub fn remote_url(&self) -> String {
        self.remote.to_string_lossy().into_owned()
    }

    /// Commit `content` as `file` on `main` of the remote (through a clone of its own), as a
    /// repository that already has something to fix.
    pub fn commit_to_main(&self, file: &str, content: &str) {
        let clone = self
            .tmp
            .path()
            .join(format!("clone-{}", file.replace('/', "_")));
        git(
            self.tmp.path(),
            &[
                "clone",
                "--quiet",
                self.remote.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        if let Some(parent) = std::path::Path::new(file).parent() {
            std::fs::create_dir_all(clone.join(parent)).unwrap();
        }
        std::fs::write(clone.join(file), content).unwrap();
        git(&clone, &["add", "-A"]);
        git(
            &clone,
            &["commit", "--quiet", "-m", &format!("seed {file}")],
        );
        git(&clone, &["push", "--quiet", "origin", "main"]);
    }

    /// Another bare remote, `<tmp>/other/<name>.git`, on `main` with `files`: the second repository
    /// of a workspace. Returns its path.
    pub fn extra_remote(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let remote = self.tmp.path().join("other").join(format!("{name}.git"));
        let seed = self.tmp.path().join(format!("seed-{name}"));
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(&seed).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        git(&seed, &["init", "--quiet", "--initial-branch=main"]);
        for (file, content) in files {
            if let Some(parent) = std::path::Path::new(file).parent() {
                std::fs::create_dir_all(seed.join(parent)).unwrap();
            }
            std::fs::write(seed.join(file), content).unwrap();
        }
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "--quiet", "-m", "seed"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "--quiet", "origin", "main"]);
        remote
    }

    /// A bare remote with no ref at all, `<tmp>/other/<name>.git`: a repository that was just
    /// created. Returns its path.
    pub fn empty_remote(&self, name: &str) -> PathBuf {
        let remote = self.tmp.path().join("other").join(format!("{name}.git"));
        std::fs::create_dir_all(&remote).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        remote
    }

    /// Branches on the remote other than `main`.
    pub fn agent_branches(&self) -> Vec<String> {
        git(
            &self.remote,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/agent",
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    /// Make the mock GitHub answer for pull request `number` of `octo/widgets` (the one the mock
    /// gives the first pull request) as the remote has it when asked: from the branch the run pushed,
    /// with that very commit as its head and every check passed on whatever commit that is, and take
    /// its merge. `head_repo` is the repository the head is said to be in.
    pub async fn mount_pull_of_the_remote(&self, number: u64, head_repo: &str) {
        Mock::given(method("GET"))
            .and(path("/repos/octo/widgets"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"full_name": "octo/widgets"})),
            )
            .mount(&self.github)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/widgets/pulls/{number}")))
            .respond_with(PullOfTheRemote {
                remote: self.remote.clone(),
                number,
                head_repo: head_repo.to_owned(),
            })
            .mount(&self.github)
            .await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex(
                r"^/repos/octo/widgets/commits/[0-9a-f]+/status$",
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"state": "success", "total_count": 1})),
            )
            .mount(&self.github)
            .await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex(
                r"^/repos/octo/widgets/commits/[0-9a-f]+/check-runs$",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total_count": 1,
                "check_runs": [{"name": "build", "status": "completed", "conclusion": "success"}],
            })))
            .mount(&self.github)
            .await;
        Mock::given(method("PUT"))
            .and(path(format!("/repos/octo/widgets/pulls/{number}/merge")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"sha": "feedface", "merged": true})),
            )
            .mount(&self.github)
            .await;
    }

    /// The JSON bodies of every merge the mock GitHub received (`PUT .../merge`).
    pub async fn merge_requests(&self) -> Vec<Value> {
        self.github
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.method.as_str() == "PUT" && r.url.path().ends_with("/merge"))
            .map(|r| serde_json::from_slice(&r.body).unwrap_or(Value::Null))
            .collect()
    }

    /// `hello.txt` as committed on `branch` of the remote.
    pub fn file_on(&self, branch: &str, file: &str) -> String {
        git(&self.remote, &["show", &format!("{branch}:{file}")])
    }

    /// Commits `branch` has beyond `main`.
    pub fn commits_ahead(&self, branch: &str) -> usize {
        git(
            &self.remote,
            &["rev-list", "--count", &format!("main..{branch}")],
        )
        .parse()
        .unwrap()
    }

    /// Ref updates the remote saw for `branch` (a duplicate commit or push
    /// that changed something would add one).
    pub fn ref_updates(&self, branch: &str) -> usize {
        let log = self.remote.join("logs/refs/heads").join(branch);
        std::fs::read_to_string(log).map_or(0, |t| t.lines().count())
    }

    /// The bodies of the comments the mock GitHub received, as `(pull request number, text)`.
    pub async fn comments(&self) -> Vec<(u64, String)> {
        self.github
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/comments"))
            .map(|r| {
                let number = r
                    .url
                    .path()
                    .split('/')
                    .rev()
                    .nth(1)
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                (number, body["body"].as_str().unwrap_or_default().to_owned())
            })
            .collect()
    }

    /// The JSON bodies of every `POST /pulls` the mock GitHub received.
    pub async fn created_pulls(&self) -> Vec<Value> {
        self.github
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/pulls"))
            .map(|r| serde_json::from_slice(&r.body).unwrap_or(Value::Null))
            .collect()
    }
}

pub fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        arguments: args,
        ..Default::default()
    }
}

/// The model script of the happy path: prepare, write `hello.txt`, check, commit and
/// push, open the PR, then answer.
pub fn happy_script(mock: &adam_model::MockModel, remote_url: &str) {
    happy_script_titled(mock, remote_url, "feat: add hello.txt");
}

/// [`happy_script`] with the pull request title `title`.
pub fn happy_script_titled(mock: &adam_model::MockModel, remote_url: &str, title: &str) {
    mock.push_tool_calls(vec![call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": remote_url, "base_branch": "main"}),
    )])
    .push_tool_calls(vec![call(
        "c2",
        "write_file",
        json!({"path": "hello.txt", "content": "hello\n"}),
    )])
    .push_tool_calls(vec![call(
        "c3",
        "run_checks",
        json!({"command": "test -f hello.txt && cat hello.txt"}),
    )])
    .push_tool_calls(vec![call(
        "c4",
        "commit_and_push",
        json!({"message": title}),
    )])
    .push_tool_calls(vec![call(
        "c5",
        "open_pull_request",
        json!({"title": title, "body": "Adds hello.txt.\n\n## Verification\n- `test -f hello.txt`: passed"}),
    )])
    .push_text("Opened the pull request.");
}

/// A Responses API reply (ADR 0097) that answers with text.
pub fn text_reply(text: &str) -> Value {
    json!({
        "id": "resp_1", "object": "response", "status": "completed",
        "output": [{"type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}]}],
        "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}
    })
}

/// A Responses API reply that calls one tool.
pub fn tool_reply(id: &str, name: &str, arguments: Value) -> Value {
    json!({
        "id": "resp_1", "object": "response", "status": "completed",
        "output": [{"type": "function_call", "id": format!("fc_{id}"), "call_id": id,
            "name": name, "arguments": arguments.to_string(), "status": "completed"}],
        "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}
    })
}

/// The response to a `POST /responses` `request` that is answered with `reply` (a [`text_reply`] or
/// a [`tool_reply`]): the stream the request asks for with `"stream": true` (the agent streams its
/// model calls: a text in two deltas, a tool call whole, then `response.completed`, which carries
/// the whole response), or JSON.
pub fn model_response(request: &wiremock::Request, reply: &Value) -> wiremock::ResponseTemplate {
    let body = serde_json::from_slice::<Value>(&request.body).unwrap_or_default();
    // A gateway that keeps the chain echoes the `previous_response_id` of the request; the client
    // stops chaining to one that does not.
    let mut reply = reply.clone();
    let mut created = json!({"id": "resp_1", "object": "response",
        "status": "in_progress", "output": []});
    if let Some(previous) = body.get("previous_response_id") {
        reply["previous_response_id"] = previous.clone();
        created["previous_response_id"] = previous.clone();
    }
    if body["stream"] != true {
        return wiremock::ResponseTemplate::new(200).set_body_json(reply);
    }
    let mut events = vec![json!({"type": "response.created", "response": created})];
    for (index, item) in reply["output"].as_array().into_iter().flatten().enumerate() {
        events.push(
            json!({"type": "response.output_item.added", "output_index": index,
            "item": item}),
        );
        if let Some(text) = item["content"][0]["text"].as_str() {
            let middle = text
                .char_indices()
                .nth(text.chars().count() / 2)
                .map_or(text.len(), |(at, _)| at);
            for piece in [&text[..middle], &text[middle..]] {
                events.push(
                    json!({"type": "response.output_text.delta", "item_id": item["id"],
                    "output_index": index, "content_index": 0, "delta": piece}),
                );
            }
        }
        events.push(
            json!({"type": "response.output_item.done", "output_index": index,
            "item": item}),
        );
    }
    events.push(json!({"type": "response.completed", "response": reply}));
    let body: String = events
        .iter()
        .map(|e| {
            format!(
                "event: {}\ndata: {e}\n\n",
                e["type"].as_str().unwrap_or_default()
            )
        })
        .collect();
    wiremock::ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

/// The process id a test agent wrote to `file`, once it has (polls up to 30 s).
pub async fn wait_for_pid(file: &Path) -> u32 {
    for _ in 0..3000 {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{} never got a pid", file.display());
}

/// Whether process `pid` is gone. With `reaped` a zombie still counts as
/// alive (its parent never collected it); without, a zombie is dead, which is
/// all one can ask of a grandchild that an init without a reaper adopted.
pub fn process_gone(pid: u32, reaped: bool) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) if Path::new("/proc/self/stat").exists() => true,
        Ok(stat) => {
            !reaped
                && stat
                    .rsplit(')')
                    .next()
                    .is_some_and(|rest| rest.trim_start().starts_with('Z'))
        }
        // No /proc: ask the shell.
        Err(_) => !Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
    }
}

/// Wait up to `within` for `pid` to be gone (see [`process_gone`]).
pub async fn wait_gone(pid: u32, reaped: bool, within: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    loop {
        if process_gone(pid, reaped) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// One raw HTTP/1.1 request; `(status, whole response)`.
pub async fn raw(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
) -> (u16, String) {
    try_raw(addr, method, path, bearer)
        .await
        .expect("an HTTP response")
}

/// [`raw`], reporting a refused connection or a broken response as an error.
pub async fn try_raw(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
) -> std::io::Result<(u16, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"GetTask","params":{"id":"nope"}}"#;
    let auth = bearer.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    let payload = if method == "POST" {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n{auth}\r\n{body}",
            body.len()
        )
    } else {
        format!("{auth}\r\n")
    };
    let mut stream = tokio::net::TcpStream::connect(addr).await?;
    stream
        .write_all(
            format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{payload}")
                .as_bytes(),
        )
        .await?;
    let mut response = String::new();
    stream.read_to_string(&mut response).await?;
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| std::io::Error::other("no status line"))?;
    Ok((status, response))
}

/// The official A2A client for the server at `addr`, authenticating with
/// `token`. The card says where requests go (the server's `PUBLIC_URL`, which
/// in a test is not where it listens), so the card's URLs are pointed at
/// `addr` first.
pub async fn a2a_client(
    addr: std::net::SocketAddr,
    token: &str,
) -> a2a_client::A2AClient<Box<dyn a2a_client::Transport>> {
    let mut card = a2a_client::agent_card::AgentCardResolver::new(None)
        .resolve(&format!("http://{addr}"))
        .await
        .expect("the agent card");
    for interface in &mut card.supported_interfaces {
        interface.url = format!("http://{addr}/");
    }
    a2a_client::A2AClientFactory::builder()
        .with_interceptor(Arc::new(a2a_client::auth::AuthInterceptor::bearer(token)))
        .build()
        .create_from_card(&card)
        .await
        .expect("an A2A client")
}

/// A copy of the shipped `agent/` under `<tmp>/agent`: what a deployment mounts as `ADAM_AGENT_DIR`,
/// which a test then edits the way a deployment edits it.
pub fn folder() -> TempDir {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    copy(
        // From the repository root, so the tests of `adam-agent`'s coder profile (which include this
        // module) find it too.
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/adam-coder/agent"),
        &tmp.path().join("agent"),
    );
    tmp
}

/// [`folder`] without its `agent/mcp.json`: the shipped agent as a deployment that connects no MCP
/// server mounts it. The shipped file names the GitHub server's sidecar over http
/// (127.0.0.1:8082, with the coder's credentials bound to it by the deployment), which has to be
/// running, so a test that starts a worker on a folder, or assembles one, takes this and says itself
/// which servers it connects (`tests/binary.rs`, `tests/agent_files.rs`); the shipped file is
/// tested as it is.
pub fn plain_folder() -> TempDir {
    let tmp = folder();
    std::fs::remove_file(tmp.path().join("agent/mcp.json"))
        .expect("the shipped agent has an mcp.json");
    tmp
}

/// `agent/instructions.md` of a folder made by [`folder`], rewritten by `edit`.
pub fn edit_instructions(folder: &TempDir, edit: impl FnOnce(String) -> String) {
    let path = folder.path().join("agent/instructions.md");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, edit(text)).unwrap();
}

/// The JSON of a raw HTTP response (see [`raw`]): from the first `{` to the last `}`, which skips
/// the status line and the headers and any chunked-encoding framing.
pub fn json_of(response: &str) -> Value {
    let start = response.find('{').expect("a JSON body");
    let end = response.rfind('}').expect("a JSON body");
    serde_json::from_str(&response[start..=end]).expect("the body is JSON")
}

/// An [`Environment`] for tests: commands still run in this container, but through a session that
/// records every spec it was asked to prepare and every process it was told to kill, and puts
/// `FAKE_ENV=<name>` in the environment of each (so a command can say where it ran). It also
/// records what it was asked to ensure and release, and can be made to fail or to say what it
/// holds.
pub struct FakeEnvironment {
    /// The workspace root, to say whether a run's workspace was there when it was released.
    root: Option<PathBuf>,
    pub session: Arc<FakeSession>,
    /// The runs `ensure` was called for.
    pub ensured: Cell<Vec<String>>,
    /// The runs `release` was called for, and whether their workspace still existed then.
    pub released: Cell<Vec<(String, bool)>>,
    /// What `held_runs` says.
    pub held: Cell<Vec<String>>,
    /// The steps `ensure` reports before it returns.
    pub steps: Cell<Vec<EnvStep>>,
    /// `ensure` fails with this, once set.
    pub ensure_fails: Cell<Option<fn() -> EnvError>>,
    /// `release` fails while this is set.
    pub release_fails: AtomicBool,
    /// `ensure` never returns while this is set (an environment that takes forever to build).
    pub hang: AtomicBool,
    /// The next this many calls of `ensure` fail with `Unavailable` (a quota that is used up), and
    /// then it works.
    pub unavailable_for: AtomicUsize,
    /// The runs `seal` was called for, each with the directory names of the slots the run's
    /// workspace had at that moment (so a test can tell the call came after the slot was added).
    pub sealed: Cell<Vec<(String, Vec<String>)>>,
    /// `seal` fails with this, once set.
    pub seal_fails: Cell<Option<fn() -> EnvError>>,
    /// The image each run was set to, as the tool asked (`set_image`).
    pub images: Cell<Vec<(String, Option<String>)>>,
    /// The variables each run was set to (`set_variables`): the names and values as the tool gave
    /// them, `None` for a run that was cleared. Values stay in the test, as they stay in the pod.
    pub variables: Cell<Vec<(String, Option<ChosenVariables>)>>,
    /// The names the fake's own "pod template" sets, which `reserved_variables` adds to the run
    /// environment's.
    pub template_names: Cell<Vec<String>>,
    /// What `repository_image_prefixes` says: `None` for an environment that is not run pods, `Some`
    /// (possibly empty) for one that is.
    pub prefixes: Option<Vec<String>>,
    /// What `workspace_image` says (`RUN_POD_WORKSPACE_IMAGE`).
    pub workspace: Option<String>,
    /// When set, `release` makes the pod "again": the session's instance becomes this one, as a
    /// real run pod's UID changes when it is deleted and made.
    pub instance_after_release: Cell<Option<String>>,
}

/// The names and values a run's pod was given.
pub type ChosenVariables = BTreeMap<String, String>;

/// The session of a [`FakeEnvironment`].
#[derive(Default)]
pub struct FakeSession {
    /// The specs it was asked to prepare, in order.
    pub specs: Cell<Vec<ExecSpec>>,
    /// What it prepared.
    pub prepared: Cell<Vec<ExecId>>,
    /// What it was told to kill.
    pub killed: Cell<Vec<ExecId>>,
    /// Variables added to every prepared command.
    pub extra_env: Cell<BTreeMap<String, String>>,
    /// What the session says it is; this container when not set.
    pub kind: Cell<Option<EnvKind>>,
    /// The digest the session says the node pulled (`EnvSession::image_digest`); none when not set.
    pub digest: Cell<Option<String>>,
    /// The pod instance the session says it is (`EnvSession::instance`); none when not set. A test
    /// sets another to say the pod was made again.
    pub instance: Cell<Option<String>>,
    /// What the session says its processes reserve (`EnvSession::sandbox_shape`); `None`: it is not
    /// metered.
    pub shape: Cell<Option<SandboxShape>>,
    /// `kill` never returns while this is set (an exec that does not answer).
    pub kill_hangs: AtomicBool,
}

impl FakeSession {
    /// Make the session a pod of the given requests: metered, as a run pod is.
    pub fn as_pod(&self, cpu_millis: Option<u64>, memory_bytes: Option<u64>) {
        self.kind.set(Some(EnvKind::Kubernetes {
            pod: "adam-run-fake".to_owned(),
            image: None,
        }));
        self.shape
            .set(Some(SandboxShape::new(cpu_millis, memory_bytes)));
    }
}

impl FakeEnvironment {
    /// A fake with nothing held, no steps, and nothing failing. `root` is the workspace root of the
    /// fixture, for [`released`](Self::released).
    pub fn new(root: Option<&Path>) -> Arc<Self> {
        Self::build(root, None)
    }

    /// A fake that says it runs a run's commands in run pods, with these image prefixes
    /// (`RUN_POD_REPOSITORY_IMAGES`): what `use_repository_environment` is offered with.
    pub fn in_run_pods(root: Option<&Path>, prefixes: &[&str]) -> Arc<Self> {
        Self::build(
            root,
            Some(prefixes.iter().map(|prefix| (*prefix).to_owned()).collect()),
        )
    }

    /// [`in_run_pods`](Self::in_run_pods) with a `workspace` image pinned by the deployment.
    pub fn in_run_pods_pinned(
        root: Option<&Path>,
        prefixes: &[&str],
        workspace: &str,
    ) -> Arc<Self> {
        let mut fake = Self::build_with(
            root,
            Some(prefixes.iter().map(|prefix| (*prefix).to_owned()).collect()),
        );
        fake.workspace = Some(workspace.to_owned());
        Arc::new(fake)
    }

    fn build(root: Option<&Path>, prefixes: Option<Vec<String>>) -> Arc<Self> {
        Arc::new(Self::build_with(root, prefixes))
    }

    fn build_with(root: Option<&Path>, prefixes: Option<Vec<String>>) -> Self {
        let session = Arc::new(FakeSession::default());
        session
            .extra_env
            .with(|state| state.insert("FAKE_ENV".to_owned(), "fake".to_owned()));
        Self {
            root: root.map(Path::to_path_buf),
            session,
            ensured: Cell::new(Vec::new()),
            released: Cell::new(Vec::new()),
            held: Cell::new(Vec::new()),
            steps: Cell::new(Vec::new()),
            ensure_fails: Cell::new(None),
            release_fails: AtomicBool::new(false),
            hang: AtomicBool::new(false),
            unavailable_for: AtomicUsize::new(0),
            sealed: Cell::new(Vec::new()),
            seal_fails: Cell::new(None),
            images: Cell::new(Vec::new()),
            variables: Cell::new(Vec::new()),
            template_names: Cell::new(vec!["TEMPLATE_PROXY".to_owned()]),
            prefixes,
            workspace: None,
            instance_after_release: Cell::new(None),
        }
    }
}

#[async_trait]
impl Environment for FakeEnvironment {
    async fn ensure(
        &self,
        workspace: &RunWorkspace,
        progress: &dyn EnvProgress,
    ) -> Result<Arc<dyn EnvSession>, EnvError> {
        self.ensured
            .with(|state| state.push(workspace.run().to_owned()));
        for step in self.steps.get() {
            progress.step(step.clone());
        }
        if self.hang.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let left = self.unavailable_for.load(Ordering::SeqCst);
        if left > 0 {
            self.unavailable_for.store(left - 1, Ordering::SeqCst);
            return Err(EnvError::Unavailable(
                "the namespace's quota of run pods is used up".to_owned(),
            ));
        }
        if let Some(fail) = self.ensure_fails.get() {
            return Err(fail());
        }
        Ok(self.session.clone())
    }

    async fn release(&self, run: &str) -> Result<(), EnvError> {
        let present = self
            .root
            .as_ref()
            .is_some_and(|root| root.join("workspaces").join(run).exists());
        self.released
            .with(|state| state.push((run.to_owned(), present)));
        if self.release_fails.load(Ordering::SeqCst) {
            return Err(EnvError::Unavailable("the runtime is down".to_owned()));
        }
        self.held.with(|state| state.retain(|held| held != run));
        if let Some(instance) = self.instance_after_release.get() {
            self.session.instance.set(Some(instance));
        }
        Ok(())
    }

    async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
        Ok(self.held.get())
    }

    async fn seal(&self, workspace: &RunWorkspace) -> Result<(), EnvError> {
        let slots = workspace
            .slots()
            .await
            .map(|slots| slots.iter().map(|slot| slot.dir().to_owned()).collect())
            .unwrap_or_default();
        self.sealed
            .with(|state| state.push((workspace.run().to_owned(), slots)));
        match self.seal_fails.get() {
            Some(fail) => Err(fail()),
            None => Ok(()),
        }
    }

    async fn set_image(&self, run: &str, image: Option<&str>) -> Result<(), EnvError> {
        self.images
            .with(|state| state.push((run.to_owned(), image.map(str::to_owned))));
        Ok(())
    }

    fn repository_image_prefixes(&self) -> Option<&[String]> {
        self.prefixes.as_deref()
    }

    fn workspace_image(&self) -> Option<&str> {
        self.workspace.as_deref()
    }

    async fn set_variables(
        &self,
        run: &str,
        variables: Option<&adam_workspace::RepositoryVariables>,
    ) -> Result<(), EnvError> {
        let set = variables.filter(|set| !set.is_empty());
        if let Some(set) = set {
            // As a real environment does: the second wall behind the tool's own check.
            set.check(&self.reserved_variables())?;
        }
        self.variables.with(|state| {
            state.push((
                run.to_owned(),
                set.map(|set| {
                    set.iter()
                        .map(|(k, v)| (k.to_owned(), v.to_owned()))
                        .collect()
                }),
            ));
        });
        Ok(())
    }

    fn reserved_variables(&self) -> adam_workspace::ReservedVariables {
        adam_workspace::ReservedVariables::of_the_run_environment()
            .with_names(self.template_names.get())
    }
}

#[async_trait]
impl EnvSession for FakeSession {
    fn describe(&self) -> EnvDescription {
        EnvDescription {
            kind: self
                .kind
                .read(|state| state.clone().unwrap_or(EnvKind::Local)),
            summary: "a fake environment".to_owned(),
        }
    }

    fn sandbox_shape(&self) -> Option<SandboxShape> {
        self.shape.get()
    }

    fn image_digest(&self) -> Option<String> {
        self.digest.get()
    }

    fn instance(&self) -> Option<String> {
        self.instance.get()
    }

    fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError> {
        let mut prepared = LocalSession.prepare(spec)?;
        for (name, value) in self.extra_env.get() {
            prepared.env.insert(name.into(), value.into());
        }
        self.specs.with(|state| state.push(spec.clone()));
        self.prepared
            .with(|state| state.push(prepared.exec.clone()));
        Ok(prepared)
    }

    async fn kill(&self, exec: &ExecId) {
        self.killed.with(|state| state.push(exec.clone()));
        if self.kill_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

/// [`a2a_client`](a2a_client) that also activates `extension` (the `A2A-Extensions` header) on every
/// call, as a client of a contract such as `child-sessions/v1` does. The card's URLs are pointed at
/// `addr` first.
pub async fn a2a_client_activating(
    addr: std::net::SocketAddr,
    token: &str,
    extension: &str,
) -> a2a_client::A2AClient<Box<dyn a2a_client::Transport>> {
    let mut card = a2a_client::agent_card::AgentCardResolver::new(None)
        .resolve(&format!("http://{addr}"))
        .await
        .expect("the agent card");
    for interface in &mut card.supported_interfaces {
        interface.url = format!("http://{addr}/");
    }
    a2a_client::A2AClientFactory::builder()
        .with_interceptor(std::sync::Arc::new(
            a2a_client::auth::AuthInterceptor::bearer(token),
        ))
        .with_interceptor(std::sync::Arc::new(
            a2a_client::auth::AuthInterceptor::custom("A2A-Extensions", extension),
        ))
        .build()
        .create_from_card(&card)
        .await
        .expect("an A2A client")
}
