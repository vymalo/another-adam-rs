# Environment variables: the coder

One part of the [environment variables](../environment.md) reference.

## The coder (`ADAM_PROFILE=coder`)

The settings below belong to the `coder` profile of `adam-agent`. Set under the default profile, `chat`, any of them is exit 78, naming the variable (`GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL` apart, which other programs read too).

| Variable | Meaning | Default |
|---|---|---|
| `GITHUB_TOKEN` | push and pull request token, sent only to `ALLOWED_REPO_HOSTS`. Unset in App mode | one of this or the App's |
| `GITHUB_APP_ID` | App mode: the App's id (the JWT's `iss`) | required in App mode |
| `GITHUB_APP_INSTALLATION_ID` | **pins** the App to one installation | this or `GITHUB_APP_OWNERS`, exactly one |
| `GITHUB_APP_OWNERS` | no pin: the accounts the App may act for (comma or space list, or `*`); the installation of each owner is found with the JWT | as above |
| `GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_APP_PRIVATE_KEY` | the App's PEM key, a file or inline; exactly one; parsed at startup | one required in App mode |
| `ALLOW_COMMANDS_NEXT_TO_SECRETS` | roles that run workers: `true` accepts, `false` refuses at startup (**exit 78**), a GitHub App whose key is a **file** (`GITHUB_APP_PRIVATE_KEY_PATH`) while the commands of a run run in the coder's own container (`RUN_ENVIRONMENT=local`): a command can read the key, mint installation tokens and act as the App at any access tier. Accepted, the coder still logs a warning. Not needed with `RUN_ENVIRONMENT=kubernetes`, an inline key or a token. `true`/`1`/`false`/`0`; anything else is exit 78. [Upgrade note](../../how-to/deploy-the-coder.md#upgrading-an-app-deployment) | `false` |
| `ALLOWED_REPO_HOSTS` | hosts repositories may live on (`name` or `name:port`); the token is scoped to them; the first is what `owner/name` means | `github.com` |
| `GITHUB_API_URL` | GitHub REST API root (Enterprise: `https://<host>/api/v3`) | `https://api.github.com` |
| `GITHUB_MCP_URL` | origin of the GitHub MCP server (the sidecar); no credentials | `http://127.0.0.1:8082` |
| `CREATE_REPO_OWNERS` | owners `create_repository` may create for, after the person agrees (not under the `bypass` access tier). A list restricts to exactly these. Empty: a GitHub App that names its accounts (a pin, or `GITHUB_APP_OWNERS` as a list, **not** `*`) creates for them, a token creates nothing (the tool is off) | empty |
| `MAX_ACCESS_TIER` | the highest access tier a person may pick for a message: `plan`, `edits`, `auto` or `bypass`. The card lists the tiers up to it, a higher one is refused, the tools check it again. `bypass` (rename and delete repositories, no consent form) is opt-in. Read by every role; a word that is not a tier is exit 78 | `auto` |
| `ALLOW_LOCAL_REPOS` | accept local paths, `file://`, plain `http://`; development and tests only | `false` |
| `WORKSPACE_ROOT` | mirrors, run workspaces, run notes. With `PERSON_MODE` `optional` or `required` the mirrors are `git/p-<label>/<host>/<owner>/<repo>.git`, one for each verified person (the label is a hash of the pseudonym, not the pseudonym), and a run with no verified person makes none and is refused; with `off` they are `git/<host>/<owner>/<repo>.git`, shared by every run. See [a mirror for each person](../../../crates/adam-workspace/docs/a-mirror-for-each-person.md#a-mirror-for-each-person) | `/work` |
| `GIT_SANDBOX_SOCKET` | the Unix socket of an `adam-git-sandbox` server (an absolute path; a relative one is exit 78). When it is set, the `git` commands that carry **no credential** (`status`, `add`, `diff`, `commit` and its plumbing, `worktree`, `config`, the `apply` of a patch, ...) run **there**, where no secret is readable, instead of in the coder's container; `fetch`, `push` and `ls-remote` stay in the coder, on the bare mirror, after its configuration has been put back to what the workspace writes (a key it did not write is removed). The sandbox's container must mount `WORKSPACE_ROOT` at the same path. A sandbox that cannot be reached makes those commands fail (retried as a transient failure): **they are never run in the coder's container instead**. The chart sets it, to the socket of its `git-sandbox` container, whenever `runPods.enabled` is on ([the chart's section](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox)). Unset (the default, local mode, run pods off): git runs in the coder's container, which is **not** protected from the repositories a run controls ([the git sandbox](../../../crates/adam-git-sandbox/README.md)) | unset |
| `WORKSPACE_PLACEMENT` | `shared`, `affinity` or `isolated` ([placement](../workspace-and-environments.md#placement-which-worker-holds-a-runs-files)) | `shared` |
| `WORKSPACE_SWEEP_SECS` | how often the janitor removes finished runs' workspaces; `0` is off | `300` |
| `MIRROR_IDLE_TTL` | days a mirror may go unused before the janitor removes it (never one with a worktree on it, a lock held or an unpushed `agent/*` commit); `0` is off ([mirrors](https://github.com/vymalo/another-adam-rs/blob/main/.agents/docs/reference/person-mirrors.md#the-sweep-of-idle-mirrors)) | `0` |
| `SCRATCH_IDLE_DAYS` | the idle time of a conversation: days after its last task before the janitor removes its images. A scratch project is never removed, it holds unpushed work ([thread-long scratch](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#a-runs-workspace)) | `7` |
| `MAX_CHECK_CYCLES` | failed `run_checks` in a repository before the agent must stop | `3` |
| `SCRATCH_CHECK_CYCLES` | the same for a scratch project, counted apart | `5` |
| `CHECK_TIMEOUT_SECS`, `CHECK_OUTPUT_TAIL_BYTES` | limits of one `run_checks`, `run_command` or `run`: the time limit is also the most a call's `timeout` may ask for (a larger one is an error); an output over the size is shown as head and tail, the whole kept for `read_output`. The size also bounds an **MCP server's result**: a longer one is kept and shown as a first page within it (ADR 0090; it was 64 KiB). A folder agent served by `adam-agent` has 16 KiB. Whether a command that succeeds shows its output is **no variable**: it is the call's `output`, else the root agent file's `limits.output`, else the tool's own default ([agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#agent-and-subagent-files-instructionsmd-subagentsmd-agentmd), ADR 0090 slice T3) | `900`, `16384` |
| `BACKGROUND_COMMANDS_MAX` | commands of one run that keep running (`start_command`) at once, 1 to 16; `0` is refused: exit 78 naming the variable | `4` |
| `BACKGROUND_COMMAND_MAX_SECS` | how long such a command may run before it is stopped, 60 to 86400; `0` is refused (exit 78) | `3600` |
| `BACKGROUND_SWEEP_SECS` | how often the sweep of each worker looks at the commands it holds: it stops those of a run that is over (a cancel never calls the agent, so this is how long its commands can outlive it), carries out a stop another worker asked for (within one sweep), and writes the **beat** of the others. A record whose beat is older than the larger of three sweeps and 60 s is a dead worker's: set the same value on every worker, and keep the clocks of the workers within 60 s. 1 to 3600; `0` is refused (exit 78) | `15` |
| `LANGUAGE_SERVERS` | `on` offers `file_diagnostics`, `find_definition` and `find_references` (a language server of the run's environment, kept between calls: [The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers)); `off` removes the three tools from the set; anything else is refused: exit 78 naming the variable. Chart: `config.languageServers` | `on` |
| `LANGUAGE_SERVER_IDLE_SECS` | how long a language server that no call uses is kept before it is stopped, 30 to 86400; `0` is refused (exit 78) | `600` |
| `LANGUAGE_SERVERS_MAX` | the most language servers this worker holds at once, for all its runs: the least recently used one that is not working is stopped for the next, and when every one is working the call says so. 1 to 32; `0` is refused (exit 78) | `4` |
| `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL` | identity of the commits | `adam-coder`, `adam-coder@users.noreply.github.com` |
| `PR_DRAFT` | open pull requests as drafts | `false` |

## Where a run's processes run (`ADAM_PROFILE=coder`)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_ENVIRONMENT` | `local` (this container: on a desktop, the person's own work sandbox) or `kubernetes` (a pod for each run). With a GitHub App key file, `local` needs `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` (above) | `local` |
| `RUN_POD_TEMPLATE_FILE` | with `kubernetes`: the Pod every run pod is made from (the chart's ConfigMap). Its run container's `resources.requests` are also the shape a command's time is weighted by in the task's `sandbox` usage (ADR 0043); a request that is not a Kubernetes quantity stops the start | required |
| `RUN_POD_NAMESPACE` | the namespace of run pods | the ServiceAccount's namespace |
| `RUN_POD_INSTANCE` | the release's `app.kubernetes.io/instance`, which finds this deployment's pods | required |
| `RUN_POD_CONTAINER` | the template container commands run in | `run` |
| `RUN_POD_EXEC_BINARY` | the program that runs a command in a pod | `adam-kube-exec` |
| `RUN_POD_READY_TIMEOUT_SECS` | how long a pod may take to be ready | `300` (chart: `600`) |
| `RUN_POD_IDLE_SECS` | idle time before a pod is deleted; `0` keeps it until the run ends | `900` |
| `RUN_POD_WAIT_SECS` | how long a run retries for a pod the cluster cannot give now | `600` (chart: `1020`) |
| `RUN_POD_REPOSITORY_IMAGES` | with `kubernetes`: the image prefixes a repository's `devcontainer.json` may name for its run pod (`use_repository_environment`, ADR 0052), separated by commas or spaces. Each ends with `/` (a registry path such as `ghcr.io/acme/`) or `:` (a tag such as `ghcr.io/acme/tool:`), so that a bare host cannot admit a look-alike; no `*` and no `${...}`. Empty: the tool is never offered and the run pods use the template's image | empty (chart: `runPods.repositoryImages.allowedPrefixes`) |
| `RUN_POD_WORKSPACE_IMAGE` | with `kubernetes`: the `workspace` image, pinned by digest as `<name>@sha256:<64 hex digits>` (a tag is refused at startup), that a repository gets as its dev container when it opted in (`.adam/environment.json`, `{"workspace": true}`) and has no `devcontainer.json`. The deployment's own value: not matched against `RUN_POD_REPOSITORY_IMAGES`, but the admission policy must admit it. Empty: a repository that opted in is refused, naming this variable | empty (chart: `runPods.workspaceImage`) |
| `RUN_POD_CPU_GUARD` | with `kubernetes`: `true` turns on the CPU guard (draft, mining detection). A run pod whose CPU stays high with no tool activity is flagged, and with the action `stop` its run is stopped. **Needs metrics-server** (the chart does not ship it) and the Role rule `get` on `pods` of `metrics.k8s.io`; without them nothing is judged and nothing is stopped | `false` (chart: `runPods.cpuGuard.enabled`) |
| `RUN_POD_CPU_GUARD_ACTION` | `stop` cancels the run with reason `cpu_guard`, deletes its pod and makes no pod for it again; `flag` logs and counts only | `stop` |
| `RUN_POD_CPU_GUARD_SOURCE` | where the CPU is read: `metrics-api`, read from outside the pod, so a process in the pod cannot fake it | `metrics-api` |
| `RUN_POD_CPU_GUARD_SAMPLE_SECS` | how often each pod is looked at; 10 to 300 | `30` |
| `RUN_POD_CPU_GUARD_HIGH_FRACTION` | the fraction of the run container's CPU limit (its request with no limit) that counts as high; 0.5 to 1.0 | `0.8` |
| `RUN_POD_CPU_GUARD_QUIET_SECS` | how long no tool may have used the pod, and no foreground command run in it, to be quiet; 60 to 3600; with `stop` at most the sustained time | `300` |
| `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | how long the pod must be high and quiet, with no gap in the samples, to be flagged; 120 to 7200, at least twice the sample interval | `600` |
| `RUN_POD_CPU_GUARD_WARMUP_SECS` | samples this long after the pod is ready are ignored; 0 to 900 | `120` |
| `RUN_POD_CPU_GUARD_WARN_SECS` | rule R2, warn only: high CPU for this long even with tool activity is logged, never stopped; `0` is off, else 600 to 86400 | `0` |

### Removed, ignored with a warning

The coder no longer uses OpenCode (ADR 0038),
nor a repository's devcontainer on a container engine (ADR 0052,
a hard cutover). These variables are **not read and not refused**: a deployment rendered from an older chart still sets
one, and nothing is less safe without it. For each one that is set, the process logs one warning that names the variable
(never its value), in every role, once the configuration is valid: a start that fails validation (exit 78) does not warn.

| Variable | Was |
|---|---|
| `OPENCODE_MODEL` | model alias OpenCode used through the same gateway (default `MODEL`) |
| `OPENCODE_COMMAND` | the ACP program and arguments (default `opencode acp`) |
| `OPENCODE_BINARY` | the native OpenCode executable mounted into containers |
| `DEVCONTAINER_RUNTIME` | `off` or `podman`: where a run's commands ran. **The one exception**: the value `podman` is exit 78, with a message naming ADR 0052, because that deployment asked for the removed path. Every other value is ignored with a warning |
| `CONTAINER_HOST` | the address of the container engine's service |
| `DEVCONTAINER_DEFAULT_IMAGE` | the image of a repository with no `devcontainer.json` |
| `DEVCONTAINER_NETWORK` | `inherit` or `none` |
| `DEVCONTAINER_DEPLOYMENT_ID` | the label the orphan sweep found this deployment's containers by |
| `DEVCONTAINER_UP_TIMEOUT_SECS`, `DEVCONTAINER_SETUP_TIMEOUT_SECS` | pulling, building and creating; lifecycle commands |
| `DEVCONTAINER_PREPULL` | pull the default image at startup |
| `DEVCONTAINER_CLI`, `DEVCONTAINER_PODMAN`, `DEVCONTAINER_CACHE_DIR` | the devcontainer CLI, the container engine's client, its cache |
