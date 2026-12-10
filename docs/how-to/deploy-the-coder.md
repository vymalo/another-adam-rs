# Deploy the coder

The coder is one image, `ghcr.io/vymalo/another-adam-rs/coder` (built from `docker/coder/Dockerfile`), deployed
by the Helm chart in [`deploy/coder`](../../deploy/coder/README.md). The chart README documents every value;
this page is the path through the decisions. How the chart reaches the cluster after merge is outside this
repository (*unverified* here).

## What you get

One container, one process, one database. Reachable **only inside the cluster**: the orchestrator calls A2A on
the Service with a bearer token; there is no Ingress.

```mermaid
flowchart LR
    orch["Orchestrator<br/>namespace another-agentic-system"]
    gw["OpenAI-compatible<br/>model gateway"]
    remote["Git remote<br/>github.com"]
    ghapi["GitHub REST API"]

    subgraph k8s["Kubernetes: Helm chart deploy/coder"]
        np["NetworkPolicy<br/>ingress only from the orchestrator namespace"]
        svc["Service<br/>ClusterIP :8080, no Ingress"]
        subgraph pod["Pod: StatefulSet, 1 replica, uid 10001"]
            tini["tini (PID 1)<br/>forwards SIGTERM, reaps children"]
            coder["adam-coder<br/>A2A server + workers"]
            kids["sh, git<br/>child processes"]
            tini --> coder
            coder --> kids
        end
        pvc[("PVC at /work<br/>mirrors, workspaces, notes")]
        cnpg[("CloudNativePG cluster<br/>Postgres: runs and journal")]
        secret["ExternalSecret to Secret<br/>MODEL_API_KEY, GITHUB_TOKEN (not for role control-plane, nor with github.auth=app), A2A_BEARER_TOKENS"]
    end

    orch -->|"A2A JSON-RPC + bearer token"| svc
    np -.->|guards| svc
    svc --> coder
    coder --- pvc
    coder -->|"DATABASE_URL"| cnpg
    secret -.-> coder
    coder -->|"model API (Responses)"| gw
    coder -->|"git fetch, git push"| remote
    coder -->|"find and open pull request"| ghapi
```

`topology: split` runs the two halves as separate workloads: a stateless front (`ROLE=control-plane`, no volume)
the Service selects, and the worker StatefulSet (`ROLE=worker`, `/healthz` only):

```mermaid
flowchart LR
    orch["Orchestrator<br/>namespace another-agentic-system"]
    gw["OpenAI-compatible<br/>model gateway"]
    remote["Git remote and GitHub REST API"]

    subgraph k8s["Kubernetes: Helm chart deploy/coder, topology split"]
        svc["Service<br/>ClusterIP :8080, selects the front"]
        front["Deployment: front, front.replicas<br/>ROLE=control-plane, no volume"]
        worker["StatefulSet: worker, 1 replica<br/>ROLE=worker, /healthz only"]
        pvc[("PVC at /work")]
        cnpg[("CloudNativePG cluster<br/>Postgres: runs and journal")]
    end

    orch -->|"A2A JSON-RPC + bearer token"| svc
    svc --> front
    front -->|"DATABASE_URL"| cnpg
    worker -->|"DATABASE_URL"| cnpg
    worker --- pvc
    worker -->|"model API (Responses)"| gw
    worker -->|"git, pull requests"| remote
```

## Before you start

| You need | Why |
|---|---|
| Helm 4.3.2 or later | the chart is Helm 4 only ([ADR 0080](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0080-helm-4-and-kubernetes-1-37-a-hard-cutover.md)); `helm install` uses server-side apply |
| Kubernetes 1.37+ | the chart's floor ([ADR 0080](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0080-helm-4-and-kubernetes-1-37-a-hard-cutover.md)); the GitHub MCP server and, with run pods, the git sandbox are native sidecars, and run pods use a `ValidatingAdmissionPolicy` |
| the CloudNativePG operator, **or** an existing Postgres | the run store; `database.enabled: false` + `database.existingSecret.name` for your own |
| External Secrets (`ExternalSecret`, `external-secrets.io/v1`) | the three secrets below; the defaults point at one owner's `secretStoreRef` and `key`, override them |
| a StorageClass | the PVC at `/work` (a ReadWriteMany one for `shared` or `affinity` placement) |
| an OpenAI-compatible model gateway | `config.modelBaseUrl`, with its `/v1` prefix; or an injector in front of it (`config.modelAuth: injector`, ADR 0067) |
| a GitHub token, or a GitHub App | to push and open pull requests |

## Secrets

Nothing secret is in values or in git.

| Variable | AWS property (default) | For |
|---|---|---|
| `MODEL_API_KEY` | `adam_coder_model_api_key` | roles that run workers; its value is empty with `config.modelAuth: device`, `injector` or `leaf` |
| `GITHUB_TOKEN` | `adam_coder_github_token` | workers, with `github.auth: token` (the default) |
| `A2A_BEARER_TOKENS` | `adam_coder_a2a_bearer_tokens` (comma-separated) | roles that serve A2A (the front, with `split`) |
| `MODEL_BASE_URL` | `model_base_url` | only with `config.modelBaseUrlFromSecret: true`, to keep the URL out of git |

Put an AWS property in place **before** turning an option on that reads it: a missing property fails the whole
`ExternalSecret` sync. With a GitHub App there is no `GITHUB_TOKEN`. You make the Secret that holds the App's
private key (`private-key.pem`) yourself and name it in `github.app.privateKeySecret`. The chart never holds it.
The orchestrator holds one of the bearer tokens.

## Install

```sh
helm lint deploy/coder
helm template coder deploy/coder --namespace another-agentic-system          # read what it will create
sh deploy/coder/tests/render-check.sh                                          # the guarantees, asserted on the render
helm upgrade --install coder deploy/coder --namespace another-agentic-system -f my-values.yaml
```

`image.tag` is bumped by CI on every green build of `main` (`sha-<7>`); do not edit it by hand.

**Upgrading a release installed with chart 0.4.x or earlier** needs one extra step before this. `podManagementPolicy` is
immutable, so delete the StatefulSet once, keeping its pods (`kubectl delete statefulset <release>-coder
--cascade=orphan`). See [the chart README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#workspace-placement).

The values you will actually set:

| Value | Decision |
|---|---|
| `config.modelBaseUrl`, `config.model` | the gateway and the model alias (`coder`). `config.opencodeModel` is gone with OpenCode (ADR 0038): left in a values file it changes nothing, and `NOTES.txt` says it is ignored |
| `config.modelAuth` | how the workers authenticate: empty (default: the binary's `leaf` when `leaf.enabled`, else `key`), `key`, `device` (signs in with the device grant; on the roles that run workers, `MODEL_OAUTH_ISSUER` and `MODEL_OAUTH_CLIENT_ID` are required in `config.extraEnv`, and the chart refuses `device` without them) `leaf` (needs `leaf.enabled`) or `injector` (ADR 0067: no key, every call names its run with `X-Run-Id`; on the workers, any `MODEL_OAUTH_*` is refused, and the base URL must point at the injector or runs park up to `MODEL_PARK_LIMIT`; set the AWS value of `externalSecrets.properties.modelApiKey` to empty). [The chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-authentication) |
| `leaf.enabled`, `leaf.issuerUrl`, `leaf.audience` | the pod's own signing leaf (ADR 0109), off by default; `issuerUrl` is required when on. [The chart](../../deploy/coder/README.md#signing-the-persons-envelope-and-the-pods-own-leaf) |
| `config.publicUrl` | the URL clients reach (goes into the agent card); empty is the in-cluster Service URL |
| `topology` | `combined` (default) or `split`. Switch with `--set topology=split`; the Service selector moves to the front once it exists, so do it at a quiet moment |
| `replicaCount`, `workspace.placement` | more than one worker **needs** a placement (`isolated`, `affinity` or `shared`, [why](../reference/workspace-and-environments.md#placement-which-worker-holds-a-runs-files)); the chart refuses `replicaCount > 1` without one. Switching between a per-pod and a shared volume needs `kubectl delete statefulset <release>-coder --cascade=orphan` first |
| `github.auth`, `github.app.*` | `token`, or `app` with exactly one of `installationId` (pinned) or `owners` (the accounts it may act for; no default list). **An App needs `runPods.enabled: true`**, or `runPods.allowCommandsNextToSecrets: true` to accept the risk: [upgrading](#upgrading-an-app-deployment) |
| `config.allowedRepoHosts`, `config.githubApiUrl` | repository hosts the token may go to; GitHub Enterprise: add the host and `https://<host>/api/v3` |
| `github.createRepoOwners` | owners the coder may create repositories for (a list restricts); empty: the accounts a GitHub App names (not `owners: ["*"]`), and nothing for a token. The person agrees first, unless they picked the `bypass` access tier |
| `accessTiers.max` | the highest access tier a person may pick: `plan`, `edits`, `auto` (empty, the default) or `bypass`, which is opt-in (rename and delete repositories). With an App and the commands in the coder's container, a command can read the key: [the access tiers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-access-tiers) |
| `database.*` | CloudNativePG `Cluster` (default) or `existingSecret` |
| `mcp.websearch.url`, `mcp.context7.enabled` | optional extra MCP servers, off by default |
| `a2a.push.allowedUrls`, `a2a.cardSigning.secretName` | optional A2A push notifications (the webhooks they may reach) and a signed agent card (a Secret with the key), both off by default ([the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#push-notifications-and-the-cards-signature-a2a)) |
| `externalSecrets.properties.turnSigningKey`, `turnSigning.*`, `image.signedRepository` | **removed** (the owner's decision of 2026-12-03): the chart refuses to render with any of them, and with a `TURN_*` or `RUN_CERT_*` variable in `config.extraEnv`. adam signs no model call; the person's signature rides on every call ([the model calls](../reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)) |
| `config.hooks.*` | hook programs from a ConfigMap you name, off by default ([the chart](../../deploy/coder/README.md#hook-programs)) |
| `config.modelExtraBody`, `config.modelEchoReasoning` | to make a model emit its reasoning |
| `config.maxParallelToolCalls` | how many tool calls of one model turn run at the same time, 1 to 32 (`MAX_PARALLEL_TOOL_CALLS`; unset: 10) |
| `config.maxProcesses`, `config.maxGitProcesses` | the processes of a worker at once, 1 to 256 (`MAX_PROCESSES`: commands, background commands and language servers; unset: 4), and its git processes, 1 to 64 (`MAX_GIT_PROCESSES`; unset: 2) |
| `config.commandMemoryMax`, `config.commandCpuMax` | the memory (`2GB`) and the CPU (`500m`, `2`) one command may use (`COMMAND_MEMORY_MAX`, `COMMAND_CPU_MAX`; unset: a quarter of the RAM at most 8 GB, half the cores) |
| `config.modelContextWindow` | the model's context window in tokens (`DEFAULT_MODEL_CONTEXT_WINDOW`; it rendered `MODEL_CONTEXT_WINDOW`, now a deprecated alias, before ADR 0088), so a screen shows how full the context is, and the output cap's window: each call asks no more than the window less 20,000 and the history the agent keeps (ADR 0064). A model profile's `contextWindow` in `config.modelProfiles` wins over it, alias by alias (ADR 0088; [the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-models-context-window)) |
| `config.modelUrgencyCeiling`, `config.modelUrgencyFallback`, `config.modelUrgencyDeferredOrder`, `config.modelUrgencyRetention`, `config.modelBackgroundWindow`, `config.modelBatch`, `config.modelServiceTier`, `config.modelTierBudgetRetries`, `config.modelTierBudgetBackoff`, `config.modelTierBudgetMaxWait`, `config.modelJobMaxWait`, `config.modelPeakHours`, `config.modelProvider` | what a model call may wait for and the cheaper provider mechanisms (ADR 0098): the keys of `model.urgency.*`, `model.batch`, `model.service_tier`, `model.tier_budget.*`, `model.job_max_wait`, `model.peak_hours`, `model.provider` in `adam.yaml`, and each variable is described in [the model gateway](../reference/environment/02-the-model-gateway.md). All empty by default and then nothing is rendered. The chart refuses what the binary would refuse: an unknown word, a time out of range, a tier budget without a tier, a service tier off the `chat` wire, a batch on it, a job wait without a batch or a background window, and the same variable in `config.extraEnv`. Workers only |
| `config.modelProfiles` | the per-model profiles (ADR 0063, ADR 0064): per model id, the reasoning levels it takes and how they are sent, its output cap, its extra body and its preset, as one JSON file (`MODEL_ALIASES_FILE`). Empty by default; a bad file stops the coder at startup (exit 78). [The chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-profiles) |
| pictures for the model | no chart key: `config.extraEnv` carries `MODEL_INPUT_MODALITIES=text,image` and the `MODEL_IMAGE_*` limits ([environment](../reference/environment.md)); off by default, and the chart renders what it always did. The coder keeps the pictures on its volume per conversation ([the coder](../reference/coder-agent.md#images)) |
| `runPods.enabled` | [below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#run-pods). Production runs the commands of a run in run pods; [an example of the values](../../deploy/coder/examples/production.values.yaml) |
| `runPods.allowCommandsNextToSecrets` | `false` (default). `true` accepts that, with an App and no run pods, a command can read the App's key file; only for an upgrade you cannot finish yet: [upgrading](#upgrading-an-app-deployment) |

Render-time guards stop a bad combination at `helm template`, not at rollout (`templates/_validate.tpl`).

## Verify

* The pods are `Ready` (probes hit `/healthz`; the GitHub MCP sidecar starts first).
* `GET <PUBLIC_URL>.well-known/agent-card.json` is public and returns the card; so are Swagger UI and the OpenAPI
  document; any other route without a bearer token is `401`.
* Swagger UI has no Ingress either: `kubectl -n another-agentic-system port-forward svc/coder 8080:8080`, then open
  `http://127.0.0.1:8080/docs`, **Authorize** with a token and **Try it out**
  ([the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#swagger-ui)).
* Send a task as in [Run it locally](run-locally.md#send-the-coder-a-task) with a real repository.
* A pod that exits **78** has a configuration problem. The log names the variable. An App with a key file and no run
  pods says `refusing to start with the GitHub App's private key in a file` ([upgrading](#upgrading-an-app-deployment)).
* **69** means Postgres is not reachable.
* A missing `ExternalSecret` property leaves pods in `CreateContainerConfigError`.

Graceful shutdown gets 120 seconds. On SIGTERM the workers finish the steps they are in. A step cut short by
SIGKILL is taken over once its lease expires.

## Upgrading an App deployment

**A breaking change** ([vymalo/another-adam-rs#120](https://github.com/vymalo/another-adam-rs/issues/120), ADR 0036 decision 6).
With `github.auth: app` and `runPods.enabled: false` (the default), the commands of a run (`run_command`, `run`,
`run_checks`) run in the coder's own container. They run as the user that can read the App's private key, a mounted file. A command can read it, mint
installation tokens and act as the App at **any access tier, a `plan` included**. The coder used to log a warning and go on. It
now **refuses to start** (exit 78), and the chart **refuses to render**.

| Your release | After the upgrade |
|---|---|
| `github.auth: token` | nothing changes |
| `github.auth: app` and `runPods.enabled: true` | nothing changes: the commands run in pods that have no key |
| `config.role: control-plane`, or the front of `topology: split` | nothing changes: it runs no command and holds no key |
| `github.auth: app` and `runPods.enabled: false` | **`helm template` fails** and names the values below |

Choose one, in the same change that moves `image.tag` (the chart's bump):

1. **Turn on run pods** (the safe one): `runPods.enabled: true`. It needs the chart's floor, Kubernetes 1.37 or later. It also needs the right to make the cluster-scoped objects the
   chart renders (a `PriorityClass`, a `ValidatingAdmissionPolicy` and its binding). [Run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#run-pods) and the
   [chart README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#run-pods) have the rest.
   [`deploy/coder/examples/production.values.yaml`](../../deploy/coder/examples/production.values.yaml) is a complete
   set of values (an App by owners, the key a file, run pods on) that the render checks assert.
2. **Accept the risk for now**: `runPods.allowCommandsNextToSecrets: true`. The coder starts as before and still logs the warning
   at every start. Remove the line when run pods are on. Grant the App only the permissions you can live with meanwhile
   ([the tiers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#what-the-github-app-must-be-granted)).

The render failing is the point. With Argo CD or another GitOps tool the sync fails and **the running pods stay**. A
rollout would replace the coder with one that exits 78 in a loop. Run `helm template` on your values before you merge.

Things to know:

* The chart sets the variable itself, and only when the value is `true`: `config.extraEnv.ALLOW_COMMANDS_NEXT_TO_SECRETS` is
  refused. If you set it there to get ahead of the upgrade, move it to the value in the upgrade. An older chart accepts it, and an
  older image ignores it.
* A deployment that pins `image.tag` to a new image under an **older chart** has no value to set, and it crash-loops. Set
  `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` in `config.extraEnv` first, or move the chart first.
* Under an operator (see the platform repository, https://github.com/vymalo/another-agentic-platform/blob/main/deploy/operator/README.md), an `AgentConfig` with
  `github.app` and no run pods needs `spec.extraEnv.ALLOW_COMMANDS_NEXT_TO_SECRETS: "true"` before its image moves to this
  revision. Without it the pod exits 78.
  Compose and any other deployment set the variable themselves.
* A key given **inline** (`GITHUB_APP_PRIVATE_KEY`) is not a file and is not refused. The chart never uses it.
* To see whether a release is affected, run `helm template` with its values: it fails if it is. A pod that is already failing
  says `refusing to start with the GitHub App's private key in a file` in its log.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md):

- [The image](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#the-image)
- [The contract release: a one-time window](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#the-contract-release-a-one-time-window)
- [Read and change the settings](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#read-and-change-the-settings)
- [The database behind a pooler](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#the-database-behind-a-pooler)
- [Run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#run-pods)
- [Upgrading from the devcontainer variables](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#upgrading-from-the-devcontainer-variables)
- [A package cache per run, admitted by the platform](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#a-package-cache-per-run-admitted-by-the-platform)
- [A folder agent instead of the coder](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#a-folder-agent-instead-of-the-coder)
- [How a change reaches the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#how-a-change-reaches-the-chart)
- [Known risks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#known-risks)
