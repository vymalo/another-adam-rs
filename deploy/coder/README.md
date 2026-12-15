# coder chart

The coder agent (the `coder` profile of `adam-agent`, `crates/adam-coder`) as one StatefulSet (`topology: combined`, the
default) or as a front Deployment plus a worker StatefulSet (`topology: split`), with its
own CloudNativePG database or an existing one (see [Database](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#database)), for the `netcup-k8s`
cluster.

The image (`docker/coder/Dockerfile`) carries five static binaries — `adam-agent`, `adam-kube-exec`,
`adam-egress`, `adam-git-sandbox` and `adam-git` — built for `x86_64-unknown-linux-musl` with `mimalloc` as the
allocator ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 11), so they start in any x86-64 Linux image whatever its C library. The runtime base is still the
`workspace` image, and the paths are unchanged (`/usr/local/bin`). The entrypoint is `tini -- adam-agent`, and the chart sets
`ADAM_PROFILE=coder` on the coder container (ADR 0109): there is no `adam-coder` binary any more. A setting of the `chat` profile in
the same environment stops the process with exit 78.

| Object | What |
|---|---|
| `StatefulSet` | `replicaCount` replicas (1 by default; the worker with `topology: split`), started together (`podManagementPolicy: Parallel`: a worker's identity is its pod name and no ordinal owns anything, so no ordinal ordering; a scale-down deletes every removed worker at once, and a per-pod volume keeps the runs it owned stranded), `work` at `/work`: a PVC per pod on `longhorn` by default (mirrors and worktrees persist), or one shared claim, see [Workspace placement](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#workspace-placement); `fsGroupChangePolicy: OnRootMismatch`, uid/gid 10001, probes on `/healthz`; on the roles that run workers, the GitHub MCP server as a native sidecar, see [The GitHub MCP server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-github-mcp-server-a-sidecar), and, with `runPods.enabled`, the git sandbox as another, see [The git sandbox](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox) |
| `PersistentVolumeClaim` | `workspace.placement` `shared` or `affinity` without `workspace.sharedVolume.existingClaim` only: `<release>-coder-work`, ReadWriteMany, kept on `helm uninstall` |
| `Deployment` | `topology: split` only: the front (`<release>-coder-front`), `ROLE=control-plane`, no volume, `front.replicas` replicas |
| `PodDisruptionBudget` | `topology: split` with `front.replicas` above 1: `minAvailable: 1` for the front |
| `Service` | ClusterIP only. **No Ingress**: the orchestrator reaches it in-cluster over A2A with a bearer token |
| `NetworkPolicy` | (both workloads with `topology: split`) ingress only from the namespace `another-agentic-system`; egress open (git, the gateway, registries) |
| `Cluster` (CNPG) | `database.enabled` (the default) only: the coder's database; `DATABASE_URL` is the `uri` key of the `<release>-db-app` Secret CNPG creates. With `database.enabled: false` no Cluster is rendered and `DATABASE_URL` is read from `database.existingSecret`, see [Database](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#database) |
| `ExternalSecret` | `ssegning-aws` / `prod/meta/test-app`; the property of each value is in `externalSecrets.properties` |
| `ConfigMap`, `ServiceAccount`, `Role`, `RoleBinding`, `PriorityClass`, `ResourceQuota`, `ValidatingAdmissionPolicy` and its binding, a second `NetworkPolicy`, the egress proxy (a `Deployment`, a `Service`, a `PodDisruptionBudget`, a `ServiceAccount`, a `ConfigMap` and a third `NetworkPolicy`), and, in the coder pod, the `git-sandbox` container | `runPods.enabled` only, on the roles that run workers: a pod of its own for each active run, see [Run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#run-pods) |
| `ConfigMap` | always: `<release>-config`, the settings of the coder as one `adam.yaml` mounted read-only at `/etc/adam/adam.yaml`, with `checksum/config` on the pod; `topology: split` adds `<release>-coder-front-config` for the front. See [Settings are a file](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#settings-are-a-file) |
| `ConfigMap` | `mcp.websearch.url` set or `mcp.context7.enabled` only: `<release>-coder-mcp`, one file of extra MCP servers in the shape of `mcp.json`, mounted in the pods that run workers and named by `ADAM_EXTRA_MCP_FILE`, see [Extra MCP servers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#extra-mcp-servers-web-search-and-context7) |
| `ConfigMap` | `config.modelProfiles` non-empty only: `<release>-coder-model-profiles`, the per-model profiles file (`model-profiles.json`, JSON only for now) mounted in the pods that run workers at `/etc/adam/model-profiles.json` and named by `MODEL_ALIASES_FILE`, see [Model profiles](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-profiles) |

```sh
helm lint deploy/coder
helm template coder deploy/coder --namespace another-agentic-system
sh deploy/coder/tests/render-check.sh   # the guarantees above, asserted on the render
helm template coder deploy/coder --set topology=split   # front Deployment + worker StatefulSet
helm template coder deploy/coder -f deploy/coder/examples/production.values.yaml   # an App with run pods: the shape a production deployment has
```

`image.tag` is bumped by `.github/workflows/coder.yml` on every green build of
main (`deploy/coder/bump-tag.sh`, also run as a dry run on pull requests). The image is built with the commit as
`ADAM_BUILD_REVISION`, so the agent card's `version` ends in `+<sha7>` and `build/v1` says the commit and the digest of the
agent's files ([ADR 0028](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0028-the-card-says-which-build-answers.md)): the tag and the card agree.

That is development. A **release** `vX.Y.Z` publishes this chart as `oci://ghcr.io/vymalo/another-adam-rs/charts/coder`
at version `X.Y.Z` with `image.tag: X.Y.Z`, set in the packaged copy and never in `values.yaml`; `Chart.yaml`'s `version` and `appVersion`
are release-please's, and move with the crates' version
([Releases](../../docs/how-to/releases.md), [ADR 0084](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0084-releases-are-cut-by-release-please-and-production-pins-a-version.md)).
Production pins `image.tag: X.Y.Z@sha256:<digest>`. `tests/render-goldens.sh` writes the five goldens again, which a
release does on its branch (the chart's version is in two labels of every object).

## A private CA for the MCP servers and the thread tools

`mcp.caConfigMap.name` (default empty) names a ConfigMap of the release's namespace; its key `mcp.caConfigMap.key` (default `ca.pem`) is
mounted read-only at `/etc/adam/ca/<key>` on every pod that runs the agent, and the chart renders `MCP_CA_FILE` with that path. adam then
trusts it for its MCP servers and the thread-tools endpoint, beside the default roots. Put the public certificate only, never a key.
`config.extraEnv` may not set `MCP_CA_FILE` beside it. Empty, nothing is mounted and nothing is rendered.

## Signing: the person's envelope, and the pod's own leaf

The image is one: `image.repository` and `image.tag`. The chart **refuses to render** the values that used to turn the
old model-call signing on: `turnSigning.*`, `externalSecrets.properties.turnSigningKey`,
`externalSecrets.properties.turnVerifyKeys`, `image.signedRepository`, and a `TURN_SIGNING_*`, `TURN_VERIFY_*` or
`RUN_CERT_*` variable in `config.extraEnv`. The person's signature reaches the model gateway as two headers, taken from
the message (see [the model calls](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)).

The pod can also hold a signing leaf of its own (adam ADR 0109), which signs its model calls in process. It is off by
default, so a render without it does not move:

| Value | Default | What it does |
|---|---|---|
| `leaf.enabled` | `false` | on: the pod projects a service-account token for the issuer, the coder gets `LEAF_SOURCE=issuer`, and its readiness probe is `GET /readyz` |
| `leaf.issuerUrl` | `""` | the issuer's in-cluster address, an absolute `http` or `https` URL; **required** when `leaf.enabled` (the chart names no default) |
| `leaf.audience` | `another-idp` | the issuer's name, the audience of the projected token and `LEAF_ISSUER_AUDIENCE` |

With `leaf.enabled` the chart renders `LEAF_SOURCE`, `LEAF_ISSUER_URL`, `LEAF_ISSUER_AUDIENCE` and `LEAF_TOKEN_PATH`
(`/var/run/secrets/another/issuer/token`) into `adam.yaml`, on every role. It adds a projected volume `leaf-token`
(`serviceAccountToken`, the audience above, `expirationSeconds: 600`) mounted read-only in the coder container alone, and
leaves `automountServiceAccountToken: false` as it is. The key is made in the coder's memory: no key, no chain and no key
variable is rendered, and `config.extraEnv` may not set a `LEAF_*` variable then. Readiness follows the leaf: `/readyz` is 503
until the first leaf and again when the last one ended; liveness and startup stay on `/healthz`.

The issuer allows a leaf by the pod's ServiceAccount, so each pod that holds one runs as a ServiceAccount of its own: the
chart makes `<release>` for the coder pod (with run pods on, the one run pods already make) and, with `topology: split`,
`<release>-front` for the front. Name those in the issuer's allow-list. With the leaf on, `MODEL_AUTH` is `leaf` unless
`config.modelAuth` says otherwise (`key`, `device` and `injector` stay), and `MODEL_API_KEY` must be empty: set that
property's value in AWS to an empty string, as for `device` and `injector`. `config.modelAuth=leaf` without `leaf.enabled` is
refused. `tests/render-check.sh` checks all of this.

## The check of a call on `/rpc`, and who the user is

The agent serves the procedures of the A2A schema on `POST /rpc/{op_id}` (adam ADR 0108), on the compact signed wire only. It is **off
unless `verify.enabled`**: then the agent has no `/rpc`.

| Value | Default | What it does |
|---|---|---|
| `verify.enabled` | `false` | on: `VERIFY_REDIS_URL` and the rest below are rendered, and `/rpc` is served |
| `verify.redisUrlSecret.name`, `.key` | `""` | the Secret and the key that hold `VERIFY_REDIS_URL` (the identity provider's Redis); **required** when enabled. A URL is never a value |
| `verify.idpKey` | `""` | the identity provider's Ed25519 public key that seals the records (`VERIFY_IDP_KEY`, base64url); **required** when enabled |
| `verify.cluster`, `verify.caFile` | `false`, `""` | `VERIFY_REDIS_CLUSTER`, `VERIFY_REDIS_CA_FILE` |
| `verify.recordsPrefix`, `verify.replayPrefix` | `""` | `VERIFY_RECORDS_PREFIX` (the binary's `edge:`), `VERIFY_REPLAY_PREFIX` (the binary's `agent:<name>:`). The pod's Redis user reads the first and writes only the second |
| `identity.mode` | `""` | `stamp` (the binary's default) or `envelope` (adam ADR 0110) |
| `identity.agentNames` | `""` | `IDENTITY_AGENT_NAMES`, comma-separated: the ids the orchestrator knows this agent by (empty: the card's name) |
| `identity.promptAudience` | `""` | `IDENTITY_PROMPT_AUDIENCE`; **required** with `envelope` |

A `verify` or `identity` value without `verify.enabled` is refused, and `config.extraEnv` may not set these variables when it is on.

### Who the person is (`identity/v1`)

The chart has no value for it yet. Set `PERSON_MODE` (`off` by default, `optional` or `required`), `PERSON_ISSUER`, `PERSON_AUDIENCE` and
`PERSON_JWKS_URL` in `config.extraEnv`, and `PERSON_REQUIRED` for `required: true` on the card. Leave the mode off until the orchestrator
signs for this agent. These are not the `identity.*` values above (ADR 0110's). The settings are in
[the environment reference](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#who-the-person-is-identityv1-roles-that-serve-a2a).

**What the person may do.** Set `PERSON_LEASE_KEY_FILE` to a mounted secret, in `config.extraEnv`. Not with `topology: split`.

**A mirror for each person.** With the mode on, a run pod mounts only its own person's mirror, `git/p-<label>/<host>/<owner>/<repo>.git`.
The coder plans the mounts, so the chart needs no value. **The volume grows with people times repositories**: [size it](../../.agents/docs/reference/person-mirrors.md#storage-for-the-chart).

## Where a run's commands run

The chart's default keeps every command in the coder's own pod (`RUN_ENVIRONMENT=local`). With
[run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#run-pods) on, each run's commands run in a pod of its own. A repository that brings its own
environment is an **image**, not a build: `use_repository_environment` runs the run's commands in the
image its `devcontainer.json` names, once the deployment allows the image's registry
(`runPods.repositoryImages.allowedPrefixes`, empty by default). [ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)
removed the container engine this chart never turned on; a deployment that still sets
`DEVCONTAINER_RUNTIME` has it ignored with a warning, and `DEVCONTAINER_RUNTIME=podman` stops the coder
(exit 78).

A repository with no `devcontainer.json` can opt into the `workspace` image with `.adam/environment.json`, `{"workspace": true}`.
The deployment decides which image that is. Set `runPods.workspaceImage` to one reference pinned by digest,
`<name>@sha256:<64 lower-case hex digits>`. The chart refuses a tag, and ships no digest: take it from the registry and run
`cosign verify` on it. The chart gives it to the coder as `RUN_POD_WORKSPACE_IMAGE` and adds it to the admission policy for the `run`
container alone. The policy admits exactly that reference. Another digest or tag of the same repository is refused, and so is any
init container that names it. `runPods.repositoryImages.allowedPrefixes` does not apply to this image. Left empty (the default),
the render and the policy are what they were, and the coder refuses an opt-in by naming the variable. `config.extraEnv` may not set
`RUN_POD_WORKSPACE_IMAGE` while the value is set.

## Secrets

| Env | AWS property (default) | Rendered for |
|---|---|---|
| `MODEL_API_KEY` | `adam_coder_model_api_key` | roles that run workers (`all`, `worker`); its value is empty with `config.modelAuth: device` or `injector`, see [Model authentication](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-authentication) |
| `MODEL_BASE_URL` | `model_base_url` (`externalSecrets.properties.modelBaseUrl`) | roles that run workers, only with `config.modelBaseUrlFromSecret: true`, see [The model gateway's URL from the secret](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-model-gateways-url-from-the-secret) |
| `GITHUB_TOKEN` | `adam_coder_github_token` | roles that run workers (`all`, `worker`), with `github.auth: token` (the default) |
| `A2A_BEARER_TOKENS` | `adam_coder_a2a_bearer_tokens` (comma-separated) | roles that serve A2A (`all`, `control-plane`): the front with `topology: split`, not the worker |
| `SEARCH_MCP_TOKEN` | `search_mcp_token` (`externalSecrets.properties.searchMcpToken`) | roles that run workers, only with `mcp.websearch.url` set, see [Extra MCP servers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#extra-mcp-servers-web-search-and-context7) |
| `CONTEXT7_API_KEY` | `context7_api_key` (`externalSecrets.properties.context7ApiKey`) | roles that run workers, only with `mcp.context7.enabled`, same section |

`MODEL_BASE_URL` is a secret only by choice: the default is a literal from `config.modelBaseUrl`. With `config.role=control-plane` the chart renders neither `MODEL_API_KEY` nor `GITHUB_TOKEN`,
in the pod or in the `ExternalSecret`, and `externalSecrets.properties.modelApiKey` and
`githubToken` may be `null`. For the other roles those two properties are `required`: a render
without them fails (`githubToken` only with `github.auth: token`; see [GitHub](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#github-a-token-or-an-app-installation)).

The orchestrator holds one of the bearer tokens (its agent list names the
environment variable it reads it from).

## Hook programs

A deployment may run programs that decide what the coder may do, such as one that refuses `git push`
([the protocol](../../docs/reference/hooks-protocol.md), ADR 0050 slice P3). They are off by default and the default
render does not change. To turn them on, make a ConfigMap that holds the hooks file and every program it names, and set:

```yaml
config:
  hooks:
    configMap: my-hooks        # an existing ConfigMap, in the release's namespace
    file: hooks.json           # its key for the hooks file (default)
    allowPrograms: true        # the deployment's switch (HOOKS_ALLOW_PROGRAMS)
```

The chart mounts the ConfigMap read-only at `/etc/adam/hooks` with mode `0555`, so a program in it can run, and sets
`ADAM_HOOKS_FILE` to the file. A relative `command` in the file is resolved against that directory. The directory is
outside the agent's folder and the workspace, which is where a repository could plant a file. Put no secret in the
ConfigMap. Only the roles that run workers get the mount and the variables. The chart refuses a ConfigMap without the
switch, the switch without a ConfigMap, a file key with a slash, and `ADAM_HOOKS_FILE` or `HOOKS_ALLOW_PROGRAMS` in
`config.extraEnv`. A program that cannot start stops the coder at startup (exit 78).

## One main process per memory folder

An agent is a single main process: it may have subprocesses, never a second main process over its local state. The
folder of the self-improvement memory (`config.siMemoryDir`) is locked by the process that opens it, and a second
process on the same folder stops at startup (exit 78). The coder pod is that one process, so a memory claim
(`config.siMemoryClaim`) belongs to one pod; the chart refuses it with `replicaCount` above 1. Without a claim each
pod has its own `emptyDir`, which is safe. The default render does not change.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md):

- [Settings are a file](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#settings-are-a-file)
- [The model gateway's URL from the secret](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-model-gateways-url-from-the-secret)
- [Model authentication](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-authentication)
- [The model's reasoning](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-models-reasoning)
- [The model's context window](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-models-context-window)
- [Model profiles](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#model-profiles)
- [Topology](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#topology)
- [Database](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#database)
- [Workspace placement](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#workspace-placement)
- [Role](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#role)
- [The GitHub MCP server: a sidecar](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-github-mcp-server-a-sidecar)
- [GitHub: a token or an App installation](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#github-a-token-or-an-app-installation)
- [Repositories](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#repositories)
- [Agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#agent-files)
- [Extra MCP servers: web search and Context7](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#extra-mcp-servers-web-search-and-context7)
- [Push notifications and the card's signature (`a2a.*`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#push-notifications-and-the-cards-signature-a2a)
- [The activity port (`activity.*`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-activity-port-activity)
- [Swagger UI](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#swagger-ui)
- [Run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#run-pods)
- [The package cache](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-package-cache)
- [Known risks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#known-risks)
- [Verified and unverified](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#verified-and-unverified)
