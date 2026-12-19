//! Configuration of the `adam-coder` binary, read from the environment.
//!
//! The variables every agent binary shares (`ROLE`, `DATABASE_URL`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`,
//! `LISTEN_ADDR`, `WORKERS`, `WORKER_ID`, `MODEL_*`, `MCP_ALLOW_*`) are read by
//! [`adam_service`] (`ServiceConfig`, `ModelConfig`, `McpSettings`), with the same names, defaults and
//! messages for every binary; the coder reads its own beside them.
//!
//! | Variable | Meaning | Default |
//! |---|---|---|
//! | `ROLE` | what this process runs: `all`, `control-plane` or `worker` ([`adam_host::Role`]) | `all` |
//! | `DATABASE_URL` | the run store: `postgres://`/`postgresql://`, `mongodb://`/`mongodb+srv://` or `sqlite://<path>` (one file, one process; `ROLE=all` only) | required |
//! | `A2A_BEARER_TOKENS` | comma-separated tokens accepted by the A2A server | required for `all` and `control-plane`, non-empty (fail closed) |
//! | `PUBLIC_URL` | URL clients reach the JSON-RPC endpoint at (agent card) | required for `all` and `control-plane` |
//! | `LISTEN_ADDR` | bind address: the A2A server, or for `worker` its `/healthz` listener | `0.0.0.0:8080` |
//! | `MODEL_BASE_URL` | OpenAI-compatible gateway, with its `/v1` prefix | required for `all` and `worker` |
//! | `MODEL_API_KEY` | bearer token for it (may be empty for local servers) | required for `all` and `worker` |
//! | `MODEL` | model alias of the agent itself | required for `all` and `worker` |
//! | `GITHUB_TOKEN` | git push and pull request token; only ever sent to the `ALLOWED_REPO_HOSTS` | one of this or the App's three, for `all` and `worker` |
//! | `GITHUB_APP_ID` | the GitHub App's application ID or client ID (the JWT's `iss`); App mode, instead of `GITHUB_TOKEN` | required with the App's other two |
//! | `GITHUB_APP_INSTALLATION_ID` | the installation's ID, a positive integer: **pins** the App to that one installation, which serves every repository (no lookup) | App mode: this or `GITHUB_APP_OWNERS`, exactly one |
//! | `GITHUB_APP_OWNERS` | the accounts (users and organisations, comma- or space-separated, compared without case) the App may act for, **without a pin**: the installation of each repository's owner is found with the App's JWT. `*` is every account the App is installed on (a startup warning: a public App can be installed by anyone). Refused with a pin and in token mode (exit 78) | App mode: this or `GITHUB_APP_INSTALLATION_ID`, exactly one |
//! | `GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_APP_PRIVATE_KEY` | the App's private key, a PEM (PKCS#1 or PKCS#8), as a file or inline (`\n` escapes accepted); exactly one; parsed at startup | one required in App mode |
//! | `ALLOW_COMMANDS_NEXT_TO_SECRETS` | roles that run workers: `true` accepts, and `false` (the default) refuses at startup (exit 78), a GitHub App whose private key is a **file** (`GITHUB_APP_PRIVATE_KEY_PATH`) while the commands of a run run in this container (`RUN_ENVIRONMENT=local`): a command runs as the user that can read the file, so it can mint installation tokens and act as the App at any access tier, a `plan` included. The coder still logs a warning when it is accepted. Nothing else reads it: `kubernetes` and a key given inline (`GITHUB_APP_PRIVATE_KEY`) need no override. `true`, `1`, `false` and `0` (any case); anything else is exit 78 | `false` |
//! | `ALLOWED_REPO_HOSTS` | comma-separated hosts (`name` for any port, or `name:port`) repositories may live on; the token is scoped to them; the first is the host `owner/name` stands for | `github.com` |
//! | `CREATE_REPO_OWNERS` | comma- or space-separated owners (users or organisations) `create_repository` may create repositories for, after the person agrees (not under the `bypass` access tier). A list restricts to exactly these. Empty: a GitHub App creates for the accounts it acts for (**not** with `GITHUB_APP_OWNERS=*`: list the owners), a token creates nothing (the tool is off) | empty |
//! | `MAX_ACCESS_TIER` | the highest access tier a person may pick for a message: `plan`, `edits`, `auto` or `bypass` ([`tier`](crate::tier)). The card lists the tiers up to it and the tools check it again. `bypass` (rename and delete repositories, no consent form) is the deployment's opt-in. Read by every role | `auto` |
//! | `ALLOW_LOCAL_REPOS` | also accept local paths, `file://` and plain `http://` repositories (development and tests only) | `false` |
//! | `GITHUB_API_URL` | GitHub REST API root (GitHub Enterprise: `https://<host>/api/v3`; tests: a mock) | `https://api.github.com` |
//! | `GITHUB_MCP_URL` | where the GitHub MCP server (`github-mcp-server http`, a sidecar of the pod) listens, for the agent folder's `mcp.json`: only the origin counts, and the folder's `github` server must be at it. The coder gives that server the credentials of each call ([`GitHubReadBearer`](crate::GitHubReadBearer)); the server holds none | `http://127.0.0.1:8082` |
//! | `WORKSPACE_ROOT` | mirrors and worktrees (persistent storage) | `/work` |
//! | `GIT_SANDBOX_SOCKET` | the Unix socket of an `adam-git-sandbox` server (an absolute path). When set, the `git` commands that carry no credential (`status`, `add`, `diff`, `commit` and its plumbing, `worktree`, `config`, the `apply` of a patch, ...) run **there**, in a container with no secret, because git runs what a repository's configuration names and a run controls some repositories; the commands that talk to a remote (`fetch`, `push`, `ls-remote`) stay in this container, on the bare mirror, after its configuration has been put back to what the workspace writes. The sandbox's container must mount `WORKSPACE_ROOT` at the same path, and a sandbox that cannot be reached makes those commands fail: they are never run here instead. Unset (the default): every `git` runs in this container, which is **not** protected from the repositories a run controls. [`adam_workspace::Workspaces::with_git_sandbox`] | unset |
//! | `WORKSPACE_PLACEMENT` | where the files of a run live: `shared`, `affinity` or `isolated` ([`adam_host::Placement`]); `a2a-only` is refused | `shared` |
//! | `WORKER_ID` | stable identity of this worker: the lease identity and, with `affinity` or `isolated`, the run owner; letters, digits, `.`, `_`, `-` | random per process; required for `affinity` and `isolated` |
//! | `WORKERS` | runs advanced concurrently by this process | `4` |
//! | `MAX_CHECK_CYCLES` | failed `run_checks` in a repository before the agent must stop | `3` |
//! | `SCRATCH_CHECK_CYCLES` | the same for a scratch project, counted apart | `5` |
//! | `WORKSPACE_SWEEP_SECS` | how often the janitor removes the workspaces of finished runs; `0` turns it off | `300` |
//! | `SCRATCH_IDLE_DAYS` | the idle time of a conversation: how many days after the last task of it the janitor removes its **images**. A scratch project is never removed: it has no remote, so it holds unpushed work, and the workspace that holds it is kept (ADR 0065 decision 7) | `7` |
//! | `MIRROR_IDLE_TTL` | days a mirror (a person's, or an old shared one) may go unused before the janitor removes it; `0` turns the sweep off. A mirror with a run's worktree on it, a lock held, or a local `agent/*` commit no `origin` ref has is never removed (ADR 0041 known limits, issue 122); the next run makes it again from the remote | `0` |
//! | `CHECK_TIMEOUT_SECS` | time limit of one `run_checks` command | `900` |
//! | `BACKGROUND_COMMANDS_MAX` | commands of one run that keep running (`start_command`) at once, 1 to 16; `0` is refused (exit 78) | `4` |
//! | `BACKGROUND_COMMAND_MAX_SECS` | how long a command that keeps running may run before it is stopped, 60 to 86400; `0` is refused (exit 78) | `3600` |
//! | `BACKGROUND_SWEEP_SECS` | how often the sweep looks at the runs that have such commands and stops those of a run that is over (a cancel never calls the agent, so this is how long its commands can outlive it), 1 to 3600; `0` is refused (exit 78) | `15` |
//! | `LANGUAGE_SERVERS` | roles that run workers: `on` offers `file_diagnostics`, `find_definition` and `find_references` (a language server of the environment, kept between calls); `off` removes the three tools from the set; anything else is refused (exit 78) | `on` |
//! | `LANGUAGE_SERVER_IDLE_SECS` | how long a language server that no call uses is kept before it is stopped, 30 to 86400; `0` is refused (exit 78) | `600` |
//! | `LANGUAGE_SERVERS_MAX` | the most language servers this worker holds at once, for all its runs (the least recently used one that is not working is stopped for the next), 1 to 32; `0` is refused (exit 78) | `4` |
//! | `CHECK_OUTPUT_TAIL_BYTES` | the bound of a tool result the model reads whole: the output tail `run_checks`, `run` and `run_command` show, and the most bytes of an MCP server's result shown before it is kept and paged ([`WorkerConfig::mcp_policy`], ADR 0090) | `16384` |
//! | `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL` | identity of the commits. As a GitHub App, unset: the App's bot, `<slug>[bot]` with its `<id>+<slug>[bot]@users.noreply.github.com` email, read from GitHub at startup; and the commits are published through the API, so GitHub signs them (Verified) | `adam-coder`, `adam-coder@users.noreply.github.com` |
//! | `PR_DRAFT` | open pull requests as drafts (`true`/`false`) | `false` |
//! | `MCP_ALLOW_STDIO` | let an agent folder's `mcp.json` start local processes (`command` servers) | `false` |
//! | `MCP_ALLOW_INSECURE` | let it reach plain-`http` MCP servers on other machines (development only) | `false` |
//! | `MCP_ALLOW_URL_VARS` | let it write `${VAR}` in a server's `url` (headers may always) | `false` |
//! | `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s (1 to 86400); a larger value is lowered to it, with a warning at startup | `900` |
//! | `THREAD_TOOLS_MAX_CALL_SECS` | the longest a call to a tool of the thread's tools endpoint is waited for, whatever time the tool says it may take (1 to 86400); a tool that says nothing is waited for 60 s | `3600` |
//! | `RUN_ENVIRONMENT` | where a run's commands run: `local` (this container: on a desktop, the person's own work sandbox) or `kubernetes` (a pod of its own for each run, ADR 0019) | `local` |
//! | `RUN_POD_TEMPLATE_FILE` | with `kubernetes`: the Pod (YAML or JSON) every run pod is made from: image, resources, priority class, security context, volumes, variables from Secrets, node affinity; the chart mounts it; an existing file | required with `kubernetes` |
//! | `RUN_POD_NAMESPACE` | the namespace of the run pods: the coder's own | the ServiceAccount's namespace file; required when there is none |
//! | `RUN_POD_INSTANCE` | the release's `app.kubernetes.io/instance`: the label that finds this deployment's pods; a label value | required with `kubernetes` |
//! | `RUN_POD_CONTAINER` | the container of the template the commands run in | `run` |
//! | `RUN_POD_EXEC_BINARY` | the program that runs one command in a pod (shipped in the image) | `adam-kube-exec` |
//! | `RUN_POD_READY_TIMEOUT_SECS` | how long a pod may take to be ready: scheduling, pulling the image, starting | `300` |
//! | `RUN_POD_IDLE_SECS` | how long no command may have used a pod before it is deleted (the next command makes another; the files are on the volume); `0` keeps it until the run ends | `900` |
//! | `RUN_POD_WAIT_SECS` | how long a run waits, trying again with a growing pause, for a pod the cluster cannot give now (the quota is used up, no node has room), before the tool fails | `600` |
//! | `RUN_POD_REPOSITORY_IMAGES` | with `kubernetes`: the image prefixes a repository's `devcontainer.json` may name (`use_repository_environment`, ADR 0052), comma- or space-separated; each ends with `/` (a registry path) or `:` (a tag), never a bare host. Empty: the tool is never offered and the run pods use the template's image | empty |
//! | `RUN_POD_WORKSPACE_IMAGE` | with `kubernetes`: the `workspace` image, pinned by digest as `<name>@sha256:<64 hex digits>` (a tag is refused at startup, exit 78), that a repository gets as its dev container when it opted in (`.adam/environment.json`, `{"workspace": true}`) and has no `devcontainer.json` (`use_repository_environment`, ADR 0052 slice 7b). The deployment's own value: not matched against `RUN_POD_REPOSITORY_IMAGES`, but the admission policy must admit it. Empty: a repository that opted in is refused, naming this variable, and a repository that did not is unchanged | empty |
//! | `RUN_POD_CPU_GUARD` | with `kubernetes`: `true` turns the CPU guard on (draft, mining detection): a run pod whose CPU stays high with no tool activity is flagged, and its run stopped with the action `stop`. It reads the pods' CPU from the metrics API, so **metrics-server must be installed** and the coder's Role must allow `get` on `pods` of `metrics.k8s.io`; without them nothing is judged and nothing is stopped. `true`, `1`, `false`, `0` | `false` |
//! | `RUN_POD_CPU_GUARD_ACTION` | `stop` cancels the run (reason `cpu_guard`), deletes its pod and makes no pod for it again; `flag` logs and counts only | `stop` |
//! | `RUN_POD_CPU_GUARD_SOURCE` | where the CPU is read: `metrics-api` (the only one) | `metrics-api` |
//! | `RUN_POD_CPU_GUARD_SAMPLE_SECS` | how often each pod is looked at; 10 to 300 | `30` |
//! | `RUN_POD_CPU_GUARD_HIGH_FRACTION` | the fraction of the run container's CPU limit (its request when it has no limit) that counts as high; 0.5 to 1.0 | `0.8` |
//! | `RUN_POD_CPU_GUARD_QUIET_SECS` | how long no tool may have used the pod, and no foreground command run in it, for the pod to be quiet; 60 to 3600; with `stop` at most `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | `300` |
//! | `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | how long the pod must be high and quiet, with no gap in the samples, to be flagged; 120 to 7200, and at least twice the sample interval | `600` |
//! | `RUN_POD_CPU_GUARD_WARMUP_SECS` | samples this long after the pod is ready are ignored (image pull and unpack); 0 to 900 | `120` |
//! | `RUN_POD_CPU_GUARD_WARN_SECS` | rule R2, warn only: the CPU high for this long **even with tool activity** is logged and counted, never stopped; `0` is off, else 600 to 86400 | `0` |
//! | `ADAM_EXTRA_MCP_FILE` | roles that run workers: a file of extra MCP servers, in the shape of `mcp.json`, added to the agent's own (the folder's, or the embedded copy's) before they connect; it must be an existing file, and a server name the agent already has is refused at startup (exit 78). A variable it names as `${VAR}` is hidden from every process the coder starts and its value is redacted from tool output, like the `mcp.json`'s own | unset: only the agent's own servers |
//! | `ADAM_REFERENCES_FILE` | roles that run workers: a file of references, `{"references": [{"name", "url", "branch"?, "description"}]}`: repositories the agent may **read** beside the one it works on and never write, **added** to the `references:` of the agent's own files; it must be an existing file of valid references, and a name the agent already declares is refused at startup (exit 78). See [`tools::references`](crate::tools::references) | unset: only the agent's own references |
//! | `ADAM_AGENT_DIR` | the folder that holds `agent/` (or `agent/` itself): the coder's instructions, card, skills and subagents, read once at startup by every role ([`AgentFiles`](crate::AgentFiles)); it must exist | unset: the copy embedded in the binary |
//!
//! # Roles
//!
//! `ROLE` picks the halves this process runs, and each half brings its own variables:
//!
//! * **Every role** needs `DATABASE_URL`.
//! * **The control plane** (`all`, `control-plane`) also needs `A2A_BEARER_TOKENS` and
//!   `PUBLIC_URL`: it serves A2A and starts, delivers to, cancels and views runs, which needs only
//!   the agent's name and its `init` ([`CoderStarter`](crate::CoderStarter)), so it holds no model
//!   or GitHub configuration.
//! * **The workers** (`all`, `worker`) need everything a step uses, the `MODEL_*`, `MODEL`
//!   variables and a GitHub credential (`GITHUB_TOKEN`, or the `GITHUB_APP_*` variables: both, or a
//!   partial App set, is refused with every problem listed), and read the rest of the table above (the workspace, the
//!   checks, the commit identity, what MCP servers a folder may start or reach). They arrive in [`Config::worker`] as a
//!   [`WorkerConfig`], which is `Some` exactly when [`Role::runs_workers`](adam_host::Role::runs_workers).
//!
//! # Removed variables
//!
//! `OPENCODE_MODEL`, `OPENCODE_COMMAND` and `OPENCODE_BINARY` were the coder's OpenCode (ADR 0038).
//! `DEVCONTAINER_*`, `CONTAINER_HOST` were the repository's devcontainer on a rootless Podman
//! service (ADR 0052,
//! a hard cutover). They are ignored, not refused: nothing is less safe without them, and a
//! deployment rendered from an older chart still sets one. Each one that is set is named in
//! [`Config::ignored`], and the process logs one warning for it.
//!
//! The one exception is `DEVCONTAINER_RUNTIME=podman`: that value **asked for the Podman path**, and
//! a deployment that asked for it must not start and silently run its commands in the coder. It is a
//! configuration error (exit 78) that names ADR 0052. Every other value of the variable is ignored
//! with a warning, like the rest.
//!
//! # Workspace placement
//!
//! `WORKSPACE_PLACEMENT` and `WORKER_ID` are read by the roles that run workers (see
//! ADR 0002):
//!
//! | `WORKSPACE_PLACEMENT` | Workspace root of the worker | Runs |
//! |---|---|---|
//! | `shared` (default) | `WORKSPACE_ROOT`, a volume every worker mounts | any worker steps any run |
//! | `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | pinned to the worker that first claimed them |
//! | `isolated` | `WORKSPACE_ROOT`, a volume of this worker only | pinned, as above |
//! | `a2a-only` | | refused: the coder's tools all need a workspace |
//!
//! A pinning placement without `WORKER_ID` is refused, because a random id would strand every
//! run at the next restart. A pinned run whose worker never returns is stranded (nothing adopts it).
//!
//! `ADAM_AGENT_DIR` is read by every role: the control plane serves the card from the folder, the workers
//! run its prompt. Its contents are checked when `serve` loads them (`name: coder`, valid files), before
//! anything connects; here only that the path is a directory.
//!
//! What a role does not use is not validated: a chart may set a variable for every role, and a
//! malformed `GITHUB_API_URL` does not stop a control plane. `LISTEN_ADDR` is read by every role.
//!
//! Every problem is reported at once, so a misconfigured deployment is fixed
//! in one round trip. Secrets are wrapped in [`SecretString`] and never appear
//! in `Debug` output.

use std::path::PathBuf;
use std::time::Duration;

use adam::AGENT_DIR_ENV;
use adam_a2a::AccessTier;
use adam_cell::Lazy;
use adam_code_host_github::{AppKey, AppOwners};
use adam_config::{Key, Kind, Settings};
use adam_host::Placement;
pub use adam_service::{ConfigError, McpSettings};
use adam_service::{
    ModelConfig, ServiceConfig, WorkerSettings, endpoint_for_logs, parse_flag, parse_or,
};
use adam_workspace::WorkspaceError;
use secrecy::{ExposeSecret as _, SecretString};
use url::Url;

/// The variable that is the deployment's ceiling on the self-improvement memory.
pub const SI_MEMORY_ENV: &str = "SI_MEMORY";

/// The variable that names the folder L1 keeps its problems in.
pub const SI_MEMORY_DIR_ENV: &str = "SI_MEMORY_DIR";

/// `SI_MEMORY`: `on` (the default) or `off`; anything else is a problem and the process does not
/// start, as ADR 0081 decision 12 requires of a bad memory configuration. The same rule as
/// `adam-agent`'s.
fn parse_si_memory(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> adam::SiMemoryCeiling {
    let Some(raw) = get(SI_MEMORY_ENV) else {
        return adam::SiMemoryCeiling::On;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" => adam::SiMemoryCeiling::On,
        "off" => adam::SiMemoryCeiling::Off,
        _ => {
            problems.push(format!(
                "{SI_MEMORY_ENV} must be `on` or `off`, got {:?}",
                raw.trim()
            ));
            adam::SiMemoryCeiling::On
        }
    }
}

/// The variable whose value `podman` is refused: read apart from the others of [`ENV_ONLY`].
const DEVCONTAINER_RUNTIME: &str = "DEVCONTAINER_RUNTIME";

/// The variables the coder no longer uses: ignored when set, and named once at startup.
///
/// `OPENCODE_MODEL`, `OPENCODE_COMMAND` and `OPENCODE_BINARY` were the coder's OpenCode (ADR 0038);
/// the rest were the Podman devcontainer path (ADR 0052). `DEVCONTAINER_RUNTIME` is read apart,
/// because one of its values is refused rather than ignored.
///
/// They have **no key** in the configuration file: they are read only to warn (or refuse `podman`),
/// from the process environment alone, so a deployment that still sets one gets its warning as
/// before.
pub const ENV_ONLY: &[&str] = &[
    "OPENCODE_MODEL",
    "OPENCODE_COMMAND",
    "OPENCODE_BINARY",
    "DEVCONTAINER_DEFAULT_IMAGE",
    "DEVCONTAINER_NETWORK",
    "DEVCONTAINER_DEPLOYMENT_ID",
    "DEVCONTAINER_UP_TIMEOUT_SECS",
    "DEVCONTAINER_SETUP_TIMEOUT_SECS",
    "DEVCONTAINER_PREPULL",
    "DEVCONTAINER_CLI",
    "DEVCONTAINER_PODMAN",
    "DEVCONTAINER_CACHE_DIR",
    "CONTAINER_HOST",
    DEVCONTAINER_RUNTIME,
];

/// The coder's own rows of the table, beside [`adam_service::KEYS`] (ADR 0099): the GitHub
/// credentials, the workspace, the checks, the language servers, the background commands and where
/// a run's processes run.
const CODER_KEYS: &[Key] = &[
    Key::new(
        "agent.references_file",
        "ADAM_REFERENCES_FILE",
        Kind::String,
    ),
    // The GitHub credentials: a token, or an App (an id, an installation or its owners, a key).
    Key::new("github.token", "GITHUB_TOKEN", Kind::String).secret(),
    Key::new("github.app.id", "GITHUB_APP_ID", Kind::String),
    Key::new(
        "github.app.installation_id",
        "GITHUB_APP_INSTALLATION_ID",
        Kind::Int,
    ),
    Key::new("github.app.owners", "GITHUB_APP_OWNERS", Kind::List),
    Key::new(
        "github.app.private_key_path",
        "GITHUB_APP_PRIVATE_KEY_PATH",
        Kind::String,
    ),
    Key::new(
        "github.app.private_key",
        "GITHUB_APP_PRIVATE_KEY",
        Kind::String,
    )
    .secret(),
    Key::new("github.api_url", "GITHUB_API_URL", Kind::String)
        .default_value("https://api.github.com"),
    Key::new("github.mcp_url", "GITHUB_MCP_URL", Kind::String)
        .default_value("http://127.0.0.1:8082"),
    Key::new(
        "coder.allow_commands_next_to_secrets",
        "ALLOW_COMMANDS_NEXT_TO_SECRETS",
        Kind::Bool,
    )
    .default_value("false"),
    Key::new("coder.allowed_repo_hosts", "ALLOWED_REPO_HOSTS", Kind::List)
        .default_value("github.com"),
    Key::new("coder.create_repo_owners", "CREATE_REPO_OWNERS", Kind::List),
    Key::new("coder.max_access_tier", "MAX_ACCESS_TIER", Kind::String).default_value("auto"),
    Key::new("coder.allow_local_repos", "ALLOW_LOCAL_REPOS", Kind::Bool).default_value("false"),
    Key::new("coder.workspace.root", "WORKSPACE_ROOT", Kind::String).default_value("/work"),
    Key::new("git_sandbox.socket", "GIT_SANDBOX_SOCKET", Kind::String),
    Key::new(
        "coder.workspace.placement",
        "WORKSPACE_PLACEMENT",
        Kind::String,
    )
    .default_value("shared"),
    Key::new(
        "coder.workspace.sweep_secs",
        "WORKSPACE_SWEEP_SECS",
        Kind::Int,
    )
    .default_value("300"),
    Key::new("coder.scratch.idle_days", "SCRATCH_IDLE_DAYS", Kind::Int).default_value("7"),
    Key::new(
        "coder.workspace.mirror_idle_ttl",
        "MIRROR_IDLE_TTL",
        Kind::Int,
    )
    .default_value("0"),
    Key::new("coder.checks.max_cycles", "MAX_CHECK_CYCLES", Kind::Int).default_value("3"),
    Key::new(
        "coder.scratch.check_cycles",
        "SCRATCH_CHECK_CYCLES",
        Kind::Int,
    )
    .default_value("5"),
    Key::new("coder.checks.timeout_secs", "CHECK_TIMEOUT_SECS", Kind::Int).default_value("900"),
    Key::new(
        "coder.checks.output_tail_bytes",
        "CHECK_OUTPUT_TAIL_BYTES",
        Kind::Int,
    )
    .default_value("16384"),
    Key::new("coder.background.max", "BACKGROUND_COMMANDS_MAX", Kind::Int).default_value("4"),
    Key::new(
        "coder.background.max_secs",
        "BACKGROUND_COMMAND_MAX_SECS",
        Kind::Int,
    )
    .default_value("3600"),
    Key::new(
        "coder.background.sweep_secs",
        "BACKGROUND_SWEEP_SECS",
        Kind::Int,
    )
    .default_value("15"),
    // `on` or `off`.
    Key::new(
        "coder.language_servers.enabled",
        "LANGUAGE_SERVERS",
        Kind::String,
    )
    .default_value("on"),
    Key::new(
        "coder.language_servers.idle_secs",
        "LANGUAGE_SERVER_IDLE_SECS",
        Kind::Int,
    )
    .default_value("600"),
    Key::new(
        "coder.language_servers.max",
        "LANGUAGE_SERVERS_MAX",
        Kind::Int,
    )
    .default_value("4"),
    Key::new("coder.git_author.name", "GIT_AUTHOR_NAME", Kind::String).default_value("adam-coder"),
    Key::new("coder.git_author.email", "GIT_AUTHOR_EMAIL", Kind::String)
        .default_value("adam-coder@users.noreply.github.com"),
    Key::new("coder.pr_draft", "PR_DRAFT", Kind::Bool).default_value("false"),
    Key::new("run_pod.environment", "RUN_ENVIRONMENT", Kind::String).default_value("local"),
    Key::new(
        "run_pod.template_file",
        "RUN_POD_TEMPLATE_FILE",
        Kind::String,
    ),
    Key::new("run_pod.namespace", "RUN_POD_NAMESPACE", Kind::String),
    Key::new("run_pod.instance", "RUN_POD_INSTANCE", Kind::String),
    Key::new("run_pod.container", "RUN_POD_CONTAINER", Kind::String).default_value("run"),
    Key::new("run_pod.exec_binary", "RUN_POD_EXEC_BINARY", Kind::String)
        .default_value("adam-kube-exec"),
    Key::new(
        "run_pod.ready_timeout_secs",
        "RUN_POD_READY_TIMEOUT_SECS",
        Kind::Int,
    )
    .default_value("300"),
    Key::new("run_pod.idle_secs", "RUN_POD_IDLE_SECS", Kind::Int).default_value("900"),
    Key::new("run_pod.wait_secs", "RUN_POD_WAIT_SECS", Kind::Int).default_value("600"),
    Key::new(
        "run_pod.repository_images",
        "RUN_POD_REPOSITORY_IMAGES",
        Kind::List,
    ),
    Key::new(
        "run_pod.workspace_image",
        "RUN_POD_WORKSPACE_IMAGE",
        Kind::String,
    ),
    Key::new("run_pod.cpu_guard.enabled", "RUN_POD_CPU_GUARD", Kind::Bool).default_value("false"),
    Key::new(
        "run_pod.cpu_guard.action",
        "RUN_POD_CPU_GUARD_ACTION",
        Kind::String,
    )
    .default_value("stop"),
    Key::new(
        "run_pod.cpu_guard.source",
        "RUN_POD_CPU_GUARD_SOURCE",
        Kind::String,
    )
    .default_value("metrics-api"),
    Key::new(
        "run_pod.cpu_guard.sample_secs",
        "RUN_POD_CPU_GUARD_SAMPLE_SECS",
        Kind::Int,
    )
    .default_value("30"),
    Key::new(
        "run_pod.cpu_guard.high_fraction",
        "RUN_POD_CPU_GUARD_HIGH_FRACTION",
        Kind::Float,
    )
    .default_value("0.8"),
    Key::new(
        "run_pod.cpu_guard.quiet_secs",
        "RUN_POD_CPU_GUARD_QUIET_SECS",
        Kind::Int,
    )
    .default_value("300"),
    Key::new(
        "run_pod.cpu_guard.sustained_secs",
        "RUN_POD_CPU_GUARD_SUSTAINED_SECS",
        Kind::Int,
    )
    .default_value("600"),
    Key::new(
        "run_pod.cpu_guard.warmup_secs",
        "RUN_POD_CPU_GUARD_WARMUP_SECS",
        Kind::Int,
    )
    .default_value("120"),
    Key::new(
        "run_pod.cpu_guard.warn_secs",
        "RUN_POD_CPU_GUARD_WARN_SECS",
        Kind::Int,
    )
    .default_value("0"),
];

/// Where the committed JSON Schema of this binary's file is published (its `$id`; the first line of a file
/// that `config print --emit-file` writes names it).
pub const SCHEMA_URL: &str = "https://raw.githubusercontent.com/vymalo/another-adam-rs/main/docs/reference/adam-coder.config.schema.json";

/// The table of `adam-coder`: [`adam_service::KEYS`] and the coder's own rows, one row for each
/// variable [`Config`] reads (the removed ones apart, [`ENV_ONLY`]).
pub fn keys() -> &'static [Key] {
    static TABLE: Lazy<Vec<Key>> = Lazy::new(|| [adam_service::KEYS, CODER_KEYS].concat());
    &TABLE
}

/// The binary's configuration.
#[derive(Clone)]
pub struct Config {
    /// What every agent binary reads: the role, the database, how the process is reached.
    pub service: ServiceConfig,
    /// `ADAM_AGENT_DIR`: the folder the agent's files are read from, an existing directory.
    /// `None`: the copy embedded in the binary. Every role reads it.
    pub agent_dir: Option<PathBuf>,
    /// `MAX_ACCESS_TIER`: the highest access tier a message may name. Every role reads it: the
    /// control plane declares the tiers up to it on the card and refuses a higher one, and the
    /// workers' tools check it again.
    pub max_access_tier: AccessTier,
    /// What stepping a run needs: the model, GitHub, the workspaces and the checks. `Some` exactly
    /// when [`Role::runs_workers`](adam_host::Role::runs_workers); a control plane holds none of it.
    pub worker: Option<WorkerConfig>,
    /// The removed variables (`OPENCODE_*`, `DEVCONTAINER_*`, `CONTAINER_HOST`) that are set, by
    /// name and never by value: ignored, and logged once at startup.
    pub ignored: Vec<&'static str>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("service", &self.service)
            .field("agent_dir", &self.agent_dir)
            .field("max_access_tier", &self.max_access_tier)
            .field("worker", &self.worker)
            .field("ignored", &self.ignored)
            .finish()
    }
}

/// The configuration of the roles that run workers (`all`, `worker`): everything a step of the
/// coder uses.
#[derive(Clone)]
pub struct WorkerConfig {
    /// `MODEL_BASE_URL`, `MODEL_API_KEY` and `MODEL`.
    pub model: ModelConfig,
    /// How the coder authenticates to GitHub: `GITHUB_TOKEN`, or the `GITHUB_APP_*` variables.
    pub github: GitHubAuth,
    /// `ALLOWED_REPO_HOSTS`, lowercased.
    pub allowed_repo_hosts: Vec<String>,
    /// `CREATE_REPO_OWNERS`, lowercased: the owners `create_repository` may create repositories for
    /// (a list restricts to these; empty, a GitHub App's accounts, and nothing for a token).
    pub create_repo_owners: Vec<String>,
    /// `ALLOW_LOCAL_REPOS`.
    pub allow_local_repos: bool,
    /// `GITHUB_API_URL`.
    pub github_api_url: Url,
    /// `GITHUB_MCP_URL`: where the GitHub MCP server is, which the `github` server of the agent
    /// folder's `mcp.json` has to be at (only the origin counts). The coder binds the credentials
    /// of each call to it ([`GitHubReadBearer`](crate::GitHubReadBearer)).
    pub github_mcp_url: Url,
    /// `WORKSPACE_ROOT`. Use [`WorkerConfig::placed_root`] for the folder the worker works in.
    pub workspace_root: PathBuf,
    /// `GIT_SANDBOX_SOCKET`: the git sandbox the commands that carry no credential run in, if the
    /// deployment has one.
    pub git_sandbox_socket: Option<PathBuf>,
    /// `WORKSPACE_PLACEMENT`. Never [`Placement::A2aOnly`]: the parser refuses it.
    pub placement: Placement,
    /// `WORKER_ID`. `Some` whenever [`Placement::pins_runs`].
    pub worker_id: Option<String>,
    /// `WORKERS`.
    pub workers: usize,
    /// `MAX_PARALLEL_TOOL_CALLS`: the most tool calls of one model turn that run at once.
    pub max_parallel_tool_calls: usize,
    /// The process's ceiling (ADR 0065): `WORKERS`, `MAX_TOOL_CALLS_IN_FLIGHT`, `MAX_MODEL_CALLS`
    /// and `MODEL_TOKENS_PER_MINUTE`, as `adam-service` read them.
    pub budget: adam_budget::Budget,
    /// `MAX_CHECK_CYCLES`.
    pub max_check_cycles: u32,
    /// `SCRATCH_CHECK_CYCLES`.
    pub scratch_check_cycles: u32,
    /// `WORKSPACE_SWEEP_SECS`: how often the janitor sweeps the workspaces of finished runs;
    /// `None` (the variable is `0`) turns it off.
    pub workspace_sweep: Option<Duration>,
    /// `SCRATCH_IDLE_DAYS`: the idle time of a conversation, how long after its last task the
    /// janitor removes its images; `None` (the variable is `0`) means as soon as it has no open run.
    /// A scratch project itself is never removed (ADR 0065 decision 7).
    pub scratch_idle: Option<Duration>,
    /// `MIRROR_IDLE_TTL`: how long a mirror may go unused before the janitor removes it; `None`
    /// (the variable is `0`, the default) never removes one.
    pub mirror_idle: Option<Duration>,
    /// `CHECK_TIMEOUT_SECS`.
    pub check_timeout: Duration,
    /// `BACKGROUND_COMMANDS_MAX`.
    pub background_commands_max: usize,
    /// `BACKGROUND_COMMAND_MAX_SECS`.
    pub background_command_max: Duration,
    /// `BACKGROUND_SWEEP_SECS`.
    pub background_sweep: Duration,
    /// `CHECK_OUTPUT_TAIL_BYTES`.
    pub check_output_tail: usize,
    /// `LANGUAGE_SERVERS`: whether `file_diagnostics`, `find_definition` and `find_references` are
    /// offered (`on`, the default, or `off`).
    pub language_servers: bool,
    /// `LANGUAGE_SERVER_IDLE_SECS`: how long a language server that no call uses is kept.
    pub language_server_idle: Duration,
    /// `LANGUAGE_SERVERS_MAX`: the most language servers this worker holds at once.
    pub language_servers_max: usize,
    /// `GIT_AUTHOR_NAME`.
    pub git_author_name: String,
    /// `GIT_AUTHOR_EMAIL`.
    pub git_author_email: String,
    /// Either of `GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL` was set: the author is the deployment's
    /// choice, and a GitHub App's bot does not replace it.
    pub git_author_is_set: bool,
    /// `PR_DRAFT`.
    pub pr_draft: bool,
    /// `MCP_ALLOW_*`: what the MCP servers of the agent folder's `mcp.json` may be.
    pub mcp: McpSettings,
    /// `ADAM_EXTRA_MCP_FILE`: a file of MCP servers (the shape of `mcp.json`) added to the agent's
    /// own before they connect, an existing file. `None`: only the agent's own servers.
    pub extra_mcp_file: Option<PathBuf>,
    /// `ADAM_REFERENCES_FILE`: a file of references (repositories read and never written) added to
    /// the agent's own, an existing file. `None`: only the agent's own.
    pub references_file: Option<PathBuf>,
    /// `MEMORY_URL`: the deployment's L2 memory store, named by the scheme its adapter takes
    /// ([`adam_service::parse_memory_url`]). The coder builds the adapter at startup and serves a
    /// prepared repository's approved lessons after its `AGENTS.md` (ADR 0081 decisions 4 and 11).
    /// `None`: no L2, and the result is as it always was (decision 11).
    pub memory: Option<adam_service::MemoryStore>,
    /// `SI_MEMORY`: the deployment's ceiling on the self-improvement memory, `on` by default (ADR
    /// 0081 decision 11). It only narrows the folder's `si_memory:` key, never widens it; anything
    /// but `on` or `off` is a problem (exit 78, decision 12).
    pub si_memory: adam::SiMemoryCeiling,
    /// `SI_MEMORY_DIR`: the folder L1 keeps its problems in (ADR 0081 decision 2, one folder per
    /// process), an existing directory. `None` when unset: `serve` then uses the default, a `memory`
    /// folder of the state directory ([`adam_service::default_si_memory_dir`]).
    pub si_memory_dir: Option<PathBuf>,
    /// `MEMORY_PROMOTION*`: the promotion pass between L1 and L2 (ADR 0096). `None` is `off`, the
    /// default. `Some` has passed the checks of [`adam_schedule::parse_promotion`] (an L2, an L1
    /// folder, and for `a2a` a URL and a token); [`serve`](crate::serve) builds the pass from it
    /// (`adam_memory_a2a::build_pass`) and schedules it.
    pub promotion: Option<adam_schedule::PromotionSettings>,
    /// `MEMORY_PROMOTION_REVIEWER_*`: the model of its own that the built-in pass's reviewer asks
    /// (ADR 0096), all or nothing; `None` is the deployment's model (`model`). Read only when
    /// `promotion` is `builtin`; beside `a2a` it is a problem.
    pub promotion_reviewer: Option<ModelConfig>,
    /// `RUN_ENVIRONMENT` and `RUN_POD_*`: this container, or a pod of its own for each run.
    pub run_environment: RunEnvironment,
    /// `ALLOW_COMMANDS_NEXT_TO_SECRETS`: the deployment accepts that a command can read a secret
    /// that is a file of this container (see [`WorkerConfig::commands_can_read_the_app_key`]).
    /// Without it such a configuration is refused when it is read.
    pub allow_commands_next_to_secrets: bool,
}

/// Where the commands of a run run (`RUN_ENVIRONMENT`). A closed enum on purpose: a new place must
/// fail to compile wherever the environment is composed.
#[derive(Debug, Clone)]
pub enum RunEnvironment {
    /// In this container: on a desktop, the person's own work sandbox.
    Local,
    /// In a pod of the run's own (ADR 0019).
    Kubernetes(Box<RunPodsConfig>),
}

impl RunEnvironment {
    /// The longest the environment of a run can take to be made ready: nothing in the coder's own
    /// container, `RUN_POD_WAIT_SECS` and `RUN_POD_READY_TIMEOUT_SECS` for run pods. The time limit
    /// of a tool that makes the environment ready is this and the work it does after.
    ///
    /// A deployment that allows a repository image adds the time the repository's lifecycle commands
    /// may take ([`LIFECYCLE_TIMEOUT`](adam_workspace::devcontainer::LIFECYCLE_TIMEOUT)): a tool that
    /// finds the run's pod made again runs them before its own work.
    pub fn start_bound(&self) -> Duration {
        match self {
            Self::Local => Duration::ZERO,
            Self::Kubernetes(pods) if pods.repository_images.is_empty() => {
                pods.wait + pods.ready_timeout
            }
            Self::Kubernetes(pods) => {
                pods.wait + pods.ready_timeout + adam_workspace::devcontainer::LIFECYCLE_TIMEOUT
            }
        }
    }
}

/// The run pod variables of a worker: see the table at the top of this module.
#[derive(Debug, Clone)]
pub struct RunPodsConfig {
    /// `RUN_POD_TEMPLATE_FILE`: an existing file.
    pub template_file: PathBuf,
    /// `RUN_POD_NAMESPACE`, or the namespace of the ServiceAccount.
    pub namespace: String,
    /// `RUN_POD_INSTANCE`: a label value.
    pub instance: String,
    /// `RUN_POD_CONTAINER`.
    pub container: String,
    /// `RUN_POD_EXEC_BINARY`.
    pub exec_binary: PathBuf,
    /// `RUN_POD_READY_TIMEOUT_SECS`.
    pub ready_timeout: Duration,
    /// `RUN_POD_IDLE_SECS`; `None` when it is `0`.
    pub idle: Option<Duration>,
    /// `RUN_POD_WAIT_SECS`.
    pub wait: Duration,
    /// `RUN_POD_REPOSITORY_IMAGES`: the image prefixes a repository may name (ADR 0052); empty
    /// allows none, and then `use_repository_environment` is never offered.
    pub repository_images: Vec<String>,
    /// `RUN_POD_WORKSPACE_IMAGE`: the `workspace` image pinned by digest (ADR 0052 slice 7b);
    /// `None` when unset, and then a repository that opted in is refused naming the variable.
    pub workspace_image: Option<String>,
    /// `RUN_POD_CPU_GUARD*`: the CPU guard (mining detection, draft); `None` when it is off,
    /// which is the default.
    pub cpu_guard: Option<adam_env_kubernetes::GuardSettings>,
}

/// Where a pod finds the namespace it runs in.
const NAMESPACE_FILE: &str = "/var/run/secrets/kubernetes.io/serviceaccount/namespace";

impl RunPodsConfig {
    /// The settings of [`adam_env_kubernetes::KubeEnvironment`] for the worker `worker`.
    pub fn settings(&self, worker: &str) -> adam_env_kubernetes::Settings {
        let mut settings = adam_env_kubernetes::Settings::new(
            self.namespace.clone(),
            self.instance.clone(),
            worker,
        );
        settings.container.clone_from(&self.container);
        settings.exec_client.clone_from(&self.exec_binary);
        settings.ready_timeout = self.ready_timeout;
        settings.idle = self.idle;
        settings
            .repository_images
            .clone_from(&self.repository_images);
        settings.workspace_image.clone_from(&self.workspace_image);
        settings.cpu_guard = self.cpu_guard;
        settings
    }

    /// `RUN_POD_CPU_GUARD*`. Read only when the guard is on: a deployment that leaves it off is
    /// not held to the numbers. An out-of-bounds number, an unknown action or source, and `stop`
    /// with `quietSecs` larger than `sustainedSecs` are problems (exit 78).
    fn parse_cpu_guard(
        get: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<adam_env_kubernetes::GuardSettings> {
        use adam_env_kubernetes::{GuardAction, GuardSettings, Thresholds};
        let on = parse_flag(get, "RUN_POD_CPU_GUARD", problems);
        // Read every variable, on or off (the table and the parsers are held to each other); only
        // an enabled guard is held to the numbers.
        for name in [
            "RUN_POD_CPU_GUARD_ACTION",
            "RUN_POD_CPU_GUARD_SOURCE",
            "RUN_POD_CPU_GUARD_SAMPLE_SECS",
            "RUN_POD_CPU_GUARD_HIGH_FRACTION",
            "RUN_POD_CPU_GUARD_QUIET_SECS",
            "RUN_POD_CPU_GUARD_SUSTAINED_SECS",
            "RUN_POD_CPU_GUARD_WARMUP_SECS",
            "RUN_POD_CPU_GUARD_WARN_SECS",
        ] {
            let _ = get(name);
        }
        if !on {
            return None;
        }
        let action = match get("RUN_POD_CPU_GUARD_ACTION")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("stop") => GuardAction::Stop,
            Some("flag") => GuardAction::Flag,
            Some(other) => {
                problems.push(format!(
                    "RUN_POD_CPU_GUARD_ACTION must be flag or stop, got {other:?}"
                ));
                GuardAction::Stop
            }
        };
        match get("RUN_POD_CPU_GUARD_SOURCE")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("metrics-api") => {}
            Some(other) => problems.push(format!(
                "RUN_POD_CPU_GUARD_SOURCE must be metrics-api (the only source built), got {other:?}"
            )),
        }
        let secs = |name: &str, default: u64, problems: &mut Vec<String>| {
            Duration::from_secs(parse_or(get, name, default, problems))
        };
        let defaults = Thresholds::default();
        let warn = secs("RUN_POD_CPU_GUARD_WARN_SECS", 0, problems);
        let thresholds = Thresholds {
            sample: secs(
                "RUN_POD_CPU_GUARD_SAMPLE_SECS",
                defaults.sample.as_secs(),
                problems,
            ),
            high_fraction: parse_or(
                get,
                "RUN_POD_CPU_GUARD_HIGH_FRACTION",
                defaults.high_fraction,
                problems,
            ),
            quiet: secs(
                "RUN_POD_CPU_GUARD_QUIET_SECS",
                defaults.quiet.as_secs(),
                problems,
            ),
            sustained: secs(
                "RUN_POD_CPU_GUARD_SUSTAINED_SECS",
                defaults.sustained.as_secs(),
                problems,
            ),
            warmup: secs(
                "RUN_POD_CPU_GUARD_WARMUP_SECS",
                defaults.warmup.as_secs(),
                problems,
            ),
            warn: (!warn.is_zero()).then_some(warn),
        };
        if let Err(why) = thresholds.check() {
            problems.push(format!("RUN_POD_CPU_GUARD_*: {why}"));
        } else if action == GuardAction::Stop && thresholds.quiet > thresholds.sustained {
            problems.push(
                "RUN_POD_CPU_GUARD_*: with the stop action quietSecs must not be larger than sustainedSecs"
                    .to_owned(),
            );
        }
        Some(GuardSettings { thresholds, action })
    }

    fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Option<Self> {
        let before = problems.len();
        let template_file = match get("RUN_POD_TEMPLATE_FILE").map(|v| v.trim().to_owned()) {
            None => {
                problems.push(
                    "RUN_POD_TEMPLATE_FILE is required with RUN_ENVIRONMENT=kubernetes: the Pod every run pod is made from"
                        .into(),
                );
                None
            }
            Some(path) if !std::path::Path::new(&path).is_file() => {
                problems.push(format!(
                    "RUN_POD_TEMPLATE_FILE {path:?} is not an existing file"
                ));
                None
            }
            Some(path) => Some(PathBuf::from(path)),
        };
        let namespace = get("RUN_POD_NAMESPACE")
            .map(|v| v.trim().to_owned())
            .or_else(|| {
                std::fs::read_to_string(NAMESPACE_FILE)
                    .ok()
                    .map(|v| v.trim().to_owned())
            })
            .filter(|v| !v.is_empty());
        if namespace.is_none() {
            problems.push(
                "RUN_POD_NAMESPACE is required with RUN_ENVIRONMENT=kubernetes outside a pod: the namespace the run pods are made in"
                    .into(),
            );
        }
        let instance = get("RUN_POD_INSTANCE")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        match instance.as_deref() {
            None => problems.push(
                "RUN_POD_INSTANCE is required with RUN_ENVIRONMENT=kubernetes: the release's app.kubernetes.io/instance label, which finds this deployment's pods"
                    .into(),
            ),
            Some(value) if !adam_env_kubernetes::is_label_value(value) => problems.push(format!(
                "RUN_POD_INSTANCE {value:?} is not a label value (letters, digits, `-`, `_` and `.`, up to 63, starting and ending with a letter or a digit)"
            )),
            Some(_) => {}
        }
        let container = get("RUN_POD_CONTAINER")
            .map(|v| v.trim().to_owned())
            .unwrap_or_else(|| adam_env_kubernetes::DEFAULT_CONTAINER.to_owned());
        if container.is_empty() || container.chars().any(char::is_whitespace) {
            problems.push(format!(
                "RUN_POD_CONTAINER {container:?} is not a container name"
            ));
        }
        let ready = parse_or(get, "RUN_POD_READY_TIMEOUT_SECS", 300u64, problems).max(1);
        let idle = parse_or(get, "RUN_POD_IDLE_SECS", 900u64, problems);
        let wait = parse_or(get, "RUN_POD_WAIT_SECS", 600u64, problems);
        let repository_images = get("RUN_POD_REPOSITORY_IMAGES")
            .map(|raw| parse_repository_images(&raw, problems))
            .unwrap_or_default();
        let workspace_image = get("RUN_POD_WORKSPACE_IMAGE")
            .map(|raw| raw.trim().to_owned())
            .filter(|raw| !raw.is_empty());
        if let Some(image) = &workspace_image
            && let Err(why) = adam_workspace::devcontainer::check_pinned_image(image)
        {
            problems.push(format!("RUN_POD_WORKSPACE_IMAGE {image:?} {why}"));
        }
        let cpu_guard = Self::parse_cpu_guard(get, problems);
        if problems.len() > before {
            return None;
        }
        Some(Self {
            template_file: template_file?,
            namespace: namespace?,
            instance: instance?,
            container,
            exec_binary: PathBuf::from(
                get("RUN_POD_EXEC_BINARY").unwrap_or_else(|| "adam-kube-exec".to_owned()),
            ),
            ready_timeout: Duration::from_secs(ready),
            idle: (idle > 0).then(|| Duration::from_secs(idle)),
            wait: Duration::from_secs(wait),
            repository_images,
            workspace_image,
            cpu_guard,
        })
    }
}

/// `RUN_POD_REPOSITORY_IMAGES`: the prefixes a repository's image may start with. Each must end
/// with `/` (a registry path) or `:` (a tag), so that a bare host cannot admit a look-alike
/// (`ghcr.io` admitting `ghcr.io.evil.com`); no `*` and no `${...}` variable.
fn parse_repository_images(raw: &str, problems: &mut Vec<String>) -> Vec<String> {
    let mut prefixes: Vec<String> = Vec::new();
    for entry in raw
        .split([',', ' ', '\t', '\r', '\n'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let well_formed = !entry.contains(['*', '$'])
            && !entry.contains(char::is_whitespace)
            && (entry.ends_with('/') || entry.ends_with(':'));
        if !well_formed {
            problems.push(format!(
                "RUN_POD_REPOSITORY_IMAGES entry {entry:?} is not an image prefix: end it with `/` \
                 (a registry path) or `:` (a tag), and name no `*` or `${{...}}` variable; a bare \
                 host or repository name would admit a look-alike (ghcr.io would admit \
                 ghcr.io.evil.com)"
            ));
        } else if !prefixes.contains(&entry.to_owned()) {
            prefixes.push(entry.to_owned());
        }
    }
    prefixes
}

impl RunEnvironment {
    fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        match get("RUN_ENVIRONMENT")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("local") => Self::Local,
            Some("kubernetes") => RunPodsConfig::parse(get, problems)
                .map_or(Self::Local, |pods| Self::Kubernetes(Box::new(pods))),
            Some(other) => {
                problems.push(format!(
                    "RUN_ENVIRONMENT must be local or kubernetes, got {other:?}"
                ));
                Self::Local
            }
        }
    }
}

/// How the coder authenticates to GitHub, chosen per installation: **exactly one** of a personal
/// access token and a GitHub App.
#[derive(Clone)]
pub enum GitHubAuth {
    /// `GITHUB_TOKEN`: one token for every repository, for as long as it is valid.
    Token(SecretString),
    /// `GITHUB_APP_ID`, a private key, and `GITHUB_APP_INSTALLATION_ID` or `GITHUB_APP_OWNERS`:
    /// installation access tokens, minted as they are needed and good for an hour.
    App(GitHubAppConfig),
}

/// Which installation of the App the coder uses: one that is named, or the one of each owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppInstallations {
    /// `GITHUB_APP_INSTALLATION_ID`: this installation serves every repository, with no lookup
    /// (ADR 0009).
    Pinned(u64),
    /// `GITHUB_APP_OWNERS`: the installation of a repository's owner is found with the App's JWT,
    /// for the accounts this allows and no others
    /// (ADR 0017,
    /// D1 and D2).
    Owners(AppOwners),
}

/// The GitHub App of [`GitHubAuth::App`].
#[derive(Clone)]
pub struct GitHubAppConfig {
    /// `GITHUB_APP_ID`: the App's application ID, or its client ID (the JWT's `iss`).
    pub app_id: String,
    /// `GITHUB_APP_INSTALLATION_ID` (a pin) or `GITHUB_APP_OWNERS`: exactly one.
    pub installations: AppInstallations,
    /// The private key, parsed at startup (`GITHUB_APP_PRIVATE_KEY_PATH` or `GITHUB_APP_PRIVATE_KEY`).
    pub key: AppKey,
    /// The PEM the key was read from, kept so that the redactor can register it.
    pub pem: SecretString,
    /// The key came from a file (`GITHUB_APP_PRIVATE_KEY_PATH`), which a command that runs as the
    /// user that holds it can read. A key given inline (`GITHUB_APP_PRIVATE_KEY`) is hidden from
    /// the commands of a run (`ExecSpec.hide`).
    pub key_file: bool,
}

impl GitHubAuth {
    /// The secrets of this way of authenticating that are known at startup, for the redactor: the
    /// token, or the App's PEM and the base64 body of it (what a log line that flattened it would
    /// carry). The installation tokens an App mints are only known when they are minted.
    pub fn secrets(&self) -> Vec<String> {
        match self {
            Self::Token(token) => vec![token.expose_secret().to_owned()],
            Self::App(app) => {
                let pem = app.pem.expose_secret();
                let body: String = pem
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with("-----"))
                    .collect();
                vec![pem.trim().to_owned(), body]
            }
        }
    }

    /// Whether the credentials name the accounts they act for: a GitHub App pinned to one
    /// installation, or limited to listed owners. `GITHUB_APP_OWNERS=*` does not (every account the
    /// App is installed on, which anyone may add), and a token has no such list.
    pub fn names_its_accounts(&self) -> bool {
        matches!(
            self,
            Self::App(GitHubAppConfig {
                installations: AppInstallations::Pinned(_)
                    | AppInstallations::Owners(AppOwners::Only(_)),
                ..
            })
        )
    }

    /// Whether the installation is found by the owner of each repository (a GitHub App with
    /// `GITHUB_APP_OWNERS`, no pin): a call to the GitHub MCP server then has to name its account, and
    /// `get_me` (an App is not a user) is refused.
    pub fn finds_installations(&self) -> bool {
        matches!(
            self,
            Self::App(GitHubAppConfig {
                installations: AppInstallations::Owners(_),
                ..
            })
        )
    }

    /// What to tell a model (and a person) to check when GitHub rejects the credentials: the
    /// variables of this way of authenticating.
    pub fn check_hint(&self) -> &'static str {
        match self {
            Self::Token(_) => {
                "GITHUB_TOKEN is valid and may push and open pull requests for the repository"
            }
            Self::App(GitHubAppConfig {
                installations: AppInstallations::Pinned(_),
                ..
            }) => {
                "the GitHub App's credentials (GITHUB_APP_ID, GITHUB_APP_INSTALLATION_ID and the \
                 private key) are valid and that the App is installed on the repository with write \
                 access to its contents and pull requests"
            }
            Self::App(GitHubAppConfig {
                installations: AppInstallations::Owners(AppOwners::Any),
                ..
            }) => {
                "the GitHub App's credentials (GITHUB_APP_ID and the private key) are valid and that \
                 the App is installed on the repository's owner with write access to the \
                 repository's contents and pull requests"
            }
            Self::App(GitHubAppConfig {
                installations: AppInstallations::Owners(AppOwners::Only(_)),
                ..
            }) => {
                "the GitHub App's credentials (GITHUB_APP_ID and the private key) are valid, that \
                 GITHUB_APP_OWNERS lists the repository's owner, and that the App is installed on \
                 that account with write access to the repository's contents and pull requests"
            }
        }
    }

    /// Read the variables: `GITHUB_TOKEN` for a personal access token, or the three `GITHUB_APP_*`
    /// for an App. One of the two, never both and never a part of the App's. Every problem is added
    /// to `problems` and names its variable, never a value; `None` only after one was.
    fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Option<Self> {
        let token = get("GITHUB_TOKEN");
        let app_id = get("GITHUB_APP_ID");
        let installation = get("GITHUB_APP_INSTALLATION_ID");
        let owners = get("GITHUB_APP_OWNERS");
        let key_path = get("GITHUB_APP_PRIVATE_KEY_PATH");
        let key_inline = get("GITHUB_APP_PRIVATE_KEY");
        let app_core = app_id.is_some()
            || installation.is_some()
            || key_path.is_some()
            || key_inline.is_some();
        let any_app = app_core || owners.is_some();
        match (token, any_app) {
            (Some(token), false) => Some(Self::Token(SecretString::from(token))),
            (None, false) => {
                problems.push(
                    "GITHUB_TOKEN is required (a personal access token), or GITHUB_APP_ID, \
                     GITHUB_APP_INSTALLATION_ID (or GITHUB_APP_OWNERS) and \
                     GITHUB_APP_PRIVATE_KEY_PATH (a GitHub App)"
                        .into(),
                );
                None
            }
            (Some(_), true) if !app_core => {
                problems.push(
                    "GITHUB_APP_OWNERS is for a GitHub App, and GITHUB_TOKEN selects a personal \
                     access token: a token has no installations to choose between (unset \
                     GITHUB_APP_OWNERS, or leave GITHUB_TOKEN unset or empty for an App)"
                        .into(),
                );
                None
            }
            (Some(_), true) => {
                problems.push(
                    "GITHUB_TOKEN and the GITHUB_APP_* variables are both set: configure one way, \
                     a personal access token or a GitHub App (leave GITHUB_TOKEN unset or empty \
                     for an App)"
                        .into(),
                );
                None
            }
            (None, true) => {
                Self::parse_app(app_id, installation, owners, key_path, key_inline, problems)
            }
        }
    }

    fn parse_app(
        app_id: Option<String>,
        installation: Option<String>,
        owners: Option<String>,
        key_path: Option<String>,
        key_inline: Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let before = problems.len();
        let app_id = app_id.map(|id| id.trim().to_owned());
        if app_id.is_none() {
            problems.push("GITHUB_APP_ID is required for a GitHub App".into());
        }
        // Exactly one of a pin and the accounts: a pin serves every repository from one installation,
        // the accounts are the whole point of finding an installation for each. Both would leave it
        // open which one wins.
        let installations = match (installation.as_deref().map(str::trim), owners.as_deref()) {
            (None, None) => {
                problems.push(
                    "GITHUB_APP_INSTALLATION_ID (one installation) or GITHUB_APP_OWNERS (the \
                     accounts the App may act for, the installation of each found for it) is \
                     required for a GitHub App"
                        .into(),
                );
                None
            }
            (Some(_), Some(_)) => {
                problems.push(
                    "GITHUB_APP_INSTALLATION_ID and GITHUB_APP_OWNERS are both set: pin one \
                     installation, or list the accounts the App may act for and let it find their \
                     installations, not both"
                        .into(),
                );
                None
            }
            (Some(raw), None) => match raw.parse::<u64>() {
                Ok(id) if id > 0 => Some(AppInstallations::Pinned(id)),
                _ => {
                    problems.push("GITHUB_APP_INSTALLATION_ID must be a positive integer".into());
                    None
                }
            },
            (None, Some(raw)) => parse_owners(raw, problems).map(AppInstallations::Owners),
        };
        // Exactly one source of the key. The file is what a deployment mounts; the variable holds
        // the PEM itself, often with its newlines written as `\n` by a secret store or an env file.
        let (var, pem) = match (key_path, key_inline) {
            (Some(_), Some(_)) => {
                problems.push(
                    "GITHUB_APP_PRIVATE_KEY_PATH and GITHUB_APP_PRIVATE_KEY are both set: use one"
                        .into(),
                );
                return None;
            }
            (None, None) => {
                problems.push(
                    "GITHUB_APP_PRIVATE_KEY_PATH (a file) or GITHUB_APP_PRIVATE_KEY (the PEM) is \
                     required for a GitHub App"
                        .into(),
                );
                return None;
            }
            (Some(path), None) => match std::fs::read_to_string(path.trim()) {
                Ok(pem) => ("GITHUB_APP_PRIVATE_KEY_PATH", pem),
                Err(e) => {
                    problems.push(format!(
                        "GITHUB_APP_PRIVATE_KEY_PATH {:?} cannot be read as text ({})",
                        path.trim(),
                        e.kind()
                    ));
                    return None;
                }
            },
            (None, Some(inline)) => ("GITHUB_APP_PRIVATE_KEY", inline.replace("\\n", "\n")),
        };
        let key = match AppKey::from_pem(&pem) {
            Ok(key) => Some(key),
            Err(WorkspaceError::Invalid(why) | WorkspaceError::Auth(why)) => {
                problems.push(format!("{var}: {why}"));
                None
            }
            Err(e) => {
                problems.push(format!("{var}: {e}"));
                None
            }
        };
        if problems.len() > before {
            return None;
        }
        Some(Self::App(GitHubAppConfig {
            app_id: app_id?,
            installations: installations?,
            key: key?,
            pem: SecretString::from(pem),
            key_file: var == "GITHUB_APP_PRIVATE_KEY_PATH",
        }))
    }
}

impl std::fmt::Debug for GitHubAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Token(_) => f.write_str("GitHubAuth::Token(<redacted>)"),
            Self::App(app) => f
                .debug_struct("GitHubAuth::App")
                .field("app_id", &app.app_id)
                .field("installations", &app.installations)
                .finish_non_exhaustive(),
        }
    }
}

impl std::fmt::Debug for WorkerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerConfig")
            .field("model", &self.model)
            .field("github", &self.github)
            .field("allowed_repo_hosts", &self.allowed_repo_hosts)
            .field("create_repo_owners", &self.create_repo_owners)
            .field("allow_local_repos", &self.allow_local_repos)
            // Addresses are shown by scheme and host only, like the gateway's and the database's.
            .field(
                "github_api_url",
                &endpoint_for_logs(self.github_api_url.as_str()),
            )
            .field(
                "github_mcp_url",
                &endpoint_for_logs(self.github_mcp_url.as_str()),
            )
            .field("workspace_root", &self.workspace_root)
            .field("git_sandbox_socket", &self.git_sandbox_socket)
            .field("placement", &self.placement)
            .field("worker_id", &self.worker_id)
            .field("workers", &self.workers)
            .field("max_check_cycles", &self.max_check_cycles)
            .field("scratch_check_cycles", &self.scratch_check_cycles)
            .field("workspace_sweep", &self.workspace_sweep)
            .field("scratch_idle", &self.scratch_idle)
            .field("mirror_idle", &self.mirror_idle)
            .field("check_timeout", &self.check_timeout)
            .field("background_commands_max", &self.background_commands_max)
            .field("background_command_max", &self.background_command_max)
            .field("background_sweep", &self.background_sweep)
            .field("check_output_tail", &self.check_output_tail)
            .field("language_servers", &self.language_servers)
            .field("language_server_idle", &self.language_server_idle)
            .field("language_servers_max", &self.language_servers_max)
            .field("max_parallel_tool_calls", &self.max_parallel_tool_calls)
            .field("pr_draft", &self.pr_draft)
            .field("mcp", &self.mcp)
            .field("extra_mcp_file", &self.extra_mcp_file)
            .field("references_file", &self.references_file)
            // `MemoryStore`'s `Debug` prints the scheme's variant and never the URL.
            .field("memory", &self.memory)
            .field("si_memory", &self.si_memory)
            .field("si_memory_dir", &self.si_memory_dir)
            // Its `Debug` prints the mode and never the URL, the token or the label key.
            .field("promotion", &self.promotion)
            .field("promotion_reviewer", &self.promotion_reviewer)
            .field("run_environment", &self.run_environment)
            .field(
                "allow_commands_next_to_secrets",
                &self.allow_commands_next_to_secrets,
            )
            .finish_non_exhaustive()
    }
}

/// `ADAM_AGENT_DIR`, read through `get` (blank is unset): an existing directory, or `None` for the
/// copy embedded in the binary. Every role reads it, and so does `export`. A problem is added to
/// `problems` when it names no directory.
pub(crate) fn parse_agent_dir(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<PathBuf> {
    let raw = get(AGENT_DIR_ENV)?;
    let path = PathBuf::from(raw);
    if path.is_dir() {
        Some(path)
    } else {
        problems.push(format!(
            "{AGENT_DIR_ENV} {:?} is not a directory (name the folder that holds \
             `agent/`, or `agent/` itself; unset it to use the copy embedded in the binary)",
            path.display().to_string()
        ));
        None
    }
}

impl Config {
    /// Read the process environment.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Read the configuration in force: the file, the process environment over it and the
    /// defaults ([`keys`], ADR 0099). The removed variables and the deprecated aliases, which have
    /// no key, are read from the environment as before.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_settings(settings: &Settings) -> Result<Self, ConfigError> {
        Self::from_lookup(adam_service::settings::lookup(settings, ENV_ONLY))
    }

    /// Read variables through `lookup` (`None` = unset). Blank values count as
    /// unset, except `MODEL_API_KEY`, which may be empty.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut problems = Vec::new();
        let get = |name: &str| lookup(name).filter(|v| !v.trim().is_empty());

        // The role, the database, the front and the worker settings: the same for every binary.
        let service = ServiceConfig::parse(&lookup, &mut problems);

        let agent_dir = parse_agent_dir(&get, &mut problems);

        let max_access_tier = match get("MAX_ACCESS_TIER") {
            None => crate::tier::DEFAULT_MAX,
            Some(raw) => raw.trim().parse::<AccessTier>().unwrap_or_else(|_| {
                problems.push(format!(
                    "MAX_ACCESS_TIER {:?} is not an access tier (plan, edits, auto or bypass, in \
                     lower case)",
                    raw.trim()
                ));
                crate::tier::DEFAULT_MAX
            }),
        };

        // The workers' variables: a control plane neither needs nor validates them.
        let worker = match &service.worker {
            Some(settings) => WorkerConfig::parse(&lookup, &get, settings, &mut problems),
            None => None,
        };

        // ADR 0052, a hard cutover: a deployment that asked for the Podman path must not start and
        // silently run its commands in this container. Every other removed variable is ignored.
        if get(DEVCONTAINER_RUNTIME)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("podman"))
        {
            problems.push(
                "DEVCONTAINER_RUNTIME=podman is refused: the coder runs no container engine and no \
                 repository's devcontainer. ADR 0052 removes the Podman path with no switch and no \
                 dormant code; a run's commands run in this container (RUN_ENVIRONMENT=local) or in \
                 a run pod of its own (RUN_ENVIRONMENT=kubernetes), and a repository that brings its \
                 own environment publishes an image and names it (use_repository_environment). \
                 Remove DEVCONTAINER_RUNTIME and CONTAINER_HOST from the deployment"
                    .into(),
            );
        }

        let ignored = ENV_ONLY
            .iter()
            .copied()
            .filter(|name| get(name).is_some())
            .collect();

        ConfigError::check(problems)?;
        Ok(Self {
            service,
            agent_dir,
            max_access_tier,
            worker,
            ignored,
        })
    }
}

impl WorkerConfig {
    /// The policy of the MCP servers this worker connects: the deployment's `MCP_*` settings, and
    /// `CHECK_OUTPUT_TAIL_BYTES` as the bound of a result, so that an MCP result and a command's
    /// output are bounded alike (ADR 0090, decision 2).
    pub fn mcp_policy(&self) -> adam::mcp::McpPolicy {
        self.mcp.policy().result_bytes(self.check_output_tail)
    }

    /// Whether a command a run starts can read the GitHub App's private key: the credentials are an
    /// App whose key is a **file** and the commands run in this container (`RUN_ENVIRONMENT=local`),
    /// as the user that holds the file. Then any access tier, a `plan` too, can mint an installation
    /// token and do what the App may. A run pod has no such file, and a key given inline is hidden
    /// from the commands.
    ///
    /// Reading the configuration refuses this unless `ALLOW_COMMANDS_NEXT_TO_SECRETS` accepts it
    /// ([`WorkerConfig::allow_commands_next_to_secrets`]), so a worker that is running has either
    /// `false` here or the deployment's explicit consent.
    pub fn commands_can_read_the_app_key(&self) -> bool {
        matches!(&self.github, GitHubAuth::App(app) if app.key_file)
            && matches!(self.run_environment, RunEnvironment::Local)
    }

    /// The folder this worker keeps mirrors and worktrees in: `WORKSPACE_ROOT` itself, or with
    /// [`Placement::Affinity`] the folder `WORKSPACE_ROOT/<WORKER_ID>` it owns.
    pub fn placed_root(&self) -> PathBuf {
        match self.placement {
            Placement::Affinity => match &self.worker_id {
                Some(id) => self.workspace_root.join(id),
                // `Config` refuses this combination.
                None => self.workspace_root.clone(),
            },
            Placement::Shared | Placement::Isolated | Placement::A2aOnly => {
                self.workspace_root.clone()
            }
        }
    }

    /// Read the workers' variables, adding one line to `problems` per missing or malformed one.
    /// `settings` are `WORKERS` and `WORKER_ID`, which the service read (and checked) already.
    /// `None` only after a problem was recorded.
    fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        get: &impl Fn(&str) -> Option<String>,
        settings: &WorkerSettings,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let github = GitHubAuth::parse(get, problems);
        let model = ModelConfig::parse(lookup, problems);

        let workspace_root =
            PathBuf::from(get("WORKSPACE_ROOT").unwrap_or_else(|| "/work".to_owned()));
        let git_sandbox_socket = get("GIT_SANDBOX_SOCKET").and_then(|raw| {
            let socket = PathBuf::from(&raw);
            if socket.is_absolute() {
                Some(socket)
            } else {
                problems.push(format!(
                    "GIT_SANDBOX_SOCKET {raw:?} must be an absolute path (the socket of adam-git-sandbox)"
                ));
                None
            }
        });

        let placement = match Placement::from_optional(lookup("WORKSPACE_PLACEMENT").as_deref()) {
            Ok(Placement::A2aOnly) => {
                problems.push(
                    "WORKSPACE_PLACEMENT=a2a-only is not supported by adam-coder's worker roles: \
                     its tools need a workspace (use shared, affinity or isolated)"
                        .into(),
                );
                Placement::default()
            }
            Ok(placement) => placement,
            Err(e) => {
                problems.push(format!("WORKSPACE_PLACEMENT is invalid: {e}"));
                Placement::default()
            }
        };
        // A pinning placement needs an id that survives a restart (the format was checked with
        // the other service variables).
        if settings.worker_id.is_none() && placement.pins_runs() {
            problems.push(format!(
                "WORKER_ID is required when WORKSPACE_PLACEMENT is {placement}: a run stays on the \
                 worker that owns it, so the id must be stable across restarts (a StatefulSet pod name)"
            ));
        }

        let max_check_cycles = parse_or(get, "MAX_CHECK_CYCLES", 3u32, problems);
        if max_check_cycles == 0 {
            problems.push("MAX_CHECK_CYCLES must be at least 1".into());
        }
        let scratch_check_cycles = parse_or(get, "SCRATCH_CHECK_CYCLES", 5u32, problems);
        if scratch_check_cycles == 0 {
            problems.push("SCRATCH_CHECK_CYCLES must be at least 1".into());
        }
        // The janitor of the workspaces of finished runs: every five minutes, `0` is off.
        let workspace_sweep =
            Some(parse_or(get, "WORKSPACE_SWEEP_SECS", 300u64, problems)).filter(|secs| *secs > 0);
        // A scratch project lives for the thread: a week after the conversation's last task, by default.
        let scratch_idle = Some(parse_or(get, "SCRATCH_IDLE_DAYS", 7u64, problems))
            .filter(|days| *days > 0)
            .map(|days| Duration::from_secs(days.saturating_mul(86_400)));
        // Off by default: a mirror is a full clone and a person's first run makes it again slowly.
        let mirror_idle = Some(parse_or(get, "MIRROR_IDLE_TTL", 0u64, problems))
            .filter(|days| *days > 0)
            .map(|days| Duration::from_secs(days.saturating_mul(86_400)));
        let check_timeout =
            Duration::from_secs(parse_or(get, "CHECK_TIMEOUT_SECS", 900u64, problems).max(1));
        let check_output_tail =
            parse_or(get, "CHECK_OUTPUT_TAIL_BYTES", 16_384usize, problems).max(256);
        // Commands that keep running: bounded in number and in time, and a sweep that a cancel
        // depends on, so none of the three may be switched off with a `0`.
        let background_commands_max = in_range(
            parse_or(get, "BACKGROUND_COMMANDS_MAX", 4u64, problems),
            "BACKGROUND_COMMANDS_MAX",
            1,
            16,
            problems,
        );
        let background_command_max = in_range(
            parse_or(get, "BACKGROUND_COMMAND_MAX_SECS", 3600u64, problems),
            "BACKGROUND_COMMAND_MAX_SECS",
            60,
            86_400,
            problems,
        );
        let background_sweep = in_range(
            parse_or(get, "BACKGROUND_SWEEP_SECS", 15u64, problems),
            "BACKGROUND_SWEEP_SECS",
            1,
            3600,
            problems,
        );
        // The language server tools: `on` or `off`, and two limits that no `0` turns off.
        let language_servers = match get("LANGUAGE_SERVERS").as_deref().map(str::trim) {
            None | Some("on") => true,
            Some("off") => false,
            Some(other) => {
                problems.push(format!(
                    "LANGUAGE_SERVERS must be `on` or `off` (it is {other:?})"
                ));
                true
            }
        };
        let language_server_idle = in_range(
            parse_or(get, "LANGUAGE_SERVER_IDLE_SECS", 600u64, problems),
            "LANGUAGE_SERVER_IDLE_SECS",
            30,
            86_400,
            problems,
        );
        let language_servers_max = in_range(
            parse_or(get, "LANGUAGE_SERVERS_MAX", 4u64, problems),
            "LANGUAGE_SERVERS_MAX",
            1,
            32,
            problems,
        );
        let pr_draft = parse_flag(get, "PR_DRAFT", problems);
        let allow_local_repos = parse_flag(get, "ALLOW_LOCAL_REPOS", problems);
        let before_flag = problems.len();
        let allow_commands_next_to_secrets =
            parse_flag(get, "ALLOW_COMMANDS_NEXT_TO_SECRETS", problems);
        let flag_is_valid = problems.len() == before_flag;
        let mcp = McpSettings::parse(lookup, problems);
        let extra_mcp_file = adam_service::parse_file(get, adam::EXTRA_MCP_FILE_ENV, problems);
        let references_file =
            adam_service::parse_file(get, crate::tools::references::REFERENCES_FILE_ENV, problems);
        let allowed_repo_hosts = match get("ALLOWED_REPO_HOSTS") {
            None => vec![DEFAULT_REPO_HOST.to_owned()],
            Some(raw) => {
                let hosts: Vec<String> = raw
                    .split(',')
                    .map(|h| h.trim().to_ascii_lowercase())
                    .filter(|h| !h.is_empty())
                    .collect();
                if hosts.is_empty() {
                    problems.push("ALLOWED_REPO_HOSTS has no usable host".into());
                }
                for host in &hosts {
                    if !is_host_entry(host) {
                        problems.push(format!(
                            "ALLOWED_REPO_HOSTS entry {host:?} is not a host name (use `github.com` or `host:port`, no scheme or path)"
                        ));
                    }
                }
                hosts
            }
        };
        // The L2 and L1 the promotion pass moves between (ADR 0096): both are read here, so the pass
        // can check that the deployment named them.
        let memory = adam_service::parse_memory_url(get, problems);
        let si_memory_dir = adam_service::parse_dir(get, SI_MEMORY_DIR_ENV, problems);
        let si_memory = parse_si_memory(get, problems);
        // L1 is on by default, so it has a folder unless the deployment switched it off.
        let promotion = adam_schedule::parse_promotion(
            get,
            memory.is_some(),
            si_memory_dir.is_some() || si_memory == adam::SiMemoryCeiling::On,
            problems,
        );
        // The built-in pass's own judge; with the pass off nothing is read.
        let promotion_reviewer = adam_service::parse_reviewer_model(lookup, problems);
        let create_repo_owners: Vec<String> = get("CREATE_REPO_OWNERS")
            .unwrap_or_default()
            .split(|c: char| c == ',' || c.is_whitespace())
            .map(|o| o.trim().to_ascii_lowercase())
            .filter(|o| !o.is_empty())
            .collect();
        for owner in &create_repo_owners {
            if !is_account_name(owner) {
                problems.push(format!(
                    "CREATE_REPO_OWNERS entry {owner:?} is not an account name (letters, digits, `-`, `_` and `.`, a comma or space between owners)"
                ));
            }
        }
        let github_api_url = match get("GITHUB_API_URL") {
            None => Url::parse(DEFAULT_GITHUB_API_URL).ok(),
            Some(raw) => match Url::parse(raw.trim()) {
                Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => Some(u),
                Ok(_) => {
                    problems.push("GITHUB_API_URL must be an http(s) URL".into());
                    None
                }
                Err(e) => {
                    problems.push(format!("GITHUB_API_URL is not a URL: {e}"));
                    None
                }
            },
        };
        let github_mcp_url = match get("GITHUB_MCP_URL") {
            None => Url::parse(DEFAULT_GITHUB_MCP_URL).ok(),
            Some(raw) => match Url::parse(raw.trim()) {
                Ok(u) if u.username().is_empty() && u.password().is_none() => {
                    if matches!(u.scheme(), "http" | "https") && u.host().is_some() {
                        Some(u)
                    } else {
                        problems.push("GITHUB_MCP_URL must be an http(s) URL".into());
                        None
                    }
                }
                Ok(_) => {
                    problems.push(
                        "GITHUB_MCP_URL must not carry credentials: the coder sends the \
                         credentials of each call itself"
                            .into(),
                    );
                    None
                }
                Err(e) => {
                    problems.push(format!("GITHUB_MCP_URL is not a URL: {e}"));
                    None
                }
            },
        };
        let before_environment = problems.len();
        let run_environment = RunEnvironment::parse(get, problems);
        let environment_is_known = problems.len() == before_environment;

        // `github`, `github_api_url` and `github_mcp_url` are `None` only after a problem was
        // recorded above.
        let github = github?;
        let github_api_url = github_api_url?;
        let github_mcp_url = github_mcp_url?;
        let worker = Self {
            model,
            github,
            allowed_repo_hosts,
            create_repo_owners,
            allow_local_repos,
            github_api_url,
            github_mcp_url,
            workspace_root,
            git_sandbox_socket,
            placement,
            worker_id: settings.worker_id.clone(),
            workers: settings.workers,
            max_parallel_tool_calls: settings.max_parallel_tool_calls,
            budget: settings.budget(),
            max_check_cycles,
            scratch_check_cycles,
            workspace_sweep: workspace_sweep.map(Duration::from_secs),
            scratch_idle,
            mirror_idle,
            check_timeout,
            background_commands_max: usize::try_from(background_commands_max).unwrap_or(4),
            background_command_max: Duration::from_secs(background_command_max),
            background_sweep: Duration::from_secs(background_sweep),
            check_output_tail,
            language_servers,
            language_server_idle: Duration::from_secs(language_server_idle),
            language_servers_max: usize::try_from(language_servers_max).unwrap_or(4),
            git_author_name: get("GIT_AUTHOR_NAME").unwrap_or_else(|| "adam-coder".to_owned()),
            git_author_email: get("GIT_AUTHOR_EMAIL")
                .unwrap_or_else(|| "adam-coder@users.noreply.github.com".to_owned()),
            git_author_is_set: get("GIT_AUTHOR_NAME").is_some()
                || get("GIT_AUTHOR_EMAIL").is_some(),
            pr_draft,
            run_environment,
            allow_commands_next_to_secrets,
            mcp,
            extra_mcp_file,
            references_file,
            // The same shared parse `adam-agent` uses; a bad scheme is a problem naming
            // `MEMORY_URL`, and a non-empty problem list is exit 78 (ADR 0081 decision 12).
            memory,
            si_memory,
            si_memory_dir,
            promotion,
            promotion_reviewer,
        };
        // The default is the safe deployment: a key a command can read is a configuration error
        // (exit 78) that the deployment accepts by name, not a line in a log that somebody may read.
        // Only when it is known: a wrong `RUN_ENVIRONMENT` or `RUN_POD_*` leaves `Local` in its place,
        // and a flag that is neither `true` nor `false` reads as `false`; the problem recorded for
        // either says what to fix.
        if flag_is_valid
            && environment_is_known
            && worker.commands_can_read_the_app_key()
            && !worker.allow_commands_next_to_secrets
        {
            problems.push(COMMANDS_NEXT_TO_THE_APP_KEY.into());
        }
        Some(worker)
    }
}

/// The problem reported when a command can read the GitHub App's key file and the deployment has
/// not accepted it (`ALLOW_COMMANDS_NEXT_TO_SECRETS`): why, and every way out.
const COMMANDS_NEXT_TO_THE_APP_KEY: &str = "refusing to start with the GitHub App's private key in a file \
    (GITHUB_APP_PRIVATE_KEY_PATH) next to the commands of a run (run_command, run, run_checks): they run \
    in this container (RUN_ENVIRONMENT=local) as the user that can read the file, so a \
    command can read the key, mint installation tokens and act as the App at any access tier, a `plan` included. \
    Change one of these: run the commands in run pods (RUN_ENVIRONMENT=kubernetes), or accept the risk \
    with ALLOW_COMMANDS_NEXT_TO_SECRETS=true";

/// `GITHUB_APP_OWNERS`: account names separated by commas or white space, compared without case, or
/// `*` alone for every account the App is installed on. A name that is no account name, `*` beside
/// others and an empty list are problems (naming the variable and the entry, never more); `None`
/// after one.
fn parse_owners(raw: &str, problems: &mut Vec<String>) -> Option<AppOwners> {
    let before = problems.len();
    let names: Vec<String> = raw
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|o| o.trim().to_ascii_lowercase())
        .filter(|o| !o.is_empty())
        .collect();
    if names.is_empty() {
        problems.push(
            "GITHUB_APP_OWNERS has no account (give logins separated by commas or spaces, or `*` \
             for every account the App is installed on)"
                .into(),
        );
        return None;
    }
    if names.iter().any(|n| n == "*") {
        if names.len() > 1 {
            problems.push(
                "GITHUB_APP_OWNERS: `*` stands for every account the App is installed on and \
                 cannot be listed with others"
                    .into(),
            );
            return None;
        }
        return Some(AppOwners::Any);
    }
    for name in &names {
        if !is_account_name(name) {
            problems.push(format!(
                "GITHUB_APP_OWNERS entry {name:?} is not an account name (letters, digits, `-`, `_` and `.`, a comma or space between owners, or `*` for any)"
            ));
        }
    }
    (problems.len() == before).then(|| AppOwners::only(names))
}

/// Whether `owner` can be an account name on a code host: letters, digits, `-`, `_` and `.`, at
/// most 100 characters, not starting with `.` or `-`.
fn is_account_name(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 100
        && !owner.starts_with(['.', '-'])
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Repository host used when `ALLOWED_REPO_HOSTS` is unset.
const DEFAULT_REPO_HOST: &str = "github.com";
/// API root used when `GITHUB_API_URL` is unset.
const DEFAULT_GITHUB_API_URL: &str = "https://api.github.com";
/// Where the GitHub MCP server is when `GITHUB_MCP_URL` is unset: the sidecar of the pod, on the
/// port of `github-mcp-server http`.
const DEFAULT_GITHUB_MCP_URL: &str = "http://127.0.0.1:8082";

/// `name` or `name:port`: letters, digits, dots and dashes, nothing that could
/// smuggle a scheme, path, userinfo or wildcard into an allowlist.
fn is_host_entry(entry: &str) -> bool {
    let (name, port) = match entry.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (entry, None),
    };
    !name.is_empty()
        && !name.starts_with(['.', '-'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        && port.is_none_or(|p| !p.is_empty() && p.parse::<u16>().is_ok())
}

/// `value`, or a problem naming `name` when it is not from `low` to `high` (then `low` is returned, and
/// the configuration is refused anyway).
fn in_range(value: u64, name: &str, low: u64, high: u64, problems: &mut Vec<String>) -> u64 {
    if (low..=high).contains(&value) {
        return value;
    }
    problems.push(format!(
        "{name} must be from {low} to {high} (it is {value}); 0 does not turn it off"
    ));
    low
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use adam_error::{Classify, ErrorClass};
    use adam_host::Role;
    use secrecy::ExposeSecret;

    use super::*;

    fn full() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            ("DATABASE_URL", "postgres://u:hunter2@db/adam"),
            ("MODEL_BASE_URL", "https://gw.example/v1"),
            ("MODEL_API_KEY", "sk-secret"),
            ("MODEL", "coder-large"),
            ("GITHUB_TOKEN", "ghp_secret"),
            ("A2A_BEARER_TOKENS", "one, two ,,"),
            ("PUBLIC_URL", "http://coder.svc:8080/"),
        ])
    }

    fn parse(vars: &HashMap<&'static str, &'static str>) -> Result<Config, ConfigError> {
        Config::from_lookup(|k| vars.get(k).map(|v| (*v).to_owned()))
    }

    #[test]
    fn defaults_apply_and_tokens_are_split() {
        let c = parse(&full()).expect("valid");
        assert_eq!(c.service.listen_addr, "0.0.0.0:8080".parse().unwrap());
        let tokens: Vec<_> = c
            .service
            .a2a_bearer_tokens
            .iter()
            .map(|t| t.expose_secret().to_owned())
            .collect();
        assert_eq!(tokens, ["one", "two"]);
        let c = c.worker.expect("the default role runs workers");
        assert_eq!(c.workspace_root, PathBuf::from("/work"));
        assert_eq!(c.workers, 4);
        assert_eq!(c.max_check_cycles, 3);
        assert_eq!(c.scratch_check_cycles, 5, "scratch work gets more tries");
        assert_eq!(c.allowed_repo_hosts, ["github.com"]);
        assert!(!c.allow_local_repos, "local repositories are opt-in");
        assert_eq!(c.github_api_url.as_str(), "https://api.github.com/");
        assert!(!c.pr_draft);
        assert_eq!(
            c.workspace_sweep,
            Some(Duration::from_secs(300)),
            "the janitor sweeps every five minutes"
        );
    }

    #[test]
    fn the_git_sandbox_is_off_unless_its_socket_is_named_by_an_absolute_path() {
        let socket = |value: Option<&'static str>| {
            let mut vars = full();
            if let Some(value) = value {
                vars.insert("GIT_SANDBOX_SOCKET", value);
            }
            parse(&vars).map(|c| c.worker.unwrap().git_sandbox_socket)
        };
        assert_eq!(socket(None).unwrap(), None, "off by default");
        assert_eq!(socket(Some("  ")).unwrap(), None, "blank is unset");
        assert_eq!(
            socket(Some("/run/git/git.sock")).unwrap(),
            Some(PathBuf::from("/run/git/git.sock"))
        );
        let err = socket(Some("git.sock")).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("GIT_SANDBOX_SOCKET") && p.contains("absolute")),
            "{err}"
        );
    }

    /// `MEMORY_PROMOTION*` (ADR 0096 decision 7, slice P2): `off` is the default; an unknown mode,
    /// a missing L2 or L1, and `a2a` without a URL or a token are exit 78; a valid `builtin` or
    /// `a2a` is read (and refused later, by `serve`); a control plane does not read it.
    #[test]
    fn memory_promotion_is_off_by_default_and_a_bad_one_is_exit_78() {
        let l1 = tempfile::tempdir().unwrap();
        let l1 = Box::leak(l1.path().display().to_string().into_boxed_str());
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut vars = full();
            vars.extend(extra.iter().copied());
            parse(&vars)
        };
        assert!(with(&[]).unwrap().worker.unwrap().promotion.is_none());
        assert!(
            with(&[
                ("MEMORY_PROMOTION", "off"),
                ("MEMORY_PROMOTION_SCHEDULE", "nonsense")
            ])
            .unwrap()
            .worker
            .unwrap()
            .promotion
            .is_none(),
            "off reads nothing else"
        );

        let err = with(&[("MEMORY_PROMOTION", "sometimes")]).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION must be")),
            "{err}"
        );
        assert_eq!(adam_service::exit_code(&err), 78);

        // L1 is on by default, so only the L2 is missing; switched off, the L1 is too.
        let err = with(&[("MEMORY_PROMOTION", "builtin")]).unwrap_err();
        assert!(
            err.problems.iter().any(|p| p.contains("needs an L2")),
            "{err}"
        );
        assert!(
            err.problems.iter().all(|p| !p.contains("needs an L1")),
            "{err}"
        );
        assert_eq!(adam_service::exit_code(&err), 78);
        let err = with(&[("MEMORY_PROMOTION", "builtin"), ("SI_MEMORY", "off")]).unwrap_err();
        assert!(
            err.problems.iter().any(|p| p.contains("needs an L1")),
            "{err}"
        );

        let both = [
            ("MEMORY_URL", "redis://cache:6379"),
            ("SI_MEMORY_DIR", &*l1),
        ];
        let mut builtin = vec![("MEMORY_PROMOTION", "builtin")];
        builtin.extend(both);
        let promotion = with(&builtin).unwrap().worker.unwrap().promotion.unwrap();
        assert_eq!(promotion.schedule, "0 */6 * * *");

        let mut a2a = vec![("MEMORY_PROMOTION", "a2a")];
        a2a.extend(both);
        let err = with(&a2a).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_URL")),
            "{err}"
        );
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_TOKEN")),
            "{err}"
        );
        assert_eq!(adam_service::exit_code(&err), 78);
        a2a.extend([
            ("MEMORY_PROMOTION_URL", "https://judge.example/a2a"),
            ("MEMORY_PROMOTION_TOKEN", "judge-token-1"),
        ]);
        let worker = with(&a2a).unwrap().worker.unwrap();
        let shown = format!("{worker:?}");
        assert!(
            !shown.contains("judge-token-1") && !shown.contains("judge.example"),
            "{shown}"
        );

        a2a.push(("ROLE", "control-plane"));
        assert!(with(&a2a).unwrap().worker.is_none());
    }

    /// `MEMORY_URL` names the L2 store whose approved lessons the coder serves after a prepared
    /// repository's `AGENTS.md` (ADR 0081 decisions 4 and 11): unset is no L2 and the result is as
    /// it always was, each known scheme names its adapter, and any other scheme is a problem
    /// naming the variable and exit 78 (decision 12: fail closed).
    #[test]
    fn memory_url_names_the_l2_store_and_a_bad_scheme_is_exit_78() {
        let store = |value: &'static str| {
            let mut vars = full();
            vars.insert("MEMORY_URL", value);
            parse(&vars).map(|c| c.worker.unwrap().memory)
        };
        assert_eq!(
            parse(&full()).unwrap().worker.unwrap().memory,
            None,
            "unset: no L2"
        );
        for (url, want) in [
            (
                "postgres://u:hunter2@db/adam",
                adam_service::MemoryStore::Postgres("postgres://u:hunter2@db/adam".into()),
            ),
            (
                "mongodb://localhost:27017/adam",
                adam_service::MemoryStore::Mongo("mongodb://localhost:27017/adam".into()),
            ),
            (
                "redis://:hunter2@cache:6379/0",
                adam_service::MemoryStore::Redis("redis://:hunter2@cache:6379/0".into()),
            ),
            (
                "rediss://cache:6380",
                adam_service::MemoryStore::Redis("rediss://cache:6380".into()),
            ),
        ] {
            assert_eq!(store(url).unwrap(), Some(want), "{url}");
        }
        let err = store("memcached://localhost").unwrap_err();
        assert!(
            err.problems.iter().any(|p| p.contains("MEMORY_URL")),
            "{err}"
        );
        assert_eq!(
            adam_service::exit_code(&err),
            78,
            "a bad memory configuration"
        );
        // A control plane runs no workers and reads none of it.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("MEMORY_URL", "memcached://localhost");
        assert!(parse(&vars).is_ok());
    }

    /// `MEMORY_PROMOTION_REVIEWER_*`: the built-in pass's judge is a model of its own, all or
    /// nothing; with none the coder's model judges; beside `a2a` it is refused.
    #[test]
    fn the_promotion_reviewer_has_its_own_model_or_the_coders() {
        let reviewer = |extra: &[(&'static str, &'static str)]| {
            let mut vars = full();
            vars.extend(extra.iter().copied());
            parse(&vars).map(|c| c.worker.unwrap().promotion_reviewer)
        };
        let builtin = [
            ("MEMORY_URL", "redis://cache:6379"),
            ("MEMORY_PROMOTION", "builtin"),
        ];
        assert!(reviewer(&builtin).unwrap().is_none());
        let mut own = builtin.to_vec();
        own.push(("MEMORY_PROMOTION_REVIEWER_MODEL", "judge-large"));
        let error = reviewer(&own).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_REVIEWER_API_KEY")),
            "{error}"
        );
        own.push((
            "MEMORY_PROMOTION_REVIEWER_BASE_URL",
            "https://judge.example/v1",
        ));
        own.push(("MEMORY_PROMOTION_REVIEWER_API_KEY", "judge-key"));
        assert_eq!(
            reviewer(&own).unwrap().expect("a model of its own").alias,
            "judge-large"
        );
        let a2a = [
            ("MEMORY_URL", "redis://cache:6379"),
            ("MEMORY_PROMOTION", "a2a"),
            ("MEMORY_PROMOTION_URL", "https://judge.example/a2a"),
            ("MEMORY_PROMOTION_TOKEN", "judge-token"),
            ("MEMORY_PROMOTION_REVIEWER_MODEL", "judge-large"),
        ];
        assert!(reviewer(&a2a).is_err());
    }

    /// `SI_MEMORY` is the deployment's ceiling on the self-improvement memory (ADR 0081): `on` by
    /// default and for a blank value, `off` narrows it, anything else is exit 78 (decision 12).
    /// `SI_MEMORY_DIR` is the folder L1 keeps its problems in: unset is `None` here (`serve` then
    /// uses the default state directory), and a path that is not a directory is exit 78. A control plane reads neither.
    #[test]
    fn the_memory_ceiling_and_folder_are_read_and_a_bad_one_stops_the_start() {
        use adam::SiMemoryCeiling::{Off, On};
        let ceiling = |value: Option<&'static str>| {
            let mut vars = full();
            if let Some(v) = value {
                vars.insert("SI_MEMORY", v);
            }
            parse(&vars).map(|c| c.worker.unwrap().si_memory)
        };
        assert_eq!(ceiling(None).unwrap(), On, "on by default");
        assert_eq!(ceiling(Some("on")).unwrap(), On);
        assert_eq!(ceiling(Some(" OFF ")).unwrap(), Off);
        assert_eq!(ceiling(Some("  ")).unwrap(), On, "blank is unset");
        let err = ceiling(Some("sometimes")).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("SI_MEMORY must be `on` or `off`")),
            "{err}"
        );
        assert_eq!(adam_service::exit_code(&err), 78);

        assert_eq!(
            parse(&full()).unwrap().worker.unwrap().si_memory_dir,
            None,
            "unset stays unset: the default folder is `serve`'s"
        );
        let dir = tempfile::tempdir().unwrap();
        let path: &'static str = Box::leak(dir.path().display().to_string().into_boxed_str());
        let mut vars = full();
        vars.insert("SI_MEMORY_DIR", path);
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().si_memory_dir,
            Some(PathBuf::from(path))
        );
        vars.insert("SI_MEMORY_DIR", "/definitely/not/here");
        let err = parse(&vars).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("SI_MEMORY_DIR") && p.contains("is not a directory")),
            "{err}"
        );
        assert_eq!(adam_service::exit_code(&err), 78);
        // A control plane runs no workers and reads none of it.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("SI_MEMORY", "sometimes");
        vars.insert("SI_MEMORY_DIR", "/definitely/not/here");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn the_sweep_of_finished_workspaces_is_every_n_seconds_and_zero_is_off() {
        let sweep = |value: &'static str| {
            let mut vars = full();
            vars.insert("WORKSPACE_SWEEP_SECS", value);
            parse(&vars).map(|c| c.worker.unwrap().workspace_sweep)
        };
        assert_eq!(sweep("60").unwrap(), Some(Duration::from_secs(60)));
        assert_eq!(sweep("0").unwrap(), None, "zero turns the janitor off");
        for bad in ["often", "-1", "1.5"] {
            let err = sweep(bad).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("WORKSPACE_SWEEP_SECS")),
                "{bad}: {:?}",
                err.problems
            );
        }
        // A control plane runs no workers, so it has no use for it and does not read it.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("WORKSPACE_SWEEP_SECS", "often");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn mirrors_are_never_swept_by_default_and_a_number_of_days_turns_the_sweep_on() {
        let ttl = |value: Option<&'static str>| {
            let mut vars = full();
            if let Some(value) = value {
                vars.insert("MIRROR_IDLE_TTL", value);
            }
            parse(&vars).map(|c| c.worker.unwrap().mirror_idle)
        };
        let days = |n: u64| Some(Duration::from_secs(n * 86_400));
        assert_eq!(ttl(None).unwrap(), None, "off by default");
        assert_eq!(ttl(Some("0")).unwrap(), None, "zero is off");
        assert_eq!(ttl(Some("30")).unwrap(), days(30));
        for bad in ["month", "-1", "1.5"] {
            let err = ttl(Some(bad)).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("MIRROR_IDLE_TTL")),
                "{bad:?}: {:?}",
                err.problems
            );
        }
        // A control plane runs no workers, so it does not read it.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("MIRROR_IDLE_TTL", "month");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn a_scratch_project_is_kept_seven_days_by_default_and_zero_removes_it_with_its_run() {
        let idle = |value: Option<&'static str>| {
            let mut vars = full();
            if let Some(value) = value {
                vars.insert("SCRATCH_IDLE_DAYS", value);
            }
            parse(&vars).map(|c| c.worker.unwrap().scratch_idle)
        };
        let days = |n: u64| Some(Duration::from_secs(n * 86_400));
        assert_eq!(idle(None).unwrap(), days(7), "a week by default");
        assert_eq!(idle(Some("30")).unwrap(), days(30));
        assert_eq!(idle(Some("1")).unwrap(), days(1));
        assert_eq!(idle(Some("0")).unwrap(), None, "zero: with its run");
        for bad in ["week", "-1", "1.5"] {
            let err = idle(Some(bad)).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("SCRATCH_IDLE_DAYS")),
                "{bad:?}: {:?}",
                err.problems
            );
        }
        // A control plane runs no workers, so it does not read it.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("SCRATCH_IDLE_DAYS", "week");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let err = parse(&HashMap::new()).unwrap_err();
        for name in [
            "DATABASE_URL",
            "MODEL_BASE_URL",
            "MODEL_API_KEY",
            "MODEL",
            "GITHUB_TOKEN",
            "PUBLIC_URL",
            "A2A_BEARER_TOKENS",
        ] {
            assert!(
                err.problems.iter().any(|p| p.starts_with(name)),
                "{name} missing from {:?}",
                err.problems
            );
        }
    }

    #[test]
    fn the_check_budgets_are_set_apart_and_must_be_at_least_one() {
        let mut vars = full();
        vars.insert("MAX_CHECK_CYCLES", "2");
        vars.insert("SCRATCH_CHECK_CYCLES", "7");
        let c = parse(&vars).expect("valid").worker.expect("a worker");
        assert_eq!((c.max_check_cycles, c.scratch_check_cycles), (2, 7));
        let mut vars = full();
        vars.insert("SCRATCH_CHECK_CYCLES", "0");
        let err = parse(&vars).unwrap_err();
        assert!(
            err.problems
                .iter()
                .any(|p| p.contains("SCRATCH_CHECK_CYCLES must be at least 1")),
            "{:?}",
            err.problems
        );
    }

    #[test]
    fn the_limits_of_commands_that_keep_running_have_defaults_and_refuse_a_zero() {
        let c = parse(&full()).expect("valid").worker.expect("a worker");
        assert_eq!(
            (
                c.background_commands_max,
                c.background_command_max,
                c.background_sweep
            ),
            (4, Duration::from_secs(3600), Duration::from_secs(15))
        );
        let mut vars = full();
        vars.insert("BACKGROUND_COMMANDS_MAX", "16");
        vars.insert("BACKGROUND_COMMAND_MAX_SECS", "60");
        vars.insert("BACKGROUND_SWEEP_SECS", "1");
        let c = parse(&vars).expect("valid").worker.expect("a worker");
        assert_eq!(c.background_commands_max, 16);
        for (name, bad) in [
            ("BACKGROUND_COMMANDS_MAX", "0"),
            ("BACKGROUND_COMMANDS_MAX", "17"),
            ("BACKGROUND_COMMAND_MAX_SECS", "0"),
            ("BACKGROUND_COMMAND_MAX_SECS", "59"),
            ("BACKGROUND_COMMAND_MAX_SECS", "86401"),
            ("BACKGROUND_SWEEP_SECS", "0"),
            ("BACKGROUND_SWEEP_SECS", "3601"),
            ("BACKGROUND_SWEEP_SECS", "often"),
        ] {
            let mut vars = full();
            vars.insert(name, bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems.iter().any(|p| p.starts_with(name)),
                "{name}={bad}: {:?}",
                err.problems
            );
        }
    }

    #[test]
    fn the_parallel_limit_defaults_to_10_and_a_bad_one_is_78() {
        let c = parse(&full()).expect("valid").worker.expect("a worker");
        assert_eq!(c.max_parallel_tool_calls, 10);
        let mut vars = full();
        vars.insert("MAX_PARALLEL_TOOL_CALLS", "32");
        let c = parse(&vars).expect("valid").worker.expect("a worker");
        assert_eq!(c.max_parallel_tool_calls, 32);
        for bad in ["0", "33", "x"] {
            let mut vars = full();
            vars.insert("MAX_PARALLEL_TOOL_CALLS", bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("MAX_PARALLEL_TOOL_CALLS")),
                "{bad}: {:?}",
                err.problems
            );
            assert_eq!(
                crate::exit_code(&anyhow::Error::from(err)),
                78,
                "MAX_PARALLEL_TOOL_CALLS={bad}"
            );
        }
    }

    #[test]
    fn the_language_servers_have_defaults_and_refuse_what_they_cannot_read() {
        let c = parse(&full()).expect("valid").worker.expect("a worker");
        assert_eq!(
            (
                c.language_servers,
                c.language_server_idle,
                c.language_servers_max
            ),
            (true, Duration::from_secs(600), 4)
        );
        let mut vars = full();
        vars.insert("LANGUAGE_SERVERS", "off");
        vars.insert("LANGUAGE_SERVER_IDLE_SECS", "30");
        vars.insert("LANGUAGE_SERVERS_MAX", "32");
        let c = parse(&vars).expect("valid").worker.expect("a worker");
        assert!(!c.language_servers);
        assert_eq!(c.language_server_idle, Duration::from_secs(30));
        assert_eq!(c.language_servers_max, 32);
        for (name, bad) in [
            ("LANGUAGE_SERVERS", "maybe"),
            ("LANGUAGE_SERVERS", "true"),
            ("LANGUAGE_SERVER_IDLE_SECS", "0"),
            ("LANGUAGE_SERVER_IDLE_SECS", "29"),
            ("LANGUAGE_SERVER_IDLE_SECS", "86401"),
            ("LANGUAGE_SERVER_IDLE_SECS", "soon"),
            ("LANGUAGE_SERVERS_MAX", "0"),
            ("LANGUAGE_SERVERS_MAX", "33"),
        ] {
            let mut vars = full();
            vars.insert(name, bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems.iter().any(|p| p.starts_with(name)),
                "{name}={bad}: {:?}",
                err.problems
            );
            // A bad value is a configuration error: exit 78.
            assert_eq!(
                crate::exit_code(&anyhow::Error::from(err)),
                78,
                "{name}={bad}"
            );
        }
    }

    #[test]
    fn fail_closed_on_tokens_and_validate_numbers() {
        let mut vars = full();
        vars.insert("A2A_BEARER_TOKENS", " , ");
        assert!(
            parse(&vars).is_err(),
            "no usable token must not start the server"
        );

        let mut vars = full();
        vars.insert("WORKERS", "0");
        vars.insert("MAX_CHECK_CYCLES", "many");
        vars.insert("PR_DRAFT", "maybe");
        vars.insert("PUBLIC_URL", "ftp://x");
        let err = parse(&vars).unwrap_err();
        assert!(err.problems.len() >= 4, "{:?}", err.problems);
    }

    #[test]
    fn an_empty_api_key_is_allowed_but_an_unset_one_is_not() {
        let mut vars = full();
        vars.insert("MODEL_API_KEY", "");
        assert!(parse(&vars).is_ok());
        vars.remove("MODEL_API_KEY");
        assert!(parse(&vars).is_err());
    }

    #[test]
    fn debug_output_hides_secrets() {
        let c = parse(&full()).unwrap();
        let text = format!("{c:?}");
        // The short tokens are checked in their quoted form: a bare "one" is inside "None".
        for secret in ["hunter2", "sk-secret", "ghp_secret", "\"one\"", "\"two\""] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    #[test]
    fn debug_output_shows_the_gateway_by_scheme_and_host_only() {
        // The deployment keeps the gateway's address in a secret: the startup log prints the whole
        // configuration, and none of it may reach the log but the scheme and the host.
        let mut vars = full();
        vars.insert(
            "MODEL_BASE_URL",
            "https://user:pw@gw.internal:8443/tenant-4711/v1?key=k-123",
        );
        let text = format!("{:?}", parse(&vars).unwrap());
        assert!(text.contains("https://gw.internal:8443"), "{text}");
        for hidden in ["tenant-4711", "k-123", "user:pw", "/v1"] {
            assert!(!text.contains(hidden), "{hidden} leaked: {text}");
        }
    }

    #[test]
    fn repository_hosts_are_normalised_and_validated() {
        let mut vars = full();
        vars.insert("ALLOWED_REPO_HOSTS", " GitHub.com, ghe.example.com:8443 ,,");
        let c = parse(&vars).expect("valid").worker.unwrap();
        assert_eq!(c.allowed_repo_hosts, ["github.com", "ghe.example.com:8443"]);

        for bad in [
            "https://github.com",
            "github.com/o/r",
            "*.github.com",
            "user@github.com",
            "github.com:",
            "github.com:notaport",
            "-x.com",
            " , ",
        ] {
            let mut vars = full();
            vars.insert("ALLOWED_REPO_HOSTS", bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("ALLOWED_REPO_HOSTS")),
                "{bad:?} accepted or misreported: {:?}",
                err.problems
            );
        }
    }

    #[test]
    fn the_owners_that_may_get_a_repository_are_a_list_and_empty_means_off() {
        let c = parse(&full()).expect("valid").worker.unwrap();
        assert!(c.create_repo_owners.is_empty(), "off by default");
        let mut vars = full();
        vars.insert("CREATE_REPO_OWNERS", " Scratch, acme  Other_org.x ,,");
        let c = parse(&vars).expect("valid").worker.unwrap();
        assert_eq!(c.create_repo_owners, ["scratch", "acme", "other_org.x"]);
        for bad in [
            "a/b",
            "https://github.com/acme",
            "-x",
            ".x",
            "a@b",
            "ac me/",
        ] {
            let mut vars = full();
            vars.insert("CREATE_REPO_OWNERS", bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with("CREATE_REPO_OWNERS")),
                "{bad:?} accepted or misreported: {:?}",
                err.problems
            );
        }
    }

    #[test]
    fn github_api_url_and_local_repos_are_configurable_and_checked() {
        let mut vars = full();
        vars.insert("GITHUB_API_URL", "http://127.0.0.1:9999/api/v3");
        vars.insert("ALLOW_LOCAL_REPOS", "true");
        let c = parse(&vars).expect("valid").worker.unwrap();
        assert_eq!(c.github_api_url.as_str(), "http://127.0.0.1:9999/api/v3");
        assert!(c.allow_local_repos);

        let mut vars = full();
        vars.insert("GITHUB_API_URL", "ftp://api.example");
        vars.insert("ALLOW_LOCAL_REPOS", "yes please");
        let err = parse(&vars).unwrap_err();
        for name in ["GITHUB_API_URL", "ALLOW_LOCAL_REPOS"] {
            assert!(
                err.problems.iter().any(|p| p.starts_with(name)),
                "{name} missing from {:?}",
                err.problems
            );
        }
        let mut vars = full();
        vars.insert("GITHUB_API_URL", "not a url");
        assert!(parse(&vars).is_err());
    }

    /// `GITHUB_MCP_URL` is the GitHub MCP server's sidecar by default, any http(s) URL without
    /// credentials otherwise, and a worker's variable only: a control plane connects no server.
    #[test]
    fn the_github_mcp_server_is_the_sidecar_unless_told_otherwise() {
        let c = worker(&full());
        assert_eq!(c.github_mcp_url.as_str(), "http://127.0.0.1:8082/");
        let mut vars = full();
        vars.insert("GITHUB_MCP_URL", "http://mock-github-mcp:8080");
        assert_eq!(
            worker(&vars).github_mcp_url.origin().ascii_serialization(),
            "http://mock-github-mcp:8080"
        );
        for bad in [
            "not a url",
            "ftp://mcp.example",
            "unix:///run/mcp.sock",
            "http://user:pass@mcp.example",
        ] {
            let mut vars = full();
            vars.insert("GITHUB_MCP_URL", bad);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems.iter().any(|p| p.starts_with("GITHUB_MCP_URL")),
                "{bad}: {:?}",
                err.problems
            );
            assert!(
                !err.to_string().contains("pass"),
                "no credential in the error: {err}"
            );
        }
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        vars.insert("GITHUB_MCP_URL", "garbage");
        assert!(parse(&vars).is_ok(), "a control plane does not read it");
    }

    #[test]
    fn the_extra_mcp_file_is_read_by_the_workers_and_must_be_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mcp.json");
        std::fs::write(&file, r#"{"mcpServers": {}}"#).unwrap();
        let file_text = file.to_str().unwrap().to_owned();
        let with = |value: &str| {
            let get = |name: &str| match name {
                "ADAM_EXTRA_MCP_FILE" => Some(value.to_owned()),
                other => full().get(other).map(|v| (*v).to_owned()),
            };
            Config::from_lookup(get)
        };
        assert_eq!(worker(&full()).extra_mcp_file, None);
        assert_eq!(
            with(&file_text).unwrap().worker.unwrap().extra_mcp_file,
            Some(file)
        );
        assert_eq!(
            with("   ").unwrap().worker.unwrap().extra_mcp_file,
            None,
            "blank is unset"
        );
        for bad in [dir.path().to_str().unwrap(), "/not/a/file.json"] {
            let error = with(bad).unwrap_err();
            assert!(
                error
                    .problems
                    .iter()
                    .any(|p| p.starts_with("ADAM_EXTRA_MCP_FILE")),
                "{error}"
            );
        }
        // A control plane connects no server, so it does not validate the variable.
        let mut vars = full();
        vars.insert("ROLE", "control-plane");
        let get = |name: &str| match name {
            "ADAM_EXTRA_MCP_FILE" => Some("/not/a/file.json".to_owned()),
            other => vars.get(other).map(|v| (*v).to_owned()),
        };
        assert!(Config::from_lookup(get).unwrap().worker.is_none());
    }

    #[test]
    fn the_references_file_is_read_by_the_workers_and_must_be_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("references.json");
        std::fs::write(&file, r#"{"references": []}"#).unwrap();
        let with = |value: &str| {
            let get = |name: &str| match name {
                "ADAM_REFERENCES_FILE" => Some(value.to_owned()),
                other => full().get(other).map(|v| (*v).to_owned()),
            };
            Config::from_lookup(get)
        };
        assert_eq!(worker(&full()).references_file, None);
        assert_eq!(
            with(file.to_str().unwrap())
                .unwrap()
                .worker
                .unwrap()
                .references_file,
            Some(file)
        );
        for bad in [dir.path().to_str().unwrap(), "/not/a/file.json"] {
            let error = with(bad).unwrap_err();
            assert!(
                error
                    .problems
                    .iter()
                    .any(|p| p.starts_with("ADAM_REFERENCES_FILE")),
                "{error}"
            );
        }
    }

    /// ADR 0090: an MCP result is bounded as a command's output is, by `CHECK_OUTPUT_TAIL_BYTES`.
    #[test]
    fn the_mcp_result_bound_is_check_output_tail_bytes() {
        assert_eq!(worker(&full()).mcp_policy().result_bytes_value(), 16 * 1024);
        let mut vars = full();
        vars.insert("CHECK_OUTPUT_TAIL_BYTES", "4096");
        let w = worker(&vars);
        assert_eq!(w.mcp_policy().result_bytes_value(), 4096);
        assert!(!w.mcp_policy().stdio_allowed(), "the MCP_* settings stay");
    }

    #[test]
    fn the_mcp_flags_are_off_by_default_and_each_one_is_read() {
        let w = worker(&full());
        assert_eq!(w.mcp, McpSettings::default());
        let policy = w.mcp.policy();
        assert!(!policy.stdio_allowed());
        assert!(!policy.insecure_allowed());
        assert!(!policy.url_secrets_allowed());

        let mut vars = full();
        vars.insert("MCP_ALLOW_STDIO", "true");
        vars.insert("MCP_ALLOW_INSECURE", "1");
        vars.insert("MCP_ALLOW_URL_VARS", "TRUE");
        let w = worker(&vars);
        assert_eq!(
            w.mcp,
            McpSettings {
                allow_stdio: true,
                allow_insecure: true,
                allow_url_vars: true,
                thread_tools_max_call_secs: 3600,
                max_call_secs: 900,
                ca_roots: None,
            }
        );
        let policy = w.mcp.policy();
        assert!(
            policy.stdio_allowed() && policy.insecure_allowed() && policy.url_secrets_allowed()
        );

        // One at a time: each variable maps to its own flag.
        for (name, expected) in [
            ("MCP_ALLOW_STDIO", (true, false, false)),
            ("MCP_ALLOW_INSECURE", (false, true, false)),
            ("MCP_ALLOW_URL_VARS", (false, false, true)),
        ] {
            let mut vars = full();
            vars.insert(name, "true");
            let m = worker(&vars).mcp;
            assert_eq!(
                (m.allow_stdio, m.allow_insecure, m.allow_url_vars),
                expected
            );
        }
    }

    #[test]
    fn a_bad_mcp_flag_names_the_variable() {
        let mut vars = full();
        vars.insert("MCP_ALLOW_STDIO", "sometimes");
        vars.insert("MCP_ALLOW_INSECURE", "yes");
        vars.insert("MCP_ALLOW_URL_VARS", "2");
        let err = parse(&vars).unwrap_err();
        for name in [
            "MCP_ALLOW_STDIO",
            "MCP_ALLOW_INSECURE",
            "MCP_ALLOW_URL_VARS",
        ] {
            assert!(
                err.problems
                    .iter()
                    .any(|p| p.starts_with(name) && p.contains("true or false")),
                "{name} missing from {:?}",
                err.problems
            );
        }
        // A control plane connects no MCP servers, so it does not validate them.
        vars.insert("ROLE", "control-plane");
        assert!(parse(&vars).is_ok());
    }

    fn with_role(role: &'static str) -> HashMap<&'static str, &'static str> {
        let mut vars = full();
        vars.insert("ROLE", role);
        vars
    }

    #[test]
    fn the_role_defaults_to_all_and_each_value_parses() {
        assert_eq!(parse(&full()).unwrap().service.role, Role::All);
        // Blank counts as unset, like every other variable.
        assert_eq!(parse(&with_role("  ")).unwrap().service.role, Role::All);
        for role in Role::VALUES {
            assert_eq!(parse(&with_role(role.as_str())).unwrap().service.role, role);
        }
        // `adam_host` trims and ignores ASCII case.
        assert_eq!(
            parse(&with_role(" Control-Plane ")).unwrap().service.role,
            Role::ControlPlane
        );
    }

    #[test]
    fn an_unknown_role_names_the_variable_and_the_accepted_values() {
        for bad in ["boss", "controlplane", "workers", "front"] {
            let err = parse(&with_role(bad)).unwrap_err();
            let problem = err
                .problems
                .iter()
                .find(|p| p.starts_with("ROLE"))
                .unwrap_or_else(|| panic!("{bad:?} accepted or misreported: {:?}", err.problems));
            assert!(problem.contains(&format!("{bad:?}")), "{problem}");
            for accepted in ["all", "control-plane", "worker"] {
                assert!(problem.contains(accepted), "{problem}");
            }
            assert_eq!(err.class(), ErrorClass::Invalid);
        }
    }

    #[test]
    fn a_worker_needs_no_front_variables() {
        let mut vars = with_role("worker");
        vars.remove("A2A_BEARER_TOKENS");
        vars.remove("PUBLIC_URL");
        let c = parse(&vars).expect("a worker serves no A2A");
        assert_eq!(c.service.role, Role::Worker);
        assert!(c.service.a2a_bearer_tokens.is_empty());
        assert!(c.service.public_url.is_none());

        // What a worker does not use is not validated either: a chart may set it for all roles.
        vars.insert("PUBLIC_URL", "ftp://not-used");
        vars.insert("A2A_BEARER_TOKENS", " , ");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn the_roles_that_run_the_control_plane_need_the_front_variables() {
        for role in ["all", "control-plane"] {
            let mut vars = with_role(role);
            vars.remove("A2A_BEARER_TOKENS");
            vars.remove("PUBLIC_URL");
            let err = parse(&vars).unwrap_err();
            for name in ["A2A_BEARER_TOKENS", "PUBLIC_URL"] {
                assert!(
                    err.problems.iter().any(|p| p.starts_with(name)),
                    "{role}: {name} missing from {:?}",
                    err.problems
                );
            }
            // Fail closed: a blank list is no list.
            let mut vars = with_role(role);
            vars.insert("A2A_BEARER_TOKENS", " , ");
            assert!(parse(&vars).is_err(), "{role}");
            let c = parse(&with_role(role)).unwrap();
            assert_eq!(c.service.a2a_bearer_tokens.len(), 2);
            assert_eq!(
                c.service.public_url.unwrap().as_str(),
                "http://coder.svc:8080/"
            );
        }
    }

    #[test]
    fn the_worker_roles_need_the_model_and_github_variables() {
        for role in Role::VALUES.into_iter().filter(|r| r.runs_workers()) {
            for name in ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL", "GITHUB_TOKEN"] {
                let mut vars = with_role(role.as_str());
                vars.remove(name);
                let err = parse(&vars).unwrap_err();
                assert!(
                    err.problems.iter().any(|p| p.starts_with(name)),
                    "{role}: {name} missing from {:?}",
                    err.problems
                );
            }
            // What a worker uses is validated, every problem at once.
            let mut vars = with_role(role.as_str());
            vars.insert("GITHUB_API_URL", "garbage");
            vars.insert("WORKERS", "0");
            let err = parse(&vars).unwrap_err();
            for name in ["GITHUB_API_URL", "WORKERS"] {
                assert!(
                    err.problems.iter().any(|p| p.starts_with(name)),
                    "{role}: {name} missing from {:?}",
                    err.problems
                );
            }
        }
    }

    #[test]
    fn a_control_plane_needs_no_model_github_or_workspace_variables() {
        let mut vars = with_role("control-plane");
        for name in ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL", "GITHUB_TOKEN"] {
            vars.remove(name);
        }
        let c = parse(&vars).expect("a control plane starts runs, it does not step them");
        assert_eq!(c.service.role, Role::ControlPlane);
        assert!(c.worker.is_none());
        assert_eq!(c.service.a2a_bearer_tokens.len(), 2);
        assert!(c.service.public_url.is_some());

        // What only a worker uses is not validated either: a chart may set it for every role.
        vars.insert("GITHUB_API_URL", "garbage");
        vars.insert("WORKERS", "0");
        vars.insert("MAX_CHECK_CYCLES", "many");
        vars.insert("PR_DRAFT", "maybe");
        vars.insert("ALLOWED_REPO_HOSTS", "https://x");
        assert!(parse(&vars).unwrap().worker.is_none());

        // The database and the front's own variables are still required.
        for name in ["DATABASE_URL", "A2A_BEARER_TOKENS", "PUBLIC_URL"] {
            let mut vars = vars.clone();
            vars.remove(name);
            let err = parse(&vars).unwrap_err();
            assert!(
                err.problems.iter().any(|p| p.starts_with(name)),
                "{name} missing from {:?}",
                err.problems
            );
        }
    }

    #[test]
    fn worker_config_is_some_exactly_when_the_role_runs_workers() {
        for role in Role::VALUES {
            let c = parse(&with_role(role.as_str())).unwrap();
            assert_eq!(c.worker.is_some(), role.runs_workers(), "{role}");
        }
    }

    #[test]
    fn a_worker_configs_debug_output_hides_secrets() {
        let c = parse(&with_role("worker")).unwrap();
        let text = format!("{:?}", c.worker.unwrap());
        assert!(text.contains("WorkerConfig"), "{text}");
        for secret in ["sk-secret", "ghp_secret"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    #[test]
    fn the_role_is_shown_in_debug_output() {
        let c = parse(&with_role("worker")).unwrap();
        assert!(format!("{c:?}").contains("role: Worker"));
    }

    // -- workspace placement ------------------------------------------------------------------

    fn with_placement(
        placement: &'static str,
        worker_id: Option<&'static str>,
    ) -> HashMap<&'static str, &'static str> {
        let mut vars = full();
        vars.insert("WORKSPACE_PLACEMENT", placement);
        if let Some(id) = worker_id {
            vars.insert("WORKER_ID", id);
        }
        vars
    }

    fn worker(vars: &HashMap<&'static str, &'static str>) -> WorkerConfig {
        parse(vars).expect("valid").worker.expect("runs workers")
    }

    #[test]
    fn placement_defaults_to_shared_with_no_worker_id() {
        let w = worker(&full());
        assert_eq!(w.placement, Placement::Shared);
        assert_eq!(w.worker_id, None);
        assert_eq!(w.placed_root(), PathBuf::from("/work"));
        // Blank counts as unset.
        let mut vars = full();
        vars.insert("WORKSPACE_PLACEMENT", "  ");
        vars.insert("WORKER_ID", "  ");
        let w = worker(&vars);
        assert_eq!((w.placement, w.worker_id), (Placement::Shared, None));
    }

    #[test]
    fn shared_placement_accepts_a_worker_id_and_keeps_the_root() {
        let w = worker(&with_placement("Shared", Some("coder-0")));
        assert_eq!(w.placement, Placement::Shared);
        assert_eq!(w.worker_id.as_deref(), Some("coder-0"));
        assert_eq!(w.placed_root(), PathBuf::from("/work"));
    }

    #[test]
    fn affinity_joins_the_worker_id_under_the_root() {
        let w = worker(&with_placement(" affinity ", Some("coder-1")));
        assert_eq!(w.placement, Placement::Affinity);
        assert!(w.placement.pins_runs());
        assert_eq!(w.workspace_root, PathBuf::from("/work"));
        assert_eq!(w.placed_root(), PathBuf::from("/work/coder-1"));
    }

    #[test]
    fn isolated_uses_the_root_as_it_is_and_pins_runs() {
        let mut vars = with_placement("isolated", Some("coder-2"));
        vars.insert("WORKSPACE_ROOT", "/pvc");
        let w = worker(&vars);
        assert_eq!(w.placement, Placement::Isolated);
        assert!(w.placement.pins_runs());
        assert_eq!(w.worker_id.as_deref(), Some("coder-2"));
        assert_eq!(w.placed_root(), PathBuf::from("/pvc"));
    }

    #[test]
    fn a_pinning_placement_without_a_worker_id_names_the_variable() {
        for placement in ["affinity", "isolated"] {
            for id in [None, Some("   ")] {
                let err = parse(&with_placement(placement, id)).unwrap_err();
                let problem = err
                    .problems
                    .iter()
                    .find(|p| p.starts_with("WORKER_ID"))
                    .unwrap_or_else(|| panic!("{placement}: {:?}", err.problems));
                assert!(problem.contains("required"), "{problem}");
                assert!(problem.contains(placement), "{problem}");
                assert_eq!(err.class(), ErrorClass::Invalid);
            }
        }
    }

    #[test]
    fn a2a_only_is_refused_by_the_worker_roles() {
        for role in ["all", "worker"] {
            let mut vars = with_placement("a2a-only", Some("coder-0"));
            vars.insert("ROLE", role);
            let err = parse(&vars).unwrap_err();
            let problem = err
                .problems
                .iter()
                .find(|p| p.starts_with("WORKSPACE_PLACEMENT"))
                .unwrap_or_else(|| panic!("{role}: {:?}", err.problems));
            assert!(problem.contains("a2a-only"), "{problem}");
            assert!(problem.contains("workspace"), "{problem}");
            assert_eq!(err.class(), ErrorClass::Invalid);
        }
    }

    #[test]
    fn an_unknown_placement_names_the_variable_and_the_accepted_values() {
        let err = parse(&with_placement("pinned", None)).unwrap_err();
        let problem = err
            .problems
            .iter()
            .find(|p| p.starts_with("WORKSPACE_PLACEMENT"))
            .unwrap_or_else(|| panic!("{:?}", err.problems));
        assert!(problem.contains("\"pinned\""), "{problem}");
        for placement in Placement::VALUES {
            assert!(problem.contains(placement.as_str()), "{problem}");
        }
    }

    #[test]
    fn a_worker_id_is_a_safe_name() {
        // Leaked: the test maps hold `&'static str`.
        let (long, too_long): (&'static str, &'static str) = (
            Box::leak("x".repeat(128).into_boxed_str()),
            Box::leak("x".repeat(129).into_boxed_str()),
        );
        for good in ["a", "coder-0", "adam.coder_1", "A-b_C.9", long] {
            let w = worker(&with_placement("affinity", Some(good)));
            assert_eq!(w.worker_id.as_deref(), Some(good));
        }
        for bad in [
            ".hidden", "..", "a/b", "a\\b", "a b", "pod:0", "ünï", too_long,
        ] {
            let err = parse(&with_placement("affinity", Some(bad))).unwrap_err();
            assert!(
                err.problems.iter().any(|p| p.starts_with("WORKER_ID")),
                "{bad:?}: {:?}",
                err.problems
            );
        }
        // Checked for every placement, not only the ones that make a folder of it.
        let err = parse(&with_placement("shared", Some("a/b"))).unwrap_err();
        assert!(err.problems.iter().any(|p| p.starts_with("WORKER_ID")));
    }

    #[test]
    fn a_control_plane_does_not_read_the_placement_variables() {
        let mut vars = with_role("control-plane");
        vars.insert("WORKSPACE_PLACEMENT", "a2a-only");
        vars.insert("WORKER_ID", "a/b");
        let c = parse(&vars).expect("a control plane ignores them");
        assert!(c.worker.is_none());
    }

    #[test]
    fn placement_problems_come_with_the_others() {
        let mut vars = with_placement("isolated", None);
        vars.remove("GITHUB_TOKEN");
        let err = parse(&vars).unwrap_err();
        assert!(err.problems.iter().any(|p| p.starts_with("GITHUB_TOKEN")));
        assert!(err.problems.iter().any(|p| p.starts_with("WORKER_ID")));
    }

    #[test]
    fn the_placement_shows_in_debug_output() {
        let shown = format!("{:?}", worker(&with_placement("affinity", Some("coder-3"))));
        assert!(shown.contains("Affinity"), "{shown}");
        assert!(shown.contains("coder-3"), "{shown}");
    }

    /// `full()` plus `ADAM_AGENT_DIR=<dir>`, for `role`.
    fn with_agent_dir(role: &str, dir: &str) -> Result<Config, ConfigError> {
        let mut vars: HashMap<String, String> = full()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        vars.insert("ROLE".into(), role.to_owned());
        vars.insert("ADAM_AGENT_DIR".into(), dir.to_owned());
        Config::from_lookup(|k| vars.get(k).cloned())
    }

    #[test]
    fn without_an_agent_dir_the_embedded_copy_is_used() {
        assert_eq!(parse(&full()).unwrap().agent_dir, None);
        // Blank counts as unset.
        assert_eq!(with_agent_dir("all", "  ").unwrap().agent_dir, None);
    }

    #[test]
    fn every_role_reads_the_agent_dir_and_it_must_be_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        for role in Role::VALUES {
            let c = with_agent_dir(role.as_str(), path).expect("an existing directory");
            assert_eq!(c.agent_dir.as_deref(), Some(dir.path()), "{role}");
        }
        let missing = dir.path().join("nowhere");
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        for role in Role::VALUES {
            for bad in [&missing, &file] {
                let err = with_agent_dir(role.as_str(), bad.to_str().unwrap()).unwrap_err();
                let problem = err
                    .problems
                    .iter()
                    .find(|p| p.starts_with("ADAM_AGENT_DIR"))
                    .unwrap_or_else(|| panic!("{role}: {:?}", err.problems));
                assert!(problem.contains("is not a directory"), "{problem}");
                assert!(problem.contains(bad.to_str().unwrap()), "{problem}");
            }
        }
    }

    #[test]
    fn the_agent_dir_problem_comes_with_the_others() {
        let mut vars = full();
        vars.remove("DATABASE_URL");
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nowhere").display().to_string();
        let err = Config::from_lookup(|k| match k {
            "ADAM_AGENT_DIR" => Some(missing.clone()),
            other => vars.get(other).map(|v| (*v).to_owned()),
        })
        .unwrap_err();
        assert!(err.problems.iter().any(|p| p.starts_with("DATABASE_URL")));
        assert!(err.problems.iter().any(|p| p.starts_with("ADAM_AGENT_DIR")));
    }

    #[test]
    fn the_agent_dir_shows_in_debug_output() {
        let dir = tempfile::tempdir().unwrap();
        let shown = format!(
            "{:?}",
            with_agent_dir("control-plane", dir.path().to_str().unwrap()).unwrap()
        );
        assert!(shown.contains("agent_dir"), "{shown}");
    }

    // ------------------------------------------------------------------ GitHub credentials

    use adam_code_host_github::testing::TestAppKey;

    /// `full()` without the token, as owned strings, plus `extra`. The commands run in this container
    /// and most tests that use this have a key file: they are about the App's settings, so they accept
    /// what the default refuses (`ALLOW_COMMANDS_NEXT_TO_SECRETS`); `an_app_key_file_*` below do not.
    fn without_token(extra: &[(&str, String)]) -> HashMap<String, String> {
        let mut vars: HashMap<String, String> = full()
            .into_iter()
            .filter(|(k, _)| *k != "GITHUB_TOKEN")
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        vars.insert(
            "ALLOW_COMMANDS_NEXT_TO_SECRETS".to_owned(),
            "true".to_owned(),
        );
        vars.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
        vars
    }

    fn parse_owned(vars: &HashMap<String, String>) -> Result<Config, ConfigError> {
        Config::from_lookup(|k| vars.get(k).cloned())
    }

    /// The problems of `vars`, which must not be valid.
    fn problems_of(vars: &HashMap<String, String>) -> Vec<String> {
        parse_owned(vars)
            .expect_err("the variables are not valid")
            .problems
    }

    fn app_vars(key_var: (&str, String)) -> Vec<(&'static str, String)> {
        vec![
            ("GITHUB_APP_ID", "12345".to_owned()),
            ("GITHUB_APP_INSTALLATION_ID", "67890".to_owned()),
            (
                match key_var.0 {
                    "GITHUB_APP_PRIVATE_KEY" => "GITHUB_APP_PRIVATE_KEY",
                    _ => "GITHUB_APP_PRIVATE_KEY_PATH",
                },
                key_var.1,
            ),
        ]
    }

    #[test]
    fn a_personal_access_token_is_one_way_to_authenticate() {
        let c = parse(&full()).unwrap().worker.unwrap();
        let GitHubAuth::Token(token) = &c.github else {
            panic!("a token: {:?}", c.github)
        };
        assert_eq!(token.expose_secret(), "ghp_secret");
        assert!(!format!("{c:?}").contains("ghp_secret"), "Debug hides it");
        assert_eq!(c.github.secrets(), ["ghp_secret"]);
        assert!(c.github.check_hint().starts_with("GITHUB_TOKEN"));
    }

    #[test]
    fn a_github_app_is_the_other_way_with_a_key_from_a_file_or_from_the_variable() {
        let key = TestAppKey::generate();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.pem");
        std::fs::write(&file, &key.pkcs1_pem).unwrap();
        // A file, in GitHub's form; the variable in PKCS#8, with its newlines written as `\n`
        // (what a secret store or an env file does to a PEM); and the same with real newlines.
        let flattened = key.pkcs8_pem.trim().replace('\n', "\\n");
        for (label, key_var, pem) in [
            (
                "file",
                (
                    "GITHUB_APP_PRIVATE_KEY_PATH",
                    file.to_string_lossy().into_owned(),
                ),
                &key.pkcs1_pem,
            ),
            (
                "escaped",
                ("GITHUB_APP_PRIVATE_KEY", flattened),
                &key.pkcs8_pem,
            ),
            (
                "multi-line",
                ("GITHUB_APP_PRIVATE_KEY", key.pkcs8_pem.clone()),
                &key.pkcs8_pem,
            ),
        ] {
            let mut extra = app_vars(key_var);
            // An empty token is no token: a deployment that sets both to blank for the other way.
            extra.push(("GITHUB_TOKEN", "  ".to_owned()));
            let c = parse_owned(&without_token(&extra)).unwrap_or_else(|e| panic!("{label}: {e}"));
            let GitHubAuth::App(app) = &c.worker.as_ref().unwrap().github else {
                panic!("{label}: an App")
            };
            assert_eq!(app.app_id, "12345");
            assert_eq!(app.installations, AppInstallations::Pinned(67890));
            assert_eq!(app.pem.expose_secret().trim(), pem.trim(), "{label}");
            // What the redactor must know: the PEM, and its body on one line.
            let secrets = c.worker.as_ref().unwrap().github.secrets();
            assert_eq!(secrets.len(), 2, "{label}");
            assert!(secrets[0].starts_with("-----BEGIN"), "{label}");
            assert!(
                !secrets[1].contains(['\n', '-']) && secrets[1].len() > 1000,
                "{label}"
            );
            // Nothing of the key, or of the App's secrets, in Debug output.
            let debug = format!("{c:?}");
            assert!(
                !debug.contains("BEGIN") && !debug.contains(&secrets[1][..40]),
                "{label}: {debug}"
            );
            assert!(debug.contains("installations: Pinned(67890)"), "{debug}");
            assert!(
                c.worker
                    .unwrap()
                    .github
                    .check_hint()
                    .contains("GITHUB_APP_ID")
            );
        }
        // The App's id may be a client id.
        let mut extra = app_vars((
            "GITHUB_APP_PRIVATE_KEY_PATH",
            file.to_string_lossy().into_owned(),
        ));
        extra[0].1 = "Iv23liClientId".to_owned();
        let c = parse_owned(&without_token(&extra)).unwrap();
        let GitHubAuth::App(app) = &c.worker.unwrap().github else {
            panic!("an App")
        };
        assert_eq!(app.app_id, "Iv23liClientId");
    }

    /// The App's variables with the pin replaced by `owners`, and the key as a file under `dir`.
    fn owners_vars(owners: &str, dir: &std::path::Path) -> Vec<(&'static str, String)> {
        let file = dir.join("app.pem");
        std::fs::write(&file, &TestAppKey::generate().pkcs1_pem).unwrap();
        vec![
            ("GITHUB_APP_ID", "12345".to_owned()),
            ("GITHUB_APP_OWNERS", owners.to_owned()),
            (
                "GITHUB_APP_PRIVATE_KEY_PATH",
                file.to_string_lossy().into_owned(),
            ),
        ]
    }

    /// Without `GITHUB_APP_INSTALLATION_ID` an App needs `GITHUB_APP_OWNERS`, the accounts it may
    /// act for (fail closed: there is no default, because a public App can be installed by anyone):
    /// logins separated by commas or spaces, compared without case; the installation of each is
    /// found at run time. Neither variable is a problem that names both.
    #[test]
    fn an_app_without_an_installation_id_needs_its_owners() {
        let dir = tempfile::tempdir().unwrap();
        // Neither: a problem that names the pin and the owners, with the rest of the App fine.
        let mut neither = owners_vars("x", dir.path());
        neither.remove(1);
        let problems = problems_of(&without_token(&neither));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0]
                .starts_with("GITHUB_APP_INSTALLATION_ID (one installation) or GITHUB_APP_OWNERS"),
            "{problems:?}"
        );

        // Owners in any of the separators, in any case: a set, lowercased.
        for raw in [
            "acme,Other-Org,octocat",
            "ACME  other-org\toctocat",
            " acme, other-org ,octocat, ",
        ] {
            let c = parse_owned(&without_token(&owners_vars(raw, dir.path())))
                .unwrap_or_else(|e| panic!("{raw:?}: {e}"));
            let github = &c.worker.as_ref().unwrap().github;
            let GitHubAuth::App(app) = github else {
                panic!("{raw:?}: an App")
            };
            assert_eq!(
                app.installations,
                AppInstallations::Owners(AppOwners::only(["acme", "other-org", "octocat"])),
                "{raw:?}"
            );
            if let AppInstallations::Owners(owners) = &app.installations {
                assert!(owners.allows("Acme") && owners.allows("OCTOCAT"), "{raw:?}");
                assert!(!owners.allows("attacker"), "{raw:?}");
            }
            assert!(github.finds_installations());
            // The hint names the variable that says which accounts, and not the pin.
            assert!(github.check_hint().contains("GITHUB_APP_OWNERS"), "{raw:?}");
            assert!(!github.check_hint().contains("INSTALLATION_ID"), "{raw:?}");
            // Debug shows the accounts and nothing of the key.
            let debug = format!("{c:?}");
            assert!(
                debug.contains("Owners(") && debug.contains("octocat"),
                "{debug}"
            );
            assert!(!debug.contains("BEGIN"), "{debug}");
        }
        // A pin is the other way, and the one the hint and the bearer treat as before.
        let pinned = parse_owned(&without_token(&app_vars((
            "GITHUB_APP_PRIVATE_KEY_PATH",
            owners_vars("x", dir.path())[2].1.clone(),
        ))))
        .unwrap();
        assert!(!pinned.worker.as_ref().unwrap().github.finds_installations());

        // Something that is no account name, and an empty list: every problem, naming the variable.
        for (raw, wants) in [
            ("acme/widgets", "GITHUB_APP_OWNERS entry \"acme/widgets\""),
            ("acme,-bad", "GITHUB_APP_OWNERS entry \"-bad\""),
            ("acme,evil.example:8443", "GITHUB_APP_OWNERS entry"),
            (", ,", "GITHUB_APP_OWNERS has no account"),
        ] {
            let problems = problems_of(&without_token(&owners_vars(raw, dir.path())));
            assert!(
                problems.iter().any(|p| p.contains(wants)),
                "{raw:?}: {problems:?}"
            );
        }
    }

    /// A pin and the owners are two answers to "which installation": both together would leave it
    /// open which wins, so they are refused (exit 78, naming both variables), and the owners are
    /// for an App only: with a token there are no installations to choose between.
    #[test]
    fn the_installation_id_and_the_owners_are_one_or_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let said = |problems: &[String], text: &str| problems.iter().any(|p| p.contains(text));

        let mut both = owners_vars("acme", dir.path());
        both.push(("GITHUB_APP_INSTALLATION_ID", "67890".to_owned()));
        let problems = problems_of(&without_token(&both));
        assert!(
            said(
                &problems,
                "GITHUB_APP_INSTALLATION_ID and GITHUB_APP_OWNERS are both set"
            ),
            "{problems:?}"
        );
        // It is a configuration error (exit 78), which lists every problem and no value.
        let error = parse_owned(&without_token(&both)).unwrap_err();
        assert_eq!(error.class(), ErrorClass::Invalid);
        assert!(!error.to_string().contains("67890"), "{error}");

        // A token with owners and nothing of an App.
        let mut vars = without_token(&[("GITHUB_APP_OWNERS", "acme".to_owned())]);
        vars.insert("GITHUB_TOKEN".into(), "ghp_secret".into());
        let problems = problems_of(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("GITHUB_APP_OWNERS is for a GitHub App")
                    && p.contains("GITHUB_TOKEN")),
            "{problems:?}"
        );
        assert!(
            problems.iter().all(|p| !p.contains("ghp_secret")),
            "{problems:?}"
        );
        // A token, owners and a part of an App: the refusal of both ways at once.
        vars.insert("GITHUB_APP_ID".into(), "1".into());
        let problems = problems_of(&vars);
        assert!(
            said(&problems, "GITHUB_TOKEN and the GITHUB_APP_*"),
            "{problems:?}"
        );
        // Owners alone, with no token and no App: it is an App with everything else missing.
        let problems = problems_of(&without_token(&[("GITHUB_APP_OWNERS", "acme".to_owned())]));
        assert!(said(&problems, "GITHUB_APP_ID is required"), "{problems:?}");
        assert!(
            said(&problems, "GITHUB_APP_PRIVATE_KEY_PATH (a file)"),
            "{problems:?}"
        );
        // A control plane reads none of it.
        let mut vars = without_token(&[("GITHUB_APP_OWNERS", "acme".to_owned())]);
        vars.insert("GITHUB_TOKEN".into(), "ghp_secret".into());
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse_owned(&vars).is_ok());
    }

    /// `*` is every account the App is installed on, an explicit choice (and a warning at startup);
    /// it cannot be listed beside accounts, which would say two things.
    #[test]
    fn a_star_is_any_owner() {
        let dir = tempfile::tempdir().unwrap();
        for raw in ["*", " * ", "*,"] {
            let c = parse_owned(&without_token(&owners_vars(raw, dir.path())))
                .unwrap_or_else(|e| panic!("{raw:?}: {e}"));
            let github = &c.worker.as_ref().unwrap().github;
            let GitHubAuth::App(app) = github else {
                panic!("{raw:?}: an App")
            };
            assert_eq!(
                app.installations,
                AppInstallations::Owners(AppOwners::Any),
                "{raw:?}"
            );
            assert!(github.finds_installations());
            assert!(
                github
                    .check_hint()
                    .contains("installed on the repository's owner")
            );
        }
        for raw in ["*,acme", "acme *"] {
            let problems = problems_of(&without_token(&owners_vars(raw, dir.path())));
            assert!(
                problems
                    .iter()
                    .any(|p| p.starts_with("GITHUB_APP_OWNERS: `*` stands for every account")),
                "{raw:?}: {problems:?}"
            );
        }
    }

    #[test]
    fn exactly_one_way_every_problem_at_once_and_never_a_value() {
        let key = TestAppKey::generate();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.pem");
        std::fs::write(&file, &key.pkcs1_pem).unwrap();
        let file = file.to_string_lossy().into_owned();
        let full_app = || app_vars(("GITHUB_APP_PRIVATE_KEY_PATH", file.clone()));
        let said = |problems: &[String], name: &str| problems.iter().any(|p| p.starts_with(name));

        // Neither: both ways are named.
        let problems = problems_of(&without_token(&[]));
        assert!(said(&problems, "GITHUB_TOKEN is required"), "{problems:?}");
        assert!(problems[0].contains("GITHUB_APP_ID"), "{problems:?}");
        // Both, and a token with a part of an App: the same refusal.
        let mut both = full_app();
        both.push(("GITHUB_TOKEN", "ghp_secret".to_owned()));
        for extra in [
            both,
            vec![
                ("GITHUB_TOKEN", "ghp_secret".to_owned()),
                ("GITHUB_APP_ID", "1".to_owned()),
            ],
        ] {
            let problems = problems_of(&without_token(&extra));
            assert!(
                said(&problems, "GITHUB_TOKEN and the GITHUB_APP_*"),
                "{problems:?}"
            );
            assert!(
                problems.iter().all(|p| !p.contains("ghp_secret")),
                "{problems:?}"
            );
        }
        // A part of an App: everything that is missing, in one report, with the other problems.
        let mut vars = without_token(&[
            ("GITHUB_APP_ID", "1".to_owned()),
            ("GITHUB_API_URL", "garbage".to_owned()),
        ]);
        let problems = problems_of(&vars);
        for name in [
            "GITHUB_APP_INSTALLATION_ID (one installation) or GITHUB_APP_OWNERS",
            "GITHUB_APP_PRIVATE_KEY_PATH (a file)",
            "GITHUB_API_URL",
        ] {
            assert!(said(&problems, name), "{name}: {problems:?}");
        }
        vars.remove("GITHUB_APP_ID");
        vars.insert("GITHUB_APP_INSTALLATION_ID".into(), "7".into());
        let problems = problems_of(&vars);
        assert!(said(&problems, "GITHUB_APP_ID is required"), "{problems:?}");
        // The installation id is a positive integer.
        for bad in ["abc", "0", "-5", "1.5", "12 34"] {
            let mut extra = full_app();
            extra[1].1 = bad.to_owned();
            let problems = problems_of(&without_token(&extra));
            assert!(
                said(
                    &problems,
                    "GITHUB_APP_INSTALLATION_ID must be a positive integer"
                ),
                "{bad}: {problems:?}"
            );
        }
        // One key source.
        let mut extra = full_app();
        extra.push(("GITHUB_APP_PRIVATE_KEY", key.pkcs8_pem.clone()));
        let problems = problems_of(&without_token(&extra));
        assert!(
            said(
                &problems,
                "GITHUB_APP_PRIVATE_KEY_PATH and GITHUB_APP_PRIVATE_KEY are both set"
            ),
            "{problems:?}"
        );
        assert!(
            problems.iter().all(|p| !p.contains("BEGIN")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_key_that_cannot_be_used_is_refused_at_startup_naming_the_variable_and_not_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            path.to_string_lossy().into_owned()
        };
        let ec = "-----BEGIN EC PRIVATE KEY-----\nTOPSECRETBODYofAnECkey\n-----END EC PRIVATE KEY-----\n";
        let junk = "TOPSECRETnotAPemAtAll";
        let truncated = "-----BEGIN RSA PRIVATE KEY-----\nTOPSECRETtruncatedBody\n";
        let cases = [
            (
                "a missing file",
                (
                    "GITHUB_APP_PRIVATE_KEY_PATH",
                    dir.path().join("nope.pem").to_string_lossy().into_owned(),
                ),
                "GITHUB_APP_PRIVATE_KEY_PATH",
            ),
            (
                "a directory",
                (
                    "GITHUB_APP_PRIVATE_KEY_PATH",
                    dir.path().to_string_lossy().into_owned(),
                ),
                "GITHUB_APP_PRIVATE_KEY_PATH",
            ),
            (
                "an EC key",
                ("GITHUB_APP_PRIVATE_KEY_PATH", write("ec.pem", ec)),
                "GITHUB_APP_PRIVATE_KEY_PATH: the GitHub App's private key is not usable",
            ),
            (
                "junk in a file",
                ("GITHUB_APP_PRIVATE_KEY_PATH", write("junk.pem", junk)),
                "GITHUB_APP_PRIVATE_KEY_PATH: the GitHub App's private key is not usable",
            ),
            (
                "a truncated key",
                ("GITHUB_APP_PRIVATE_KEY_PATH", write("cut.pem", truncated)),
                "GITHUB_APP_PRIVATE_KEY_PATH: the GitHub App's private key is not usable",
            ),
            (
                "junk in the variable",
                ("GITHUB_APP_PRIVATE_KEY", junk.to_owned()),
                "GITHUB_APP_PRIVATE_KEY: the GitHub App's private key is not usable",
            ),
            (
                "an EC key in the variable",
                ("GITHUB_APP_PRIVATE_KEY", ec.replace('\n', "\\n")),
                "GITHUB_APP_PRIVATE_KEY: the GitHub App's private key is not usable",
            ),
        ];
        for (what, key_var, expected) in cases {
            let problems = problems_of(&without_token(&app_vars(key_var)));
            assert!(
                problems.iter().any(|p| p.starts_with(expected)),
                "{what}: {problems:?}"
            );
            let all = problems.join("\n");
            assert!(
                !all.contains("TOPSECRET"),
                "{what}: the key is not in the message: {all}"
            );
        }
    }

    #[test]
    fn a_control_plane_reads_no_github_variables_not_even_bad_ones() {
        let mut vars = without_token(&[
            ("ROLE", "control-plane".to_owned()),
            ("GITHUB_APP_ID", "1".to_owned()),
            ("GITHUB_APP_PRIVATE_KEY", "junk".to_owned()),
            ("GITHUB_TOKEN", "x".to_owned()),
        ]);
        assert!(parse_owned(&vars).is_ok());
        vars.insert("ROLE".into(), "worker".into());
        assert!(parse_owned(&vars).is_err(), "a worker does");
    }

    // ------------------------------------------------------ the removed devcontainer variables

    fn parse_dc(vars: &HashMap<&'static str, String>) -> Result<Config, ConfigError> {
        Config::from_lookup(|k| vars.get(k).cloned())
    }

    fn owned_full() -> HashMap<&'static str, String> {
        full().into_iter().map(|(k, v)| (k, v.to_owned())).collect()
    }

    /// ADR 0052's breaking-changes table: each removed variable is ignored, not refused, and each one
    /// that is set is listed by name so the process can warn about it.
    #[test]
    fn every_removed_devcontainer_variable_is_ignored_and_listed() {
        assert!(parse_dc(&owned_full()).unwrap().ignored.is_empty());
        let removed = [
            "DEVCONTAINER_DEFAULT_IMAGE",
            "DEVCONTAINER_NETWORK",
            "DEVCONTAINER_DEPLOYMENT_ID",
            "DEVCONTAINER_UP_TIMEOUT_SECS",
            "DEVCONTAINER_SETUP_TIMEOUT_SECS",
            "DEVCONTAINER_PREPULL",
            "DEVCONTAINER_CLI",
            "DEVCONTAINER_PODMAN",
            "DEVCONTAINER_CACHE_DIR",
            "CONTAINER_HOST",
        ];
        for name in removed {
            let mut vars = owned_full();
            vars.insert(name, "anything".into());
            let config =
                parse_dc(&vars).unwrap_or_else(|e| panic!("{name} is ignored, not refused: {e}"));
            assert_eq!(config.ignored, [name], "{name}");
        }
        // `DEVCONTAINER_RUNTIME` is read apart: every value but `podman` is ignored like the rest.
        let mut vars = owned_full();
        vars.insert("DEVCONTAINER_RUNTIME", "off".into());
        assert_eq!(parse_dc(&vars).unwrap().ignored, ["DEVCONTAINER_RUNTIME"]);
        // A blank value is unset.
        let mut vars = owned_full();
        vars.insert("DEVCONTAINER_RUNTIME", "  ".into());
        assert!(parse_dc(&vars).unwrap().ignored.is_empty());
    }

    /// ADR 0052 decision 2: a deployment that asked for Podman does not start and silently run its
    /// commands in this container. Exit 78, naming the variable and the ADR. Every role refuses: the
    /// deployment is one configuration.
    #[test]
    fn podman_is_refused_naming_adr_0052() {
        for role in ["all", "worker", "control-plane"] {
            let mut vars = owned_full();
            vars.insert("ROLE", role.into());
            vars.insert("DEVCONTAINER_RUNTIME", " Podman ".into());
            vars.insert("CONTAINER_HOST", "unix:///run/podman/podman.sock".into());
            let error =
                parse_dc(&vars).expect_err("a deployment that asked for Podman does not start");
            let all = error.problems.join("\n");
            assert!(all.contains("DEVCONTAINER_RUNTIME=podman"), "{role}: {all}");
            assert!(all.contains("ADR 0052"), "{role}: {all}");
            assert!(!all.contains("  "), "{role}: no runs of spaces: {all}");
            assert_eq!(
                crate::exit_code(&anyhow::Error::from(error)),
                crate::exit::EX_CONFIG,
                "{role}: exit 78"
            );
        }
    }

    /// ADR 0038: the three variables of the coder's OpenCode are not read, not checked and not
    /// refused; each one that is set is listed, by name, so the process can warn.
    #[test]
    fn the_removed_opencode_variables_are_ignored_and_listed() {
        let mut vars = owned_full();
        assert!(parse_dc(&vars).unwrap().ignored.is_empty());
        vars.insert("OPENCODE_MODEL", "coder-large".into());
        vars.insert("OPENCODE_COMMAND", "opencode acp".into());
        vars.insert("OPENCODE_BINARY", "/no/such/file".into());
        let config = parse_dc(&vars).expect("a removed variable is not a failure");
        assert_eq!(
            config.ignored,
            ["OPENCODE_MODEL", "OPENCODE_COMMAND", "OPENCODE_BINARY"]
        );
        // Every role: a control plane lists them too, and a blank value is unset.
        vars.insert("ROLE", "control-plane".into());
        vars.insert("OPENCODE_MODEL", "  ".into());
        assert_eq!(
            parse_dc(&vars).unwrap().ignored,
            ["OPENCODE_COMMAND", "OPENCODE_BINARY"]
        );
        // Only the names: nothing of a value is in the debug output.
        vars.insert("OPENCODE_COMMAND", "SECRETVALUE acp".into());
        assert!(!format!("{:?}", parse_dc(&vars).unwrap()).contains("SECRETVALUE"));
    }

    // ----- RUN_ENVIRONMENT=kubernetes ------------------------------------------------------------

    fn kubernetes_vars(dir: &std::path::Path) -> HashMap<&'static str, String> {
        let template = dir.join("pod.yaml");
        std::fs::write(&template, "spec: {containers: []}\n").unwrap();
        let mut vars = owned_full();
        vars.insert("RUN_ENVIRONMENT", "kubernetes".into());
        vars.insert(
            "RUN_POD_TEMPLATE_FILE",
            template.to_string_lossy().into_owned(),
        );
        vars.insert("RUN_POD_NAMESPACE", "coder-ns".into());
        vars.insert("RUN_POD_INSTANCE", "coder".into());
        vars
    }

    fn kube_problems(vars: &HashMap<&'static str, String>) -> Vec<String> {
        parse_dc(vars).expect_err("invalid").problems
    }

    #[test]
    fn the_run_environment_is_local_unless_kubernetes_is_asked_for() {
        let worker = parse_dc(&owned_full()).unwrap().worker.unwrap();
        assert!(matches!(worker.run_environment, RunEnvironment::Local));
        let mut vars = owned_full();
        vars.insert("RUN_ENVIRONMENT", " Local ".into());
        // The run pod variables of a local deployment are not read, so not validated.
        vars.insert("RUN_POD_IDLE_SECS", "not a number".into());
        assert!(matches!(
            parse_dc(&vars).unwrap().worker.unwrap().run_environment,
            RunEnvironment::Local
        ));
    }

    #[test]
    fn kubernetes_reads_the_run_pod_variables_with_their_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let worker = parse_dc(&kubernetes_vars(dir.path()))
            .unwrap()
            .worker
            .unwrap();
        let RunEnvironment::Kubernetes(pods) = worker.run_environment else {
            panic!("kubernetes was asked for");
        };
        assert_eq!(pods.template_file, dir.path().join("pod.yaml"));
        assert_eq!(pods.namespace, "coder-ns");
        assert_eq!(pods.instance, "coder");
        assert_eq!(pods.container, "run");
        assert_eq!(pods.exec_binary, PathBuf::from("adam-kube-exec"));
        assert_eq!(pods.ready_timeout, Duration::from_secs(300));
        assert_eq!(pods.idle, Some(Duration::from_secs(900)));
        assert_eq!(pods.wait, Duration::from_secs(600));
        assert!(pods.repository_images.is_empty(), "none allowed by default");
        assert_eq!(pods.workspace_image, None, "no workspace image by default");
        // A pod is waited for (a slot) and then made ready.
        assert_eq!(
            RunEnvironment::Kubernetes(pods.clone()).start_bound(),
            Duration::from_secs(900)
        );
        assert_eq!(RunEnvironment::Local.start_bound(), Duration::ZERO);
        // A deployment that allows a repository image adds the time of the repository's setup.
        let mut with_images = pods.clone();
        with_images.repository_images = vec!["ghcr.io/acme/".to_owned()];
        assert_eq!(
            RunEnvironment::Kubernetes(with_images).start_bound(),
            RunEnvironment::Kubernetes(pods.clone()).start_bound()
                + adam_workspace::devcontainer::LIFECYCLE_TIMEOUT
        );
        // The settings of the environment.
        let settings = pods.settings("coder-0");
        assert_eq!(settings.namespace, "coder-ns");
        assert_eq!(settings.instance, "coder");
        assert_eq!(settings.worker, "coder-0");
        assert_eq!(settings.idle, Some(Duration::from_secs(900)));
        assert!(settings.repository_images.is_empty());
        assert_eq!(settings.workspace_image, None);
    }

    /// ADR 0052 slice 7b: the workspace image is pinned by digest, and a value that is not one is a
    /// startup problem (exit 78) that names the variable.
    #[test]
    fn the_workspace_image_must_be_pinned_by_digest() {
        let dir = tempfile::tempdir().unwrap();
        let good = format!("ghcr.io/acme/ws@sha256:{}", "ab".repeat(32));
        let mut vars = kubernetes_vars(dir.path());
        vars.insert("RUN_POD_WORKSPACE_IMAGE", format!("  {good}  "));
        let RunEnvironment::Kubernetes(pods) =
            parse_dc(&vars).unwrap().worker.unwrap().run_environment
        else {
            panic!("kubernetes was asked for");
        };
        assert_eq!(pods.workspace_image.as_deref(), Some(good.as_str()));
        assert_eq!(
            pods.settings("coder-0").workspace_image.as_deref(),
            Some(good.as_str())
        );
        // Empty is unset.
        vars.insert("RUN_POD_WORKSPACE_IMAGE", "  ".into());
        let RunEnvironment::Kubernetes(pods) =
            parse_dc(&vars).unwrap().worker.unwrap().run_environment
        else {
            panic!("kubernetes was asked for");
        };
        assert_eq!(pods.workspace_image, None);
        for bad in [
            "ghcr.io/acme/ws",
            "ghcr.io/acme/ws:latest",
            "ghcr.io/acme/ws@sha256:abc",
            "ghcr.io/acme/ws@sha256:ABCDEF",
        ] {
            vars.insert("RUN_POD_WORKSPACE_IMAGE", bad.into());
            let problems = kube_problems(&vars);
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains("RUN_POD_WORKSPACE_IMAGE") && p.contains(bad)),
                "{bad}: {problems:?}"
            );
        }
    }

    #[test]
    fn the_cpu_guard_is_off_by_default_and_then_its_numbers_are_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = kubernetes_vars(dir.path());
        let RunEnvironment::Kubernetes(pods) =
            parse_dc(&vars).unwrap().worker.unwrap().run_environment
        else {
            panic!("kubernetes was asked for");
        };
        assert_eq!(pods.cpu_guard, None);
        assert_eq!(pods.settings("w").cpu_guard, None);
        // Off: a bad number is not a problem.
        vars.insert("RUN_POD_CPU_GUARD_QUIET_SECS", "soon".into());
        vars.insert("RUN_POD_CPU_GUARD", "false".into());
        assert!(parse_dc(&vars).is_ok());
    }

    fn guard_of(vars: &HashMap<&'static str, String>) -> adam_env_kubernetes::GuardSettings {
        let RunEnvironment::Kubernetes(pods) =
            parse_dc(vars).unwrap().worker.unwrap().run_environment
        else {
            panic!("kubernetes was asked for");
        };
        pods.cpu_guard.expect("the guard is on")
    }

    #[test]
    fn the_cpu_guard_on_defaults_to_stop_with_the_designs_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = kubernetes_vars(dir.path());
        vars.insert("RUN_POD_CPU_GUARD", "true".into());
        let guard = guard_of(&vars);
        assert_eq!(guard.action, adam_env_kubernetes::GuardAction::Stop);
        assert_eq!(guard.thresholds, adam_env_kubernetes::Thresholds::default());
        assert_eq!(guard.thresholds.warn, None);

        vars.insert("RUN_POD_CPU_GUARD_ACTION", " Flag ".into());
        vars.insert("RUN_POD_CPU_GUARD_SOURCE", "metrics-api".into());
        vars.insert("RUN_POD_CPU_GUARD_SAMPLE_SECS", "60".into());
        vars.insert("RUN_POD_CPU_GUARD_HIGH_FRACTION", "0.9".into());
        vars.insert("RUN_POD_CPU_GUARD_QUIET_SECS", "120".into());
        vars.insert("RUN_POD_CPU_GUARD_SUSTAINED_SECS", "900".into());
        vars.insert("RUN_POD_CPU_GUARD_WARMUP_SECS", "0".into());
        vars.insert("RUN_POD_CPU_GUARD_WARN_SECS", "3600".into());
        let guard = guard_of(&vars);
        assert_eq!(guard.action, adam_env_kubernetes::GuardAction::Flag);
        let t = guard.thresholds;
        assert_eq!(t.sample, Duration::from_secs(60));
        assert!((t.high_fraction - 0.9).abs() < 1e-9);
        assert_eq!(t.quiet, Duration::from_secs(120));
        assert_eq!(t.sustained, Duration::from_secs(900));
        assert_eq!(t.warmup, Duration::ZERO);
        assert_eq!(t.warn, Some(Duration::from_secs(3600)));
    }

    #[test]
    fn a_cpu_guard_out_of_bounds_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        for (name, value, needle) in [
            ("RUN_POD_CPU_GUARD_SAMPLE_SECS", "5", "sampleSecs"),
            ("RUN_POD_CPU_GUARD_HIGH_FRACTION", "0.2", "highFraction"),
            ("RUN_POD_CPU_GUARD_HIGH_FRACTION", "nan", "highFraction"),
            ("RUN_POD_CPU_GUARD_QUIET_SECS", "10", "quietSecs"),
            ("RUN_POD_CPU_GUARD_SUSTAINED_SECS", "60", "sustainedSecs"),
            ("RUN_POD_CPU_GUARD_WARMUP_SECS", "5000", "warmupSecs"),
            ("RUN_POD_CPU_GUARD_WARN_SECS", "100", "warnSecs"),
            (
                "RUN_POD_CPU_GUARD_ACTION",
                "kill",
                "RUN_POD_CPU_GUARD_ACTION",
            ),
            (
                "RUN_POD_CPU_GUARD_SOURCE",
                "cgroup",
                "RUN_POD_CPU_GUARD_SOURCE",
            ),
            (
                "RUN_POD_CPU_GUARD_QUIET_SECS",
                "soon",
                "RUN_POD_CPU_GUARD_QUIET_SECS",
            ),
            ("RUN_POD_CPU_GUARD", "maybe", "RUN_POD_CPU_GUARD"),
        ] {
            let mut vars = kubernetes_vars(dir.path());
            vars.insert("RUN_POD_CPU_GUARD", "true".into());
            vars.insert(name, value.into());
            let problems = kube_problems(&vars);
            assert!(
                problems.iter().any(|p| p.contains(needle)),
                "{name}={value}: {problems:?}"
            );
        }
    }

    #[test]
    fn stop_needs_the_quiet_time_to_fit_in_the_sustained_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = kubernetes_vars(dir.path());
        vars.insert("RUN_POD_CPU_GUARD", "true".into());
        vars.insert("RUN_POD_CPU_GUARD_QUIET_SECS", "900".into());
        vars.insert("RUN_POD_CPU_GUARD_SUSTAINED_SECS", "600".into());
        let problems = kube_problems(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("quietSecs must not be larger")),
            "{problems:?}"
        );
        // `flag` is not held to it.
        vars.insert("RUN_POD_CPU_GUARD_ACTION", "flag".into());
        assert_eq!(
            guard_of(&vars).action,
            adam_env_kubernetes::GuardAction::Flag
        );
    }

    #[test]
    fn every_run_pod_variable_can_be_set() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = kubernetes_vars(dir.path());
        vars.insert("RUN_POD_CONTAINER", "work".into());
        vars.insert("RUN_POD_EXEC_BINARY", "/usr/local/bin/kx".into());
        vars.insert("RUN_POD_READY_TIMEOUT_SECS", "600".into());
        vars.insert("RUN_POD_IDLE_SECS", "0".into());
        vars.insert("RUN_POD_WAIT_SECS", "30".into());
        vars.insert(
            "RUN_POD_REPOSITORY_IMAGES",
            " ghcr.io/acme/,registry.example:5000/team/ ghcr.io/acme/ ".into(),
        );
        let RunEnvironment::Kubernetes(pods) =
            parse_dc(&vars).unwrap().worker.unwrap().run_environment
        else {
            panic!("kubernetes was asked for");
        };
        assert_eq!(pods.container, "work");
        assert_eq!(pods.exec_binary, PathBuf::from("/usr/local/bin/kx"));
        assert_eq!(pods.ready_timeout, Duration::from_secs(600));
        assert_eq!(pods.idle, None, "0 keeps a pod until its run ends");
        assert_eq!(pods.wait, Duration::from_secs(30));
        assert_eq!(
            pods.repository_images,
            ["ghcr.io/acme/", "registry.example:5000/team/"],
            "trimmed, split on commas and spaces, once each"
        );
        assert_eq!(
            pods.settings("coder-0").repository_images,
            ["ghcr.io/acme/", "registry.example:5000/team/"]
        );
    }

    #[test]
    fn a_repository_image_prefix_must_name_a_path_or_a_tag() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [
            "ghcr.io",
            "ghcr.io/acme",
            "*",
            "${OWNER}/x/",
            "ghcr.io/acme/*",
        ] {
            let mut vars = kubernetes_vars(dir.path());
            vars.insert("RUN_POD_REPOSITORY_IMAGES", bad.into());
            let problems = kube_problems(&vars);
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains("RUN_POD_REPOSITORY_IMAGES") && p.contains(bad)),
                "{bad}: {problems:?}"
            );
        }
        // A tag or a digest prefix is one: it pins the repository, not a look-alike.
        for good in [
            "ghcr.io/acme/",
            "ghcr.io/acme/tool:",
            "ghcr.io/acme/tool@sha256:",
        ] {
            let mut vars = kubernetes_vars(dir.path());
            vars.insert("RUN_POD_REPOSITORY_IMAGES", good.into());
            let parsed = parse_dc(&vars).unwrap_or_else(|e| panic!("{good}: {:?}", e.problems));
            let RunEnvironment::Kubernetes(pods) = parsed.worker.unwrap().run_environment else {
                panic!("{good}: kubernetes was asked for");
            };
            assert_eq!(pods.repository_images, [good]);
        }
    }

    /// `MAX_ACCESS_TIER` caps the tiers a person may pick: `auto` unless the deployment says more
    /// (`bypass` is its opt-in), and every role reads it, the control plane first.
    #[test]
    fn the_cap_of_the_access_tiers_is_auto_unless_the_deployment_says_otherwise() {
        assert_eq!(parse(&full()).unwrap().max_access_tier, AccessTier::Auto);
        for tier in AccessTier::ALL {
            let mut vars = full();
            vars.insert("MAX_ACCESS_TIER", tier.as_str());
            assert_eq!(parse(&vars).unwrap().max_access_tier, tier);
            // The control plane reads it too, with nothing of a worker's.
            vars.insert("ROLE", "control-plane");
            let c = parse(&vars).unwrap();
            assert!(c.worker.is_none());
            assert_eq!(c.max_access_tier, tier);
        }
        // Blank is unset; anything but one of the four words, exactly, is a problem that names it.
        let mut vars = full();
        vars.insert("MAX_ACCESS_TIER", "  ");
        assert_eq!(parse(&vars).unwrap().max_access_tier, AccessTier::Auto);
        for bad in ["root", "Bypass", "all", "3"] {
            let mut vars = full();
            vars.insert("MAX_ACCESS_TIER", bad);
            let e = parse(&vars).unwrap_err();
            assert!(
                e.problems
                    .iter()
                    .any(|p| p.starts_with("MAX_ACCESS_TIER") && p.contains(&format!("{bad:?}"))),
                "{bad}: {e}"
            );
        }
    }

    /// `GITHUB_APP_OWNERS=*` is every account the App is installed on, which anyone may add: it does
    /// not make `create_repository` available for all of them by default. A pin or a list does.
    #[test]
    fn only_an_app_that_names_its_accounts_creates_for_them_by_default() {
        let dir = tempfile::tempdir().unwrap();
        for (owners, names) in [("acme", true), ("acme, other", true), ("*", false)] {
            let c = parse_owned(&without_token(&owners_vars(owners, dir.path()))).unwrap();
            assert_eq!(
                c.worker.unwrap().github.names_its_accounts(),
                names,
                "{owners}"
            );
        }
        let file = dir.path().join("app.pem");
        std::fs::write(&file, &TestAppKey::generate().pkcs1_pem).unwrap();
        let pinned = app_vars((
            "GITHUB_APP_PRIVATE_KEY_PATH",
            file.to_string_lossy().into_owned(),
        ));
        let c = parse_owned(&without_token(&pinned)).unwrap();
        assert!(c.worker.unwrap().github.names_its_accounts());
        // A token has no list of accounts.
        assert!(
            !parse(&full())
                .unwrap()
                .worker
                .unwrap()
                .github
                .names_its_accounts()
        );
    }

    /// Where the commands of a run run decides whether they can read the App's key: in this
    /// container, as the user that holds it, they can; with a token there is no key.
    #[test]
    fn commands_in_this_container_can_read_the_key_of_a_github_app() {
        let dir = tempfile::tempdir().unwrap();
        let app = parse_owned(&without_token(&owners_vars("acme", dir.path()))).unwrap();
        let app = app.worker.unwrap();
        assert!(matches!(app.run_environment, RunEnvironment::Local));
        assert!(app.commands_can_read_the_app_key());
        assert!(
            !parse(&full())
                .unwrap()
                .worker
                .unwrap()
                .commands_can_read_the_app_key(),
            "a token is in the environment, which the commands do not get"
        );
        // A key given inline is in the environment, which the commands do not get either.
        let key = TestAppKey::generate();
        let mut inline = without_token(&[
            ("GITHUB_APP_ID", "12345".to_owned()),
            ("GITHUB_APP_OWNERS", "acme".to_owned()),
            ("GITHUB_APP_PRIVATE_KEY", key.pkcs8_pem.clone()),
        ]);
        inline.remove("GITHUB_TOKEN");
        let inline = parse_owned(&inline).unwrap().worker.unwrap();
        assert!(!inline.commands_can_read_the_app_key());
    }

    // ----- ALLOW_COMMANDS_NEXT_TO_SECRETS ---------------------------------------------------------

    /// An App with its key in a file under `dir` and the commands in this container, as the
    /// default deployment of the chart was: the combination the coder refuses unless it is accepted.
    fn app_key_file_next_to_local_commands(dir: &std::path::Path) -> HashMap<String, String> {
        let mut vars = without_token(&owners_vars("acme", dir));
        vars.remove("ALLOW_COMMANDS_NEXT_TO_SECRETS");
        vars
    }

    fn is_the_refusal(problem: &str) -> bool {
        problem.starts_with("refusing to start with the GitHub App's private key in a file")
    }

    /// The default is the safe deployment: a key a command can read is a configuration error (exit
    /// 78) that says why and names every way out, and the deployment accepts the risk by name.
    #[test]
    fn an_app_key_file_next_to_local_commands_is_refused_unless_it_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let vars = app_key_file_next_to_local_commands(dir.path());
        let error = parse_owned(&vars).expect_err("refused by default");
        let refusals: Vec<&String> = error
            .problems
            .iter()
            .filter(|p| is_the_refusal(p))
            .collect();
        assert_eq!(refusals.len(), 1, "{:?}", error.problems);
        assert_eq!(error.problems.len(), 1, "nothing else is wrong: {error}");
        let message = refusals[0];
        // Why, and which setting to change: each way out is named, with its value.
        for part in [
            "GITHUB_APP_PRIVATE_KEY_PATH",
            "RUN_ENVIRONMENT=local",
            "any access tier, a `plan` included",
            "RUN_ENVIRONMENT=kubernetes",
            "ALLOW_COMMANDS_NEXT_TO_SECRETS=true",
        ] {
            assert!(message.contains(part), "{part:?} missing from: {message}");
        }
        assert!(!message.contains("BEGIN"), "no key material: {message}");
        // A configuration error is exit code 78: a supervisor does not restart it.
        assert_eq!(
            crate::exit_code(&anyhow::Error::from(error)),
            crate::exit::EX_CONFIG
        );

        // Accepted, in the forms every flag of the coder is read in: it starts, as before, and the
        // worker still knows that the commands can read the key (`serve` logs a warning for it).
        for accepted in ["true", "TRUE", "True", "1"] {
            let mut vars = app_key_file_next_to_local_commands(dir.path());
            vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS".into(), accepted.to_owned());
            let worker = parse_owned(&vars)
                .unwrap_or_else(|e| panic!("{accepted:?}: {e}"))
                .worker
                .unwrap();
            assert!(worker.allow_commands_next_to_secrets, "{accepted:?}");
            assert!(worker.commands_can_read_the_app_key(), "{accepted:?}");
        }
        // Said as no, or not said: refused.
        for declined in ["false", "FALSE", "0"] {
            let mut vars = app_key_file_next_to_local_commands(dir.path());
            vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS".into(), declined.to_owned());
            let problems = problems_of(&vars);
            assert!(problems.iter().any(|p| is_the_refusal(p)), "{declined}");
        }
        // A blank value is no value.
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS".into(), "  ".into());
        assert!(problems_of(&vars).iter().any(|p| is_the_refusal(p)));
    }

    /// Where the commands do not run next to the key, or there is no key file to read, nothing is
    /// refused and nothing needs to be accepted: the deployments that are safe start as before.
    #[test]
    fn the_deployments_where_a_command_cannot_read_the_key_start_without_the_override() {
        let dir = tempfile::tempdir().unwrap();

        // Run pods: the commands run in a pod that has no such file.
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        let template = dir.path().join("pod.yaml");
        std::fs::write(&template, "spec: {containers: []}\n").unwrap();
        vars.extend([
            ("RUN_ENVIRONMENT".to_owned(), "kubernetes".to_owned()),
            (
                "RUN_POD_TEMPLATE_FILE".to_owned(),
                template.to_string_lossy().into_owned(),
            ),
            ("RUN_POD_NAMESPACE".to_owned(), "coder-ns".to_owned()),
            ("RUN_POD_INSTANCE".to_owned(), "coder".to_owned()),
        ]);
        let worker = parse_owned(&vars).unwrap().worker.unwrap();
        assert!(matches!(
            worker.run_environment,
            RunEnvironment::Kubernetes(_)
        ));
        assert!(!worker.commands_can_read_the_app_key());
        assert!(!worker.allow_commands_next_to_secrets);

        // A key given inline is not a file: nothing is refused.
        let key = TestAppKey::generate();
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.remove("GITHUB_APP_PRIVATE_KEY_PATH");
        vars.insert("GITHUB_APP_PRIVATE_KEY".into(), key.pkcs8_pem.clone());
        let worker = parse_owned(&vars).unwrap().worker.unwrap();
        assert!(!worker.commands_can_read_the_app_key());

        // A token has no key file.
        assert!(parse(&full()).is_ok());

        // A control plane runs no commands and holds no key: it reads none of this.
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.insert("ROLE".into(), "control-plane".into());
        vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS".into(), "perhaps".into());
        assert!(parse_owned(&vars).unwrap().worker.is_none());
    }

    /// A value that is neither `true` nor `false` is a configuration error naming the variable, and
    /// it is the only one reported for it: the refusal depends on a value nobody can read yet.
    #[test]
    fn a_value_of_the_override_that_is_not_a_boolean_is_a_configuration_error() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["yes", "on", "enabled", "2"] {
            let mut vars = app_key_file_next_to_local_commands(dir.path());
            vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS".into(), bad.to_owned());
            let error = parse_owned(&vars).expect_err(bad);
            assert_eq!(error.problems.len(), 1, "{bad}: {:?}", error.problems);
            assert!(
                error.problems[0]
                    .starts_with("ALLOW_COMMANDS_NEXT_TO_SECRETS must be true or false")
                    && error.problems[0].contains(&format!("{bad:?}")),
                "{bad}: {:?}",
                error.problems
            );
            assert_eq!(
                crate::exit_code(&anyhow::Error::from(error)),
                crate::exit::EX_CONFIG,
                "{bad}"
            );
        }
        // Read, and so checked, wherever a worker is: a token deployment with a bad value is wrong too.
        let mut vars = owned_full();
        vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS", "yes".into());
        assert!(
            kube_problems(&vars)
                .iter()
                .any(|p| p.starts_with("ALLOW_COMMANDS_NEXT_TO_SECRETS"))
        );
        // Accepting what nothing needs accepted is harmless.
        let mut vars = owned_full();
        vars.insert("ALLOW_COMMANDS_NEXT_TO_SECRETS", "true".into());
        assert!(
            parse_dc(&vars)
                .unwrap()
                .worker
                .unwrap()
                .allow_commands_next_to_secrets
        );
    }

    /// The refusal is one problem among the others: a deployment is fixed in one round trip. And it
    /// is not added when where the commands run is itself wrong (`Local` is then a placeholder).
    #[test]
    fn the_refusal_is_reported_with_the_other_problems_and_never_on_a_guess() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.insert("WORKERS".into(), "none".into());
        let problems = problems_of(&vars);
        assert!(problems.iter().any(|p| is_the_refusal(p)), "{problems:?}");
        assert!(
            problems.iter().any(|p| p.starts_with("WORKERS")),
            "{problems:?}"
        );

        // RUN_ENVIRONMENT=kubernetes without its template: the run pod variable is the problem, not
        // the key (the commands would not run here).
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.insert("RUN_ENVIRONMENT".into(), "kubernetes".into());
        vars.insert("RUN_POD_NAMESPACE".into(), "coder-ns".into());
        vars.insert("RUN_POD_INSTANCE".into(), "coder".into());
        let problems = problems_of(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("RUN_POD_TEMPLATE_FILE is required")),
            "{problems:?}"
        );
        assert!(!problems.iter().any(|p| is_the_refusal(p)), "{problems:?}");
        let mut vars = app_key_file_next_to_local_commands(dir.path());
        vars.insert("RUN_ENVIRONMENT".into(), "docker".into());
        let problems = problems_of(&vars);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("must be local or kubernetes"),
            "{problems:?}"
        );
    }
}
