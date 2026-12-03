# coder chart

The coder agent (`bin/adam-coder`) as one StatefulSet (`topology: combined`, the
default) or as a front Deployment plus a worker StatefulSet (`topology: split`), with its
own CloudNativePG database or an existing one (see [Database](#database)), for the `netcup-k8s`
cluster.

The image (`docker/coder/Dockerfile`) carries seven static binaries — `adam-coder`, `adam-agent`, `adam-kube-exec`,
`adam-egress`, `adam-git-sandbox`, `adam-git` and `run-signer` — built for `x86_64-unknown-linux-musl` with `mimalloc` as the
allocator ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 11), so they start in any x86-64 Linux image whatever its C library. The runtime base is still the
`workspace` image, and the paths are unchanged (`/usr/local/bin`).

| Object | What |
|---|---|
| `StatefulSet` | `replicaCount` replicas (1 by default; the worker with `topology: split`), started together (`podManagementPolicy: Parallel`: a worker's identity is its pod name and no ordinal owns anything, so no ordinal ordering; a scale-down deletes every removed worker at once, and a per-pod volume keeps the runs it owned stranded), `work` at `/work`: a PVC per pod on `longhorn` by default (mirrors and worktrees persist), or one shared claim, see [Workspace placement](#workspace-placement); `fsGroupChangePolicy: OnRootMismatch`, uid/gid 10001, probes on `/healthz`; on the roles that run workers, the GitHub MCP server as a native sidecar, see [The GitHub MCP server](#the-github-mcp-server-a-sidecar), and, with `runPods.enabled`, the git sandbox as another, see [The git sandbox](#the-git-sandbox) |
| `PersistentVolumeClaim` | `workspace.placement` `shared` or `affinity` without `workspace.sharedVolume.existingClaim` only: `<release>-coder-work`, ReadWriteMany, kept on `helm uninstall` |
| `Deployment` | `topology: split` only: the front (`<release>-coder-front`), `ROLE=control-plane`, no volume, `front.replicas` replicas |
| `PodDisruptionBudget` | `topology: split` with `front.replicas` above 1: `minAvailable: 1` for the front |
| `Service` | ClusterIP only. **No Ingress**: the orchestrator reaches it in-cluster over A2A with a bearer token |
| `NetworkPolicy` | (both workloads with `topology: split`) ingress only from the namespace `another-agentic-system`; egress open (git, the gateway, registries) |
| `Cluster` (CNPG) | `database.enabled` (the default) only: the coder's database; `DATABASE_URL` is the `uri` key of the `<release>-db-app` Secret CNPG creates. With `database.enabled: false` no Cluster is rendered and `DATABASE_URL` is read from `database.existingSecret`, see [Database](#database) |
| `ExternalSecret` | `ssegning-aws` / `prod/meta/test-app`; the property of each value is in `externalSecrets.properties` |
| `ConfigMap`, `ServiceAccount`, `Role`, `RoleBinding`, `PriorityClass`, `ResourceQuota`, `ValidatingAdmissionPolicy` and its binding, a second `NetworkPolicy`, the egress proxy (a `Deployment`, a `Service`, a `PodDisruptionBudget`, a `ServiceAccount`, a `ConfigMap` and a third `NetworkPolicy`), and, in the coder pod, the `git-sandbox` container | `runPods.enabled` only, on the roles that run workers: a pod of its own for each active run, see [Run pods](#run-pods) |
| `ConfigMap` | always: `<release>-config`, the settings of the coder as one `adam.yaml` mounted read-only at `/etc/adam/adam.yaml`, with `checksum/config` on the pod; `topology: split` adds `<release>-coder-front-config` for the front. See [Settings are a file](#settings-are-a-file) |
| `ConfigMap` | `mcp.websearch.url` set or `mcp.context7.enabled` only: `<release>-coder-mcp`, one file of extra MCP servers in the shape of `mcp.json`, mounted in the pods that run workers and named by `ADAM_EXTRA_MCP_FILE`, see [Extra MCP servers](#extra-mcp-servers-web-search-and-context7) |
| `ConfigMap` | `config.modelProfiles` non-empty only: `<release>-coder-model-profiles`, the per-model profiles file (`model-profiles.json`, JSON only for now) mounted in the pods that run workers at `/etc/adam/model-profiles.json` and named by `MODEL_ALIASES_FILE`, see [Model profiles](#model-profiles) |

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

## Settings are a file

The chart renders every setting that is not a secret into an `adam.yaml` ConfigMap, and the pod carries only secrets and
per-pod values in its environment ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md), slice C4).
There is **no `config.mode: env` escape**: the chart makes the change in one step, and no chart value is renamed or removed,
so a values file renders without edits.

| | Where it is |
|---|---|
| A setting (a model name, a limit, a URL, a list, a switch) | a key of `adam.yaml`, in the dotted snake_case key of the [key table](../../docs/reference/environment.md) (`config.workers` is `workers`, `database.pool.maxConnections` is `database.pool.max_connections`) |
| A secret (`MODEL_API_KEY`, `GITHUB_TOKEN`, `A2A_BEARER_TOKENS`, `DATABASE_URL`, and the others that come from a Secret) | **still a `secretKeyRef` variable of the pod**; the file names it as a `${VAR}` reference and never holds a value |
| A per-pod value | **still a variable**: `ROLE` (the front and the worker of `topology: split` differ by it), `RUN_POD_INSTANCE`, `WORKER_ID` and `RUN_POD_NAMESPACE` (the Downward API: a file shared by the pods cannot hold a pod's own name) |
| `config.extraEnv` | **still a variable**, and it wins: the binary reads the environment above the file |

* **The mount.** `/etc/adam/adam.yaml` is where `adam-coder` looks when no `--config` or `ADAM_CONFIG` names a file, so the
  chart sets neither. Only the coder container mounts it (the git sandbox, the run pods and the egress proxy read no settings file).
* **A change is a restart.** The pod template carries `checksum/config`, the hash of the rendered ConfigMap, so a changed
  value rolls the pods. The binaries do not reload the file.
* **Two files in `topology: split`.** The front reads fewer settings than the worker (no model, GitHub or workspace), so each
  has its own ConfigMap. A setting both read (`config.maxParallelToolCalls`, the database) is in both.
* **See what is in force.** `kubectl exec <pod> -- adam-coder config print --sources` prints the effective configuration with
  each secret redacted and the layer each value came from (the file, or the environment).
* **Checked by** `tests/render-check.sh` (the ConfigMap exists in every topology and role, is mounted at the path, and its checksum
  moves with a setting; no setting is left in `env`; every secret is still a `secretKeyRef`; `config.extraEnv` is still rendered;
  the chart's key table is the schema's) and by `coder.yml`, which runs `adam-coder config check` on each rendered file in the built image.
* **How the chart does it.** The templates still write the environment they always wrote (`coder.workerEnvRaw` and
  `coder.frontEnvRaw` in `templates/_config.tpl`); `coder.configSplit` moves each variable that has a row in the table to the file,
  typed by the row (a number, a boolean, a list, a JSON object). A variable without a row stays in `env`. A new setting is a
  row in the Rust table first, which regenerates the schema, then the same row in `_config.tpl` (the render check fails until it is).

## Where a run's commands run

The chart's default keeps every command in the coder's own pod (`RUN_ENVIRONMENT=local`). With
[run pods](#run-pods) on, each run's commands run in a pod of its own. A repository that brings its own
environment is an **image**, not a build: `use_repository_environment` runs the run's commands in the
image its `devcontainer.json` names, once the deployment allows the image's registry
(`runPods.repositoryImages.allowedPrefixes`, empty by default). [ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)
removed the container engine this chart never turned on; a deployment that still sets
`DEVCONTAINER_RUNTIME` has it ignored with a warning, and `DEVCONTAINER_RUNTIME=podman` stops the coder
(exit 78).

## Secrets

| Env | AWS property (default) | Rendered for |
|---|---|---|
| `MODEL_API_KEY` | `adam_coder_model_api_key` | roles that run workers (`all`, `worker`); its value is empty with `config.modelAuth: device` or `injector`, see [Model authentication](#model-authentication) |
| `MODEL_BASE_URL` | `model_base_url` (`externalSecrets.properties.modelBaseUrl`) | roles that run workers, only with `config.modelBaseUrlFromSecret: true`, see [The model gateway's URL from the secret](#the-model-gateways-url-from-the-secret) |
| `GITHUB_TOKEN` | `adam_coder_github_token` | roles that run workers (`all`, `worker`), with `github.auth: token` (the default) |
| `A2A_BEARER_TOKENS` | `adam_coder_a2a_bearer_tokens` (comma-separated) | roles that serve A2A (`all`, `control-plane`): the front with `topology: split`, not the worker |
| `SEARCH_MCP_TOKEN` | `search_mcp_token` (`externalSecrets.properties.searchMcpToken`) | roles that run workers, only with `mcp.websearch.url` set, see [Extra MCP servers](#extra-mcp-servers-web-search-and-context7) |
| `CONTEXT7_API_KEY` | `context7_api_key` (`externalSecrets.properties.context7ApiKey`) | roles that run workers, only with `mcp.context7.enabled`, same section |
| `TURN_SIGNING_KEY_FILE` | `turn_signing_key` (`externalSecrets.properties.turnSigningKey`) | **every role**: the key is mounted as a file, not a variable, see [The turn key](#the-turn-key) |
| `TURN_VERIFY_KEYS_FILE` | `turn_verify_keys` (`externalSecrets.properties.turnVerifyKeys`) | every role, only with the turn key and a verify set, same section |

`MODEL_BASE_URL` is a secret only by choice: the default is a literal from `config.modelBaseUrl`. With `config.role=control-plane` the chart renders neither `MODEL_API_KEY` nor `GITHUB_TOKEN`,
in the pod or in the `ExternalSecret`, and `externalSecrets.properties.modelApiKey` and
`githubToken` may be `null`. For the other roles those two properties are `required`: a render
without them fails (`githubToken` only with `github.auth: token`; see [GitHub](#github-a-token-or-an-app-installation)).

The orchestrator holds one of the bearer tokens (its agent list names the
environment variable it reads it from).

## The turn key

adam signs a run's history with an Ed25519 turn key ([ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md)).
The chart never carries the key: it copies it from the AWS secret through its `ExternalSecret` and mounts it as a
file, because `TURN_SIGNING_KEY_FILE` names a path, not a value.

```yaml
externalSecrets:
  key: prod/another-agentic/env
  properties:
    turnSigningKey: turn_signing_key     # a PKCS#8 PEM Ed25519 private key
    turnVerifyKeys: turn_verify_keys     # optional: a JWKS of earlier public keys, with `revoked`
turnSigning:
  keyId: "vault:adam#v1"                 # optional: the key's vault reference
```

| What | Where |
|---|---|
| The key | `TURN_SIGNING_KEY.pem` in the `ExternalSecret`'s Secret, mounted at `/var/run/secrets/turn-signing/private-key.pem` (mode `0440`) |
| The key's id | `TURN_SIGNING_KEY_ID` (`turnSigning.keyId`); empty is the key's RFC 7638 thumbprint |
| The verify set | `TURN_VERIFY_KEYS.json`, mounted beside the key and named by `TURN_VERIFY_KEYS_FILE`; only when `externalSecrets.properties.turnVerifyKeys` is set |

Every role reads it, the control plane included (a `control-plane` renders the mount too, unlike the model key).
Generate a key with `openssl genpkey -algorithm ed25519`, and put its PEM in the AWS property as it is, newlines
included. With `externalSecrets.enabled: false` the property is refused at render: a key has nowhere else to come
from.

A rotation is a rollout of every role: the key and the set are read at startup, and a worker that has not
restarted would go on signing with the old key. During the overlap the set holds both public keys. A `keyId` of
`vault:<name>#v<n>` with `n` above 1 needs the set to name every earlier version, `1` to `n-1`, as a key or as
revoked, or the process refuses to start.

**Generated in the cluster.** A turn key is a secret the system can make itself, so it can be made here instead of by
a person (`cluster-generated-secrets`): `turnSigning.generate.enabled=true` renders a **one-shot Job** that writes a
PKCS#8 PEM Ed25519 key (`openssl genpkey -algorithm ed25519`) into a Secret the release owns — idempotently, a Secret
that already holds it is left alone — and a **`PushSecret`** that copies it to `externalSecrets.key` under
`turnSigning.generate.property` (`turn_signing_key`). The pods mount the generated Secret instead of the
`ExternalSecret`'s, so `externalSecrets.properties.turnSigningKey` must stay empty: it is the *pull* side, and setting
both is refused at render. The Job's image needs `openssl` and `kubectl`; pin it by digest in production. An
`SSHKey` ESO generator is **not** a substitute — its private key is OpenSSH format, and adam reads PKCS#8 PEM
(*verified 2026-11-27* in the ESO `SSHKey` generator page).

The Job **runs as its own ServiceAccount** (`<fullname>-turn-key`), with a Role that lets it create Secrets in the
release namespace and read or update the turn-key one by name, and nothing else: the coder's Role holds pods only, and
the namespace's `default` account is granted nothing, so a Job on either would fail with a 403 and leave the rollout
waiting for a Secret that never appears. `create` cannot be narrowed to a name — Kubernetes RBAC applies
`resourceNames` to every verb except `create` and `deletecollection` (*verified 2026-11-27*,
<https://kubernetes.io/docs/reference/access-authn-authz/rbac/#referring-to-resources>) — so the account can create a
Secret of any name in that namespace; it exists for one Job and goes with the release.

The Job's **name carries a hash of its pod template** (`<fullname>-turn-key-<8 hex>`), and the Secret and the
`PushSecret` keep the stable `<fullname>-turn-key`. A Job's pod template is immutable, so a changed image or script
must make a *new* Job: without the suffix, `helm upgrade` inside `ttlSecondsAfterFinished` (a day) fails with "field is
immutable" and needs the Job deleted by hand.

**Status.** The binary still treats the key as optional (no key: no signature), so a deployment that has not set
the property starts as before. The chart is the half that ships first: provision `turn_signing_key` now — by hand, or
with `turnSigning.generate` — then the requiredness lands (ADR 0068 slice T2, ANR-1025).

## The model gateway's URL from the secret

By default `MODEL_BASE_URL` is the literal `config.modelBaseUrl` (a placeholder, `https://gateway.example.invalid/v1`, that is never
a real gateway). A deployment that does not want its gateway's URL written in git sets `config.modelBaseUrlFromSecret: true`: the
worker's `MODEL_BASE_URL` is then a `secretKeyRef` to the chart's Secret, and the `ExternalSecret` copies one more key into it.

```yaml
externalSecrets:
  key: prod/another-agentic/env       # the AWS secret that holds model_base_url
  # properties.modelBaseUrl: model_base_url   # the default name of the JSON property
config:
  modelBaseUrlFromSecret: true        # and no config.modelBaseUrl: the placeholder, or empty, counts as unset
```

A deployment sets exactly: `config.modelBaseUrlFromSecret=true`, `externalSecrets.key` to the AWS secret that holds the property
(`prod/another-agentic/env`), and, only if the property is not called `model_base_url`, `externalSecrets.properties.modelBaseUrl`.
The AWS property itself holds the full URL with its `/v1` prefix, for example `https://api.ai.camer.digital/v1`, and that value is not in
this repository.

| | |
|---|---|
| Rendered for | the roles that run workers (`all`, `worker`; the split worker), like `MODEL_API_KEY`. A control plane and the split front render nothing, read no property, and need none: the option does nothing for them |
| In the pod | `MODEL_BASE_URL` `valueFrom.secretKeyRef` (`<secret>`, key `MODEL_BASE_URL`), once, in place of `value:` |
| In the `ExternalSecret` | `secretKey: MODEL_BASE_URL`, `remoteRef.property: externalSecrets.properties.modelBaseUrl` under `externalSecrets.key` |
| Everything else | unchanged: `MODEL` and `MODEL_API_KEY` are as before (`OPENCODE_MODEL` is gone, ADR 0038), and the default render is byte for byte `tests/golden/combined.yaml` |

**What reads the URL.** Only the binary, from the environment variable, at startup (`bin/adam-coder/src/config.rs`). Nothing else in
the chart uses the URL: the `NetworkPolicy` leaves egress open, the extra MCP servers' file and the front do not name it. The chart renders
the literal in no template when the option is on (`tests/render-check.sh` asserts that the placeholder appears nowhere in the render). **No
Rust change and no new image are needed**: the binary already reads `MODEL_BASE_URL` and does not care where Kubernetes got it, so the chart
and the image can be deployed in any order.

**Refusals** (`templates/_validate.tpl`; each stops `helm template` and `helm install`, not the rollout):

* `config.modelBaseUrlFromSecret` is not `true` or `false` (a quoted `"false"` is refused, not read as on).
* The option with a `config.modelBaseUrl` that is a real URL: it would be written in git and ignored. **The default placeholder counts as unset**,
  and so does an empty or `null` value, so a deployment only has to leave `config.modelBaseUrl` alone; the error never prints the URL.
* The option with `MODEL_BASE_URL` in `config.extraEnv` (the chart sets it itself, and a second entry would win silently).
* The option with `externalSecrets.enabled=false` (a URL kept out of git has nowhere else to come from) or with
  `externalSecrets.properties.modelBaseUrl` empty or `null`.

**Order of operations: put the AWS property in place before turning the option on** (the same rule as the
[extra MCP servers](#extra-mcp-servers-web-search-and-context7)).

1. Add `model_base_url` to the AWS secret `externalSecrets.key` names, with the URL as its value. Check that it is not empty: a blank
   value is refused by the binary at startup (`MODEL_BASE_URL is required`, `crates/adam-service/src/config.rs`).
2. Then set `config.modelBaseUrlFromSecret=true` (and drop any `config.modelBaseUrl` of your own).

If you turn it on first, **a property that is missing in AWS fails the whole ExternalSecret sync** (see "What happens when you do not" in
the extra MCP servers' section): `MODEL_API_KEY`, `GITHUB_TOKEN` and `A2A_BEARER_TOKENS` stop being refreshed too, and the new pods wait in
`CreateContainerConfigError` for a key the Secret does not have yet. Rolling back is `config.modelBaseUrlFromSecret=false` with
`config.modelBaseUrl` set again.

**Changing the URL later.** A container reads a `secretKeyRef` at start, and the chart does not hash the Secret, so a new value in AWS
reaches the pods only when they restart (External Secrets refreshes the Secret every `externalSecrets.refreshInterval`, then
`kubectl rollout restart statefulset/<release>`): the same as `MODEL_API_KEY`.

## Model authentication

`config.modelAuth` is `MODEL_AUTH`, how the workers authenticate to the model
([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)). Empty by
default: nothing is rendered and the binary's own default, `key`, sends `MODEL_API_KEY` from the `ExternalSecret`. Rendered only
for the roles that run workers; a control plane and the split front render nothing. The value is empty by default, so the
default render is byte for byte `tests/golden/combined.yaml`.

| Value | What it does |
|---|---|
| `""` (default) | Nothing is rendered; `key`, the binary's default |
| `key` | `MODEL_AUTH=key`: send `MODEL_API_KEY` |
| `device` | `MODEL_AUTH=device`: sign in to an OAuth 2.0 issuer with the device grant ([ADR 0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md)). `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID` and `MODEL_OAUTH_SCOPE` have no chart value: put them in `config.extraEnv`. For the roles that run workers, the first two are required, and the chart refuses `device` without them (the worker would exit 78) |
| `otel.endpoint` | The OTLP/HTTP collector every role exports its spans to ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md)): an absolute `http` or `https` URL with no credentials in it. **Empty (the default): no `OTEL_*` variable is rendered**, so the release is exactly what it was — no exporter and no thread. Set, the chart also renders `OTEL_SERVICE_NAME` (`otel.serviceName`, default the release's full name) |
| `otel.serviceName` | `service.name` of every exported span's resource. Empty: the release's full name |
| `injector` | `MODEL_AUTH=injector`: every call carries `X-Run-Id: <root run id>` and no `Authorization`; an injector in front of the model adds the run's credential ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)). No key at all; for the roles that run workers, the chart refuses any `MODEL_OAUTH_*` in `config.extraEnv` (the binary refuses a non-empty one, exit 78) |

With `injector`, point `config.modelBaseUrl` at the injector (or set `config.modelBaseUrlFromSecret`): the default placeholder
makes every run park for up to `MODEL_PARK_LIMIT` ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)), and `NOTES.txt` warns.

With `device` or `injector` the binary refuses a non-empty `MODEL_API_KEY` (exit 78). The chart still renders `MODEL_API_KEY`
from the `ExternalSecret`, so the property must stay named and its **value** in AWS must be an empty string:

```yaml
config:
  modelAuth: injector
externalSecrets:
  properties:
    modelApiKey: adam_coder_model_api_key   # its value in AWS must be empty
```

An empty `MODEL_API_KEY` is what the binary accepts; a non-empty one leaves the worker in `CrashLoopBackOff` (exit 78). The
chart cannot read the value, so `NOTES.txt` says so. With `device` or `injector` and `externalSecrets.enabled: false` there is
no `MODEL_API_KEY` at all, which the binary accepts too (under `key` it requires one), and there is nothing to warn about.

**Refusals.** `config.modelAuth` other than the string `key`, `device`, `injector` or empty (a boolean, a number or `null` is
refused, not read as unset); `config.extraEnv.MODEL_AUTH` beside a set `config.modelAuth` (the chart renders the variable itself);
`device` without `config.extraEnv.MODEL_OAUTH_ISSUER` and `MODEL_OAUTH_CLIENT_ID`, and `injector` with any `MODEL_OAUTH_*` in
`config.extraEnv` (both for the roles that run workers; the binary refuses a non-empty one under the injector).

**`MODEL_CA_FILE` is not modelled yet** (ADR 0067, decision 9): the first cut is plain HTTP on the cluster's service network,
and mounting a CA into an agent's pod is a later slice. Checks: `tests/render-check.sh`.

## The model's reasoning

A model in thinking mode writes its reasoning before its answer, and the chat shows it as a collapsed "Thinking" block
([ADR 0020](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0020-reasoning-is-streamed-beside-the-answer-and-never-stored.md)). Two values, rendered only for the
roles that run workers, both empty by default (nothing is rendered, and the default render is byte for byte `tests/golden/combined.yaml`):

| Value | Variable | What |
|---|---|---|
| `config.modelWire` | `MODEL_WIRE` | `responses`, `chat` or `anthropic` ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)). Empty (default): **nothing is rendered**, so every existing value renders what it did, and the binary's own default applies, which is `responses`. **Breaking for a gateway that speaks Chat Completions only: set `chat` before moving to the image that flips the default.** `anthropic` speaks Anthropic Messages (`POST <modelBaseUrl>/messages`: the base URL carries the gateway's prefix). The chart refuses another word, and one given beside `config.extraEnv.MODEL_WIRE`. A chat-only setting (`modelEchoReasoning`, a chat-shaped member of `modelExtraBody`) exits 78 on `responses`. Roles that run workers only |
| `config.modelExtraBody` | `MODEL_EXTRA_BODY` | A JSON object merged into every model request, to make a gateway or a model emit its reasoning: a map (rendered as compact JSON) or a JSON string, for example `{reasoning_effort: medium}`, `{thinking: {type: enabled}}`, `{chat_template_kwargs: {enable_thinking: true}}`. **Not a secret**: it is in the pod's `adam.yaml` and in git. The chart refuses a value that is not a JSON object, one that sets `model`, `messages`, `tools`, `tool_choice` or `stream`, and one given beside `config.extraEnv.MODEL_EXTRA_BODY`; the binary refuses the same at startup (exit 78). It reaches the agent's own model calls, not OpenCode's |
| `config.modelAnthropicAuth` | `MODEL_ANTHROPIC_AUTH` | `x-api-key` or `bearer`: how the key is sent on the `anthropic` wire. Empty (default): nothing is rendered and the binary sends `x-api-key`. Refused with another word, without `config.modelWire: anthropic`, and beside `config.extraEnv.MODEL_ANTHROPIC_AUTH`. Roles that run workers only |
| `config.modelAnthropicVersion` | `MODEL_ANTHROPIC_VERSION` | the `anthropic-version` header on the `anthropic` wire. Empty (default): nothing is rendered and the binary sends `2023-06-01`. Same refusals. Roles that run workers only |
| `config.modelEchoReasoning` | `MODEL_ECHO_REASONING` | `reasoning_content` or `reasoning`: send the reasoning of earlier turns back to the model under that name. Needed by DeepSeek's thinking mode with tools, which answers a request without it with a 400 (*verified 2026-10-05*, <https://api-docs.deepseek.com/guides/thinking_mode>); wrong for almost every other model. On, the reasoning is stored in the run's history. The chart refuses another value, and one given beside `config.extraEnv.MODEL_ECHO_REASONING` |

Roll out the orchestrator that reads reasoning chunks (`kind: "reasoning"` of `text-stream/v1`) before the coder that sends them. Checks:
`tests/render-check.sh`.

**What this does not hide.** The URL is not a credential: it is kept out of git, not out of the cluster. It is still in the pod's environment
(visible to whoever can `exec` into it or read the pod spec, which names the Secret but not the value) and the binary logs its configuration at
startup with the URL in it (`ModelConfig`'s `Debug` prints `base_url`, `crates/adam-service/src/config.rs`), so it reaches the pod's logs. Hiding it
from the logs would be a Rust change; none is made here. Keep the credential, `MODEL_API_KEY`, in the same place as before.

## The model's context window

Each model call's `usage/v1` report can say the model's window, so a screen shows how full the context is
([ADR 0032](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0032-usage-per-model-call.md)). Rendered only for the roles that run workers; `null` by default
(nothing is rendered, and the default render is byte for byte `tests/golden/combined.yaml`).

**The variable was renamed** (ADR 0088): `config.modelContextWindow` renders `DEFAULT_MODEL_CONTEXT_WINDOW`, where it rendered
`MODEL_CONTEXT_WINDOW`. The binary still reads the old name as a deprecated alias for one minor release, with a warning at
startup, and exits 78 when both are set to different values, so a `config.extraEnv.MODEL_CONTEXT_WINDOW` keeps working
until it is renamed. **The render is a contract**: another-agentic-platform renders its parity goldens from this chart, and a
value that sets `config.modelContextWindow` now renders the new name (no golden of this chart sets it, so none changed).
**Image dependency**: an image built before the rename reads only `MODEL_CONTEXT_WINDOW`, so this chart with an older
`image.tag` gives the binary no window; keep the chart and the image together, as `image.tag` does by default:

| Value | Variable | What |
|---|---|---|
| `config.maxParallelToolCalls` | `MAX_PARALLEL_TOOL_CALLS` | The most tool calls of one model turn that run at the same time: a whole number from 1 to 32 (`1` is one at a time). `null` (default) renders nothing and the binary runs 10, **so the render of a deployment that does not set it is unchanged**. An agent file's `limits.max_parallel` may lower it for that agent. The chart refuses a value outside 1 to 32 and one given beside `config.extraEnv.MAX_PARALLEL_TOOL_CALLS`. **Every role renders it**, the control plane included (the split front too): the control plane reads it to hold a person's `start.config` on a helper to the bound the workers' session tools apply (ADR 0054) |
| `config.sessions.maxOpen`, `.maxWorking`, `.maxRounds`, `.idleDays` | `SESSION_MAX_OPEN` (1 to 100), `SESSION_MAX_WORKING` (1 to 32, at most `maxOpen`), `SESSION_MAX_ROUNDS` (2 to 200), `SESSION_IDLE_DAYS` (1 to 365) | The limits of a conversation's sessions. `null` (default) renders nothing and the binary's defaults (16, 4, 20, 7) apply. Every role reads them, so the control plane and the workers get the same lines. A value out of bounds, and one beside its `config.extraEnv` variable, is refused |
| `config.modelPromptCacheKey` | `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation`. Empty renders nothing (`off`). Workers only |
| `config.modelInputModalities` | `MODEL_INPUT_MODALITIES` | `text` or `text,image`. Empty renders nothing (`text`). Workers only |
| `config.languageServers` | `LANGUAGE_SERVERS` | `on` or `off`. Empty renders nothing (`on`). Workers only |
| `config.references` | `ADAM_REFERENCES_FILE` | A list of `{name, url, description, branch?}`: repositories the coder may read and never write. Rendered as JSON in the ConfigMap `<release>-references`, mounted at `/etc/adam/references.json`. Empty renders neither. Workers only |
| `config.siMemory` | `SI_MEMORY` | `on` or `off`, the ceiling on the coder's self-improvement memory (ADR 0081). Empty renders nothing (the binary's default, `on`). Workers only |
| `config.siMemoryDir`, `config.siMemoryClaim` | `SI_MEMORY_DIR` | An absolute path: the folder L1 keeps its problems in, mounted from the claim `siMemoryClaim` names (it must allow ReadWriteMany with more than one replica), else from an `emptyDir` that lives as long as the pod. Empty renders neither the variable nor the volume: no L1. A claim without a folder is refused. Workers only |
| `config.memory.urlSecret.name`, `.key` | `MEMORY_URL` | The Secret and key that hold the L2 store's URL (`postgres://`, `mongodb://` or `redis://`/`rediss://`), rendered as a `secretKeyRef`: a URL is never a value of the chart. Both empty (default) renders nothing; one without the other is refused. Workers only |
| `config.memoryPromotion.mode` | `MEMORY_PROMOTION` | `off`, `builtin` or `a2a`: the promotion pass between L1 and L2 ([adam ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md)). **Empty (default) renders nothing**, so the default render is unchanged. A value renders as the key `memory.promotion.mode` of the `adam.yaml` ConfigMap. `builtin` and `a2a` need `config.memory.urlSecret` (L2) and `config.siMemoryDir` (L1) and are refused without them. **Today the coder cannot run either one: a value of `builtin` or `a2a` renders, and the coder then exits 78 at startup** (no durable evidence store exists yet), on purpose, instead of being served with the pass silently off. Leave it empty. Workers only (a control plane gets nothing) |
| `config.memoryPromotion.schedule`, `.timeout` | `MEMORY_PROMOTION_SCHEDULE`, `MEMORY_PROMOTION_TIMEOUT` | A five-field cron expression in UTC (the binary's default is `0 */6 * * *`, every six hours) and how long one pass may take (`30s`, `10m`, `1h30m`; default 10 minutes). Each empty renders nothing. Rendered, with a non-empty mode, as the keys `memory.promotion.schedule` and `memory.promotion.timeout` of `adam.yaml` |
| `config.memoryPromotion.url`, `.tokenSecret.name`, `.key` | `MEMORY_PROMOTION_URL`, `MEMORY_PROMOTION_TOKEN` | `a2a` only: the delegate's A2A endpoint (`https`, or `http` on `localhost`, `127.0.0.1` or `[::1]`), rendered as the key `memory.promotion.url`; and the Secret and key that hold its bearer token. The token stays a `secretKeyRef` variable of the pod and `adam.yaml` names it `memory.promotion.token: ${MEMORY_PROMOTION_TOKEN}`: a token is never a value of the chart. `a2a` without both is refused, and so is a url or token beside `builtin`; one of name and key without the other is refused. `MEMORY_PROMOTION_LABEL_KEY` (`memory.promotion.label_key`) has no chart value |
| `config.maxProcesses` | `MAX_PROCESSES` | The most commands, background commands and language servers of a worker at once: a whole number from 1 to 256 ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)). `null` (default) renders nothing and the binary runs 4, **so the render of a deployment that does not set it is unchanged**. A folder's `limits.max_processes` may lower it. A value outside 1 to 256, and one given beside `config.extraEnv.MAX_PROCESSES`, is refused; a control plane renders none |
| `config.maxGitProcesses` | `MAX_GIT_PROCESSES` | The most git processes of a worker at once: a whole number from 1 to 64. `null` (default) renders nothing and the binary runs 2. Refused outside 1 to 64 and beside `config.extraEnv.MAX_GIT_PROCESSES`; a control plane renders none |
| `config.commandMemoryMax` | `COMMAND_MEMORY_MAX` | The memory one command may use: bytes, or a size such as `2GB` or `512MiB`, at least 64 MiB. `null` (default) renders nothing and the binary takes a quarter of the RAM, at most 8 GB. The chart passes the text as it is: a bad one is the binary's exit 78. Refused beside `config.extraEnv.COMMAND_MEMORY_MAX` |
| `config.commandCpuMax` | `COMMAND_CPU_MAX` | The CPU one command may use: cores (`2`, `1.5`) or millicores (`500m`), at least `100m`. `null` (default) renders nothing and the binary takes half the cores. The chart passes the text as it is. Refused beside `config.extraEnv.COMMAND_CPU_MAX` |
| `config.modelContextWindow` | `DEFAULT_MODEL_CONTEXT_WINDOW` | The window of `config.model` when its profile (`config.modelProfiles`) names no `contextWindow`, which wins ([ADR 0088](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0088-the-context-window-follows-the-model-and-the-history-budget-is-200k.md)), in tokens: a whole number from 1 to 9007199254740991, as a number or a string of digits (written in full, never `1e+06`). The chart refuses anything else, which the binary would refuse at startup (exit 78), and a value given beside `config.extraEnv.DEFAULT_MODEL_CONTEXT_WINDOW` or `config.extraEnv.MODEL_CONTEXT_WINDOW`. A subagent on another alias takes its own profile's window, or none; OpenCode reports none |

**The output cap follows the window.** The coder's `agent/instructions.md` sets no output cap, so each call asks its
model profile's cap, else 128,000, clamped to the window less 20,000 tokens and the history the agent keeps, at most
half the window (ADR 0064, amended by ADR 0088). On the dev stack (`DEFAULT_MODEL_CONTEXT_WINDOW=131072`, the coder's
`max_history_tokens: 200000`, more than half the window) that is `131072 − 20000 − 65536 = 45536`, not 128,000. A
deployment that wants the full 128,000 for a long-context model declares a window of at least **296,000** (128,000 +
20,000 + half of it); below that the cap is `window / 2 − 20,000` (a 200,000 window leaves 80,000). It also gives the model a profile with `maxOutputTokensLimit` when the provider
documents a lower maximum.

## Model profiles

A deployment's models differ: one takes a reasoning level and another refuses the member, one has half the output
limit of the next. `config.modelProfiles` is the file that says so, per model id (ADR 0063 and ADR 0064). Rendered
only for the roles that run workers; empty by default (nothing is rendered, and the default render is byte for byte
`tests/golden/combined.yaml`).

| Value | Variable | What |
|---|---|---|
| `config.modelProfiles` | `MODEL_ALIASES_FILE` | The per-model profiles, a map rendered as **JSON only for now**: `presets` (by name: `reasoningEffort`, `maxOutputTokens`) and `profiles` (by model id: `reasoningEfforts`, `reasoningWire`, `reasoningBudgets`, `reasoningEffort`, `maxOutputTokens`, `maxOutputTokensLimit`, `extraBody`, `preset`). The chart refuses a value that is not a map (or whose `profiles`/`presets` is not one) and one given beside `config.extraEnv.MODEL_ALIASES_FILE`; the binary refuses a file that cannot be read or breaks a rule at startup (exit 78), naming the file and the key. The file is the deployment's: none is shipped in the chart or the image |

```yaml
config:
  modelProfiles:
    presets:
      quick: { reasoningEffort: low }
    profiles:
      coder:
        preset: quick
        reasoningEfforts: [low, medium, high, max]
        reasoningWire: reasoning_effort
        maxOutputTokensLimit: 131072
      small-chat:
        reasoningEfforts: []
        maxOutputTokensLimit: 65536
        extraBody: { enable_thinking: false }
```

The chart writes it as JSON in a ConfigMap (`<release>-coder-model-profiles`, key `model-profiles.json`), mounts its `model-profiles.json` key at
`/etc/adam/model-profiles.json` (by `subPath`) and sets `MODEL_ALIASES_FILE` to it; a changed map changes the pod template's
`checksum/model-profiles`, so the pods roll. A key never belongs in a profile. Checks: `tests/render-check.sh`.

## Topology

`topology` chooses how the binary is deployed.

```mermaid
flowchart LR
    orch["Orchestrator"] --> svc["Service (ClusterIP)"]
    svc --> front["front Deployment<br/>ROLE=control-plane"]
    front --> cnpg[("CNPG Postgres")]
    worker["worker StatefulSet<br/>ROLE=worker"] --> cnpg
    worker --- pvc[("PVC work at /work")]
```

| `topology` | Deployed | ROLE |
|---|---|---|
| `combined` (default) | one StatefulSet, exactly as before this option existed (the render is byte-identical, asserted against `tests/golden/combined.yaml`) | `config.role`; unset runs `all` |
| `split` | a front `Deployment` `<release>-coder-front`, and the StatefulSet as the worker | `control-plane` on the front, `worker` on the StatefulSet |

With `split`:

* The Service keeps its name (the orchestrator's URL and `PUBLIC_URL` do not change) and
  selects the front pods. It is still the only Service. The worker has no Service: it serves
  only `/healthz`.
* The front has no volume and no model, GitHub or workspace settings. It gets `ROLE`,
  `LISTEN_ADDR`, `PUBLIC_URL`, `DATABASE_URL`, `A2A_BEARER_TOKENS` and `config.extraEnv`. The
  worker gets everything else, and neither `A2A_BEARER_TOKENS` nor `PUBLIC_URL`: the binary
  requires them only for the roles that serve A2A (`bin/adam-coder/src/config.rs`,
  verified 2026-09-29). One `ExternalSecret` still carries all three secrets.
* **The worker is the existing StatefulSet.** Same name, `serviceName`, selector and
  `volumeClaimTemplates`; only the pod template differs (`ROLE=worker`, fewer variables). A
  StatefulSet's selector and volume claims are immutable, so this is what lets
  `work-<release>-coder-0` survive a switch in either direction. The front's pods carry
  `app.kubernetes.io/name: <name>-front`, so the StatefulSet's `name` + `instance` selector
  never matches them.
* The `NetworkPolicy` selects both workloads (`name` in `<name>` and `<name>-front`, plus the
  `instance` label). The front has a `PodDisruptionBudget` (`minAvailable: 1`) when
  `front.replicas` is above 1. `front.resources` and `front.terminationGracePeriodSeconds`
  size the front; `resources`, `persistence` and `terminationGracePeriodSeconds` are the
  worker's.
* **No MCP prompts as commands.** The front connects no MCP server, so its card lists no prompt of one
  (`commands/v1`) and a message that names `/<server>__<prompt>` for a server of the agent's `mcp.json`
  is refused there with `InvalidParams` (one warning at the front's start names the servers); it is never
  sent to the model as text. The front does not read `ADAM_EXTRA_MCP_FILE` (the chart's web-search and
  Context7 servers), so those servers' prompts are not refused there either. Use `topology: combined` for
  an agent whose people use MCP prompts.

Migrating a running release: `helm upgrade <release> deploy/coder --set topology=split`. The
StatefulSet rolls to `ROLE=worker` (its pod restarts, reusing the PVC, and a step cut short is
taken over once its lease expires) and the front Deployment comes up beside it. The Service
selector moves to the front once it is created; until the front is ready the Service has no
endpoints, so start the upgrade at a quiet moment. `--set topology=combined` reverses it and
deletes the front.

Render-time guards (`templates/_validate.tpl`, so a bad value fails `helm template`, not a
rollout):

* `topology` must be `combined` or `split`.
* `config.role` must be empty with `split` (the chart sets `ROLE` itself).
* `workspace.placement` must be empty, `shared`, `affinity` or `isolated`. `a2a-only` is
  refused: every tool of the coder needs a workspace.
* `replicaCount` above 1 needs a `workspace.placement` (for a role that runs workers, which is
  every `topology: split` worker). Before this chart version it was refused outright; it was
  never safe without a placement, because runs move between workers at every step (see below).
* `shared` and `affinity` need `workspace.sharedVolume.storageClass` or
  `workspace.sharedVolume.existingClaim`: there is no default class, because most storage
  classes cannot serve ReadWriteMany and the claim would stay `Pending`.
* `database.enabled: false` needs `database.existingSecret.name` (every role needs
  `DATABASE_URL`), and `database.enabled: true` refuses it: the chart creates its own Cluster or
  reads an existing database, not both.

## Database

| Value | Default | |
|---|---|---|
| `database.enabled` | `true` | The chart creates a CloudNativePG `Cluster` named `<release>-db` (`database.name`, `owner`, `instances`, `storage`) and every pod reads `DATABASE_URL` from the `uri` key of the Secret CNPG creates, `<release>-db-app`. The render is the one this chart always had (`tests/golden/combined.yaml`). |
| `database.imageName` | `ghcr.io/cloudnative-pg/postgresql:18.7-system-trixie@sha256:c437b7c6…` (the full digest is in `values.yaml`) | The `Cluster`'s PostgreSQL image, by tag and digest. With `database.enabled: true` only; empty is refused, and so is a tag whose major is below 18 (below). |
| `database.instances` | `1` | Instances of the `Cluster`. With `database.enabled: true` only. |
| `database.resources` | `{}` | CPU and memory requests and limits of each instance. Empty renders nothing, so the default render is unchanged. |
| `database.existingSecret.name` | `""` | With `database.enabled: false`: a Secret in the release namespace that holds the connection string. Required then, refused with `enabled: true`. |
| `database.existingSecret.key` | `uri` | The key of that Secret; empty means `uri`. |
| `database.directUrlSecret.name` / `.key` | `""` / `uri` | A Secret key that holds the database's own URL: `ADAM_DATABASE_DIRECT_URL`, used for the migration's session lock and `LISTEN` when `DATABASE_URL` is a pooler. Empty renders nothing. Must differ from `DATABASE_URL`'s key. |
| `database.pool.maxConnections` | `null` (16) | `ADAM_DATABASE_POOL_MAX_CONNECTIONS`, 2 to 65535, per process. |
| `database.pool.minConnections` | `null` (0) | `ADAM_DATABASE_POOL_MIN_CONNECTIONS`, 0 to the maximum. |
| `database.pool.acquireTimeoutMs` | `null` (30000) | `ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS`, 1 to 2592000000. |
| `database.pool.idleTimeoutMs` | `null` (0, never) | `ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS`, 0 to 2592000000. |
| `database.pool.maxLifetimeMs` | `null` (0, never) | `ADAM_DATABASE_POOL_MAX_LIFETIME_MS`, 0 to 2592000000. |
| `database.statementTimeoutMs` | `null` (0, none) | `ADAM_DATABASE_STATEMENT_TIMEOUT_MS`, 0 to 86400000, applied per transaction. |

A pool value that is `null` renders no variable, so the default render is the golden above; `0` is a value. The chart refuses a value out of bounds, a minimum above the maximum and a direct-URL key without a name
([ADR 0092](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0092-the-database-pool-is-the-hosts-setting-and-a-pooler-is-supported.md); `tests/golden/database-pool.yaml` is the render with all of them set).

Starting points for three instances (not measurements; size them from your own load):

```yaml
database:
  instances: 3
  resources:
    requests: {cpu: 500m, memory: 1Gi}
    limits: {memory: 2Gi}
```

Backups and the pooler itself (PgBouncer, a CloudNativePG `Pooler`) are not part of this chart: point `DATABASE_URL` at one and set `database.directUrlSecret`; see [the database behind a pooler](../../docs/how-to/deploy-the-coder.md#the-database-behind-a-pooler).

### PostgreSQL 18

The store refuses a server older than PostgreSQL 18 at startup
([ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md),
decision 11): `migrate()` fails with class `Invalid` and the pod exits 78, before any DDL. The chart
therefore pins the `Cluster`'s image, `database.imageName`, at 18.7 by tag and digest. It used to name
no image, so the operator's default applied, and that default is the operator release's own: 17 up
to CloudNativePG 1.27, 18 in 1.28 to 1.30, 19 on its main branch (*verified 2026-11-27*:
`pkg/versions/versions.go` at the tags `v1.25.0` to `v1.30.0` and at `main`). This chart names no
operator release, so only a pin makes the floor hold. The `system` flavour on Debian `trixie` is the
flavour of the operator's default since 1.28.

**An existing `Cluster` changes image on the upgrade that brings this pin.** CloudNativePG (1.26 or
later) upgrades the major version in place when `imageName` names a higher one: offline, with
`pg_upgrade`, and only between images of the same distribution (*verified 2026-11-27*: its
documentation, "Offline In-Place Major Upgrades", at `v1.26.0`). Before that upgrade:

* back the database up (this chart makes no backups);
* look at the image the `Cluster` runs now (`kubectl get cluster <release>-db -o jsonpath='{.status.image}'`).
  On a 17 image of Debian `bookworm` (the default of CloudNativePG 1.27 and older), set
  `database.imageName` to the bookworm variant of 18,
  `ghcr.io/cloudnative-pg/postgresql:18.7-system-bookworm@sha256:17b1b2d8b41398e4a5aa5466b49c866cb500dcaf08e9a4923ca443f2cd13c25a`
  (*verified 2026-11-27* from ghcr.io), so the in-place upgrade stays on one distribution; on an 18
  image the pin is a change of minor version, which the operator rolls out as usual;
* with `database.enabled: false`, upgrade the existing server to 18 before the coder.

A coder of an older release runs on 18 as well (it needs 12 or later), so the database can move first.

```sh
helm template coder deploy/coder \
  --set database.enabled=false \
  --set database.existingSecret.name=coder-db-uri   # key uri
```

With an existing database the chart renders no `Cluster`, and every pod that sets `DATABASE_URL`
(the StatefulSet, and the front Deployment with `topology: split`, whatever `config.role` is)
reads that Secret and key. The Secret is not this chart's: it must exist before the pods start
(a missing one leaves them in `CreateContainerConfigError`), and the chart neither creates nor
deletes it. The `database.name`, `owner`, `instances` and `storage` values are not read.

What the existing database must be:

* **The database and its role must exist**, and the Secret's value is a Postgres connection
  string, `postgresql://user:password@host:5432/dbname` (the `uri` key CNPG writes has the same
  shape; `ServiceConfig` in `crates/adam-service/src/config.rs` reads it as `DATABASE_URL`).
* **The role must be able to create tables in the connection's default schema.** Every role,
  including a control plane, runs `Store::migrate` at startup (`crates/adam-service/src/serve.rs`,
  `crates/adam-store-postgres/src/lib.rs`): in one transaction, under an advisory lock, it runs
  `CREATE TABLE IF NOT EXISTS` for `adam_meta`, `adam_runs` and `adam_journal`, `CREATE INDEX IF
  NOT EXISTS` for their indexes and, on a database a release before schema version 2 made,
  `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`. It creates no schema, extension or role. The
  simplest way to satisfy this is a role that owns the database (what CNPG's `initdb` makes). On
  PostgreSQL 15 and later `public` is writable only by the database owner by default, so a role
  that merely connects needs `GRANT CREATE ON SCHEMA public` (or whichever schema its
  `search_path` starts with). The role also keeps `USAGE` and the table rights on what it made,
  and a later release's migration runs as the same role. The tables are named with the prefix
  `adam_`, so the database can be shared with other applications' tables but not with another
  coder release (two would share one ledger): give each release its own database.
* **The server is PostgreSQL 18 or later.** An older one is refused at startup (exit 78), before
  any DDL ([PostgreSQL 18](#postgresql-18)).
* **Reach the primary directly**, for example the `-rw` Service of a CNPG cluster. The runtime
  signals wake-ups and cancels with `LISTEN`/`NOTIFY` on the store's pool
  (`crates/adam-store-postgres`, `adam-notify-postgres`), which needs session-level connections;
  a transaction-mode pooler in front of it would break those signals (correctness does not depend
  on them, polling decides, but latency does). *Unverified*: not tried behind a pooler.
* The chart restricts only ingress (`networkPolicy`); egress to the database needs no rule here.
  A policy on the database's own namespace or pods must admit the coder's pods.

## Workspace placement

A run moves between workers at every step, and the coder keeps its worktree in one worker's
`/work`. With more than one worker and no plan, a run that lands on a worker without its
worktree silently forks into a second pull request. `workspace.placement` is the plan
([ADR 0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md)); the chart passes it to the
binary as `WORKSPACE_PLACEMENT` (`bin/adam-coder/README.md`, "Workspace placement").

| `workspace.placement` | `/work` | Env on the roles that run workers | Runs |
|---|---|---|---|
| empty (default) | a PVC per pod (`volumeClaimTemplates`, `persistence.*`) | none: the binary defaults to `shared`, which for one worker is the same thing | any worker; `replicaCount` above 1 refused |
| `isolated` | a PVC per pod, as above | `WORKSPACE_PLACEMENT=isolated`, `WORKER_ID` = pod name | pinned to the worker that first claimed them |
| `affinity` | one ReadWriteMany claim for all pods (`workspace.sharedVolume.*`); each worker uses `/work/<pod name>` | `WORKSPACE_PLACEMENT=affinity`, `WORKER_ID` = pod name | pinned |
| `shared` | the same one claim, used as it is by every worker | `WORKSPACE_PLACEMENT=shared` | any worker may step any run |
| `a2a-only` | refused | | |

* `WORKER_ID` comes from the downward API (`metadata.name`): the pod name of a StatefulSet
  is stable across restarts, which is what makes a pinned run find its worker again. It is set
  only for `affinity` and `isolated`, the placements that pin runs (the binary exits 78 without
  it); `shared` lets the process pick its own lease identity.
* With `config.role=control-plane` (a `combined` pod that runs no workers) neither variable is
  rendered, and a placement is not required for `replicaCount` above 1.
* `workspace.sharedVolume` (`existingClaim`, `storageClass`, `size`, `accessModes`, default
  `ReadWriteMany`) is used by `shared` and `affinity` only. With `existingClaim` the chart
  creates no claim. The claim it does create is annotated `helm.sh/resource-policy: keep`.
  The volume must be writable by uid/gid 10001: the chart sets `fsGroup: 10001`, which some
  network file systems ignore, so check the mount if a worker cannot create its folder.
  A scratch project outlives its run (it lives for the conversation, and the janitor never removes it: it holds unpushed
  work), so the volume also holds the projects of finished conversations until a later task takes them over
  (`config.extraEnv.SCRATCH_IDLE_DAYS` times their images, and removes no project). Size `size` for them.
* **Switching placement changes the volumes.** `volumeClaimTemplates` are immutable: going
  between the per-pod volume (empty, `isolated`) and the shared one (`shared`, `affinity`)
  needs `kubectl delete statefulset <release>-coder --cascade=orphan` before `helm upgrade`. The
  old per-pod PVCs stay, and their worktrees are not visible on the shared volume. Moving
  between `isolated` and empty, or `shared` and `affinity`, only adds or removes the env.
* **Upgrading from chart 0.4.x or earlier needs one extra step.** `podManagementPolicy` is immutable, and 0.5.0
  sets `Parallel` where 0.4.x set `OrderedReady`: every existing release, `replicaCount: 1` included, gets a 422
  (`updates to statefulset spec ...: Forbidden`) from `helm upgrade`, and Argo CD or Flux stays `OutOfSync`. Delete
  the StatefulSet once, keeping its pods, and upgrade; the new pods adopt the volumes:
  `kubectl delete statefulset <release>-coder --cascade=orphan` then `helm upgrade ...`. A fresh install needs
  nothing, and the upgrade does not interrupt a run in flight. The render also changes the `helm.sh/chart` label on
  every object, which changes the checksums of the ConfigMaps it labels (`run-pod`, `egress-allow`, and `extra-mcp`
  when any `mcp.*` value is set), so the coder and egress proxy pods roll once.
* Moving a running release from empty to a pinning placement is safe for runs in flight: a
  run with no owner is claimed, and so owned, by the first worker that steps it.

## Role

`config.role` (env `ROLE`) is for `topology: combined` only. It is empty by default: the
chart does not render `ROLE`, and the binary runs `all`, the A2A server and the workers in one
pod. Set it to `control-plane` or `worker` to make that one pod run only that half (a worker
answers `/healthz` on the same port, so the probes keep working, and serves no A2A). To run the
two halves as separate workloads, use `topology: split` instead: it sets `ROLE` itself and
refuses a non-empty `config.role`. See the crate README (`bin/adam-coder/README.md`,
"Roles") for what each role starts and needs.

A control plane needs no model, GitHub or workspace configuration, so with
`config.role=control-plane` the chart leaves out `MODEL_BASE_URL` (the literal, or the Secret key of `config.modelBaseUrlFromSecret`), `MODEL`,
`WORKERS`, `MAX_PARALLEL_TOOL_CALLS`, `MAX_TOOL_CALLS_IN_FLIGHT`, `MAX_MODEL_CALLS`, `MODEL_TOKENS_PER_MINUTE` (the last three have no chart value yet: set them with `config.extraEnv`; ADR 0065), `MAX_PROCESSES`, `MAX_GIT_PROCESSES`, `COMMAND_MEMORY_MAX`, `COMMAND_CPU_MAX`, `MAX_CHECK_CYCLES`, `CHECK_TIMEOUT_SECS`, `WORKSPACE_SWEEP_SECS`, `ALLOWED_REPO_HOSTS`, `GITHUB_API_URL`,
`PR_DRAFT`, `GIT_AUTHOR_*`, `WORKSPACE_ROOT`, `GITHUB_MCP_URL` and the GitHub MCP server sidecar, the GitHub App settings and key volume (`github.auth: app`) and the two secrets above (the helper
`coder.runsWorkers` in `templates/_helpers.tpl`). The render of `all` and `worker` is unchanged.
A `combined` control plane still mounts the `work` volume, because a StatefulSet's
`volumeClaimTemplates` are immutable; the `split` front has no volume at all.
`.github/workflows/coder.yml` runs kubeconform on the default, control-plane and split
renders, and `tests/render-check.sh` asserts all three.

## The GitHub MCP server: a sidecar

The coder reads GitHub through the official GitHub MCP server ([ADR
0017](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0017-a-github-app-works-on-every-account-it-is-installed-on.md), D4). Every pod that runs
workers (`all`, `worker`, and the StatefulSet of `topology: split`; **not** a control plane or the split front) has it as
a **native sidecar**: an init container with `restartPolicy: Always` named `github-mcp`, the coder's own image,
`github-mcp-server http --read-only --toolsets context,repos,issues,pull_requests --listen-host 127.0.0.1 --port 8082`.
It starts before the coder, is probed (`startupProbe`: an `exec` of `bash` that opens `127.0.0.1:<port>` inside the
container; a kubelet `tcpSocket` probe connects to the pod IP, which the server does not listen on, and failed every
start) before the coder starts, restarts on its own and stops
after the coder. It holds **no credential**: no Secret, no key, no `GITHUB_TOKEN`, no volume, and no environment but
`GITHUB_HOST` when `githubMcp.host` is set. It listens on loopback only, so nothing but the coder container reaches it,
and the coder sends it the token of each call. The coder is told where it is with `GITHUB_MCP_URL`
(`http://127.0.0.1:<port>`).

```yaml
githubMcp:
  enabled: true        # false renders no sidecar and no GITHUB_MCP_URL (the coder's own GITHUB_MCP_URL is then yours to set)
  port: 8082           # the shipped agent files name 8082: another port needs an agent folder that names it
  host: ""             # GITHUB_HOST of the server, for GitHub Enterprise: the first of config.allowedRepoHosts (not checked)
  resources: { requests: { cpu: 50m, memory: 64Mi }, limits: { memory: 256Mi } }
```

* **Kubernetes 1.37 or later**, the chart's floor ([ADR 0080](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0080-helm-4-and-kubernetes-1-37-a-hard-cutover.md)):
  `kubeVersion` in `Chart.yaml`, `helm template --kube-version 1.36.0` fails, and CI validates the renders with
  kubeconform against 1.37.0. Native sidecars (an init container with `restartPolicy: Always`) are GA since 1.33.
* `MCP_ALLOW_STDIO` stays on the roles that run workers for one release, for a consumer whose vendored agent folder
  still starts `github-mcp-server stdio` as a child process. The embedded files no longer do.
* `githubMcp.port` outside 1 to 65535 fails the render. A control plane renders none of it.

## GitHub: a token or an App installation

`github.auth` (default `token`) picks how the roles that run workers authenticate to GitHub
([ADR 0009](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0009-github-per-installation-read-through-mcp.md)); the binary
accepts exactly one (`bin/adam-coder/README.md`, "GitHub credentials").

* **`token`** is the chart as it was: `GITHUB_TOKEN` from the `ExternalSecret`
  (`externalSecrets.properties.githubToken`). The default render is byte for byte what it was
  (`tests/golden/combined.yaml`).
* **`app`** is a GitHub App. Set `github.app.id` (the application ID or the client ID),
  `github.app.privateKeySecret`, the name of a Secret in the release's namespace with one key, **`private-key.pem`**: the
  App's private key as GitHub gives it (PKCS#1) or PKCS#8, and **exactly one of**
  * `github.app.installationId`, a positive integer: the App is **pinned** to that one installation, which serves every
    repository (`GITHUB_APP_INSTALLATION_ID`; a deployment that works on one account), or
  * `github.app.owners`, a list of accounts (users and organisations; `*` for every account the App is installed on, which
    the coder warns about): **no pin**, the installation of each repository's owner is found with the App's key, and a
    token is minted for each, so one deployment works on several accounts (`GITHUB_APP_OWNERS`, [ADR
    0017](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0017-a-github-app-works-on-every-account-it-is-installed-on.md)). There is **no default
    list**: a public App can be installed by anyone, so the list, and not the installation, says which accounts the coder may
    act for. A list of names or a string separated by commas or spaces; compared without case.

  The chart mounts the key read-only at `/var/run/secrets/github-app` (mode 0440, group `fsGroup`) and sets
  `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_PATH` and the pin or the owners. `GITHUB_TOKEN` is neither
  rendered nor required, and the `ExternalSecret` has no entry for it. **The chart never holds the key**: make the
  Secret yourself, or with another `ExternalSecret`, for example
  `kubectl create secret generic coder-github-app --from-file=private-key.pem=app.pem`.

```sh
helm template coder deploy/coder --set github.auth=app --set github.app.id=1234567 \
  --set github.app.installationId=98765432 --set github.app.privateKeySecret=coder-github-app --set runPods.enabled=true
helm template coder deploy/coder --set github.auth=app --set github.app.id=1234567 \
  --set 'github.app.owners={acme,octocat}' --set github.app.privateKeySecret=coder-github-app --set runPods.enabled=true
```

The render fails, naming the value, for `github.auth` that is neither, and (for a role that runs workers, in app
mode) for an empty `github.app.id`, an `installationId` that is not a positive integer, **both `installationId` and
`owners`**, **neither of them**, an empty `privateKeySecret`, or **`runPods.enabled: false` without
`runPods.allowCommandsNextToSecrets: true`** (the key file would be next to the commands, [The access tiers](#the-access-tiers)). A numeric `id` or `installationId` from a values file keeps its
digits (Helm reads such numbers as floats; the chart converts them). A control plane renders no GitHub setting and no key volume in
either mode, and with `topology: split` only the worker StatefulSet has them. The coder reads the key at startup: after
rotating the Secret, restart the pods. The key is a second volume of the pod, beside the per-pod claim or the shared one
(`.github/workflows/coder.yml` runs kubeconform on the renders, with the pin and with owners; `tests/render-check.sh` asserts
them). *Unverified:* a live rollout against a real App; the renders are checked, not applied.

## Repositories

`config.allowedRepoHosts` (default `github.com`; env `ALLOWED_REPO_HOSTS`) lists
the hosts a task may name a repository on. The GitHub credential (`GITHUB_TOKEN`, or the App's installation token)
is only ever sent to those hosts: any other host, a local path or a URL with embedded credentials is
refused before git runs. For GitHub Enterprise add its host and set
`config.githubApiUrl` (env `GITHUB_API_URL`, default `https://api.github.com`) to
`https://<host>/api/v3`. `ALLOW_LOCAL_REPOS` is for development and tests and is not
exposed by the chart.

`github.createRepoOwners` (default empty; env `CREATE_REPO_OWNERS`, workers only) lists the owners the coder may
create repositories for, and **restricts** it to exactly those. Empty, a **GitHub App** that names its accounts creates for
them (`github.app.owners` as listed, or the pinned installation's account), and a **token** creates nothing: the
`create_repository` tool is off. **`github.app.owners: ["*"]` does not turn it on** (every account the App is installed on,
which anyone may add): list the owners here. The coder asks the person before every creation (not under the `bypass` access
tier below), makes the repository private and empty unless asked otherwise, and refuses an owner that is not allowed. A GitHub
App creates for organisations only; a token needs the `repo` scope.

### Uploads

`uploads.inlineMaxBytes` (env `UPLOADS_INLINE_MAX_BYTES`, every role that serves A2A; empty renders nothing and the agent uses 10 MiB, the orchestrator's `artifacts.maxFileBytes`) is the largest
file the agent sends inline: a larger one asks the orchestrator for a presigned upload slot. From 1 byte to
268435456 (256 MiB); set it to the orchestrator's `artifacts.maxFileBytes`. The card lists `uploads/v1` with no `params`, as the contract says. The agent folder's `limits.max_inline_upload_bytes` wins over it. Do not also set
`config.extraEnv.UPLOADS_INLINE_MAX_BYTES`: the chart refuses the render.

### The access tiers

The person picks an access tier for each message (`plan`, `edits`, `auto`, `bypass`; the default is `auto`;
[ADR 0036](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0036-the-coder-keeps-to-the-access-tier-the-person-picks.md)). **`accessTiers.max`** (env
`MAX_ACCESS_TIER`, every role; empty is `auto` and renders nothing) is the highest tier the deployment allows: the card lists the
tiers up to it, a message that names a higher one is refused, and the tools check it again. **`bypass` (renaming and deleting
repositories, no consent form for a repository) is opt-in**: set `accessTiers.max: bypass` only for a deployment whose GitHub
credentials you are willing to see used that way. Do not also set `config.extraEnv.MAX_ACCESS_TIER`: the chart refuses the render
(it would override the cap).

**The tier is not a boundary against a command.** With `runPods.enabled: false` (the default),
`run_command`, `run` and `run_checks` run **in the coder's own container**, as the user that holds the GitHub App's
private key (a mounted file, `/var/run/secrets/github-app/private-key.pem`; the chart always uses the file form). A command can read it, mint an installation token
and do whatever the App may, at any tier, a `plan` included. **So an App needs run pods: the chart refuses to render
`github.auth: app` with `runPods.enabled: false`, and the coder refuses to start that way (exit 78)**
([vymalo/another-adam-rs#120](https://github.com/vymalo/another-adam-rs/issues/120)). Set `runPods.enabled: true`
([below](#run-pods); [`examples/production.values.yaml`](examples/production.values.yaml) is a complete set of values that
`tests/render-check.sh` renders and asserts), or **accept the risk** with `runPods.allowCommandsNextToSecrets: true`, which the chart
renders as `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` (only when it is `true`, and on the roles that run workers; `config.extraEnv` may not set it).
Accepted, the coder starts and still logs the warning at every start. The failure is at `helm template`, not at the rollout: a GitOps
sync that fails keeps the running pods, where a coder that exits 78 would crash-loop. A token (`github.auth: token`), a control plane and
the front of `topology: split` are not affected. **A deployment that runs an App without run pods fails to render after this change**:
[upgrading an App deployment](../../docs/how-to/deploy-the-coder.md#upgrading-an-app-deployment) says what to set. (A follow-up, not done: run
local commands as a user that cannot read `/var/run/secrets`.)

### What the GitHub App must be granted

**GitHub's own rules decide at every tier**: an App without a permission is refused by GitHub, and the coder tells the person
what GitHub said. Grant the App what the tiers you want need:

| Repository permission | Level | The coder needs it to | Tier |
|---|---|---|---|
| Metadata | read | read a repository (always granted) | all |
| Contents | write | push branches; merge a pull request; delete its head branch | `edits`, `auto` |
| Pull requests | write | open pull requests, comment on them, read one before it merges it | `edits`, `auto` |
| Checks | read | read the check runs of a pull request's head commit before it merges (`GET .../commits/{ref}/check-runs`) | `auto` |
| Commit statuses | read | read the combined status of that commit (`GET .../commits/{ref}/status`) | `auto` |
| Workflows | write | push a branch that changes `.github/workflows/*` | `edits` |
| Administration | write | create (`POST /orgs/{org}/repos`, `POST /user/repos`), rename and delete a repository | `auto` (create), `bypass` (rename, delete) |

*Verified 2026-10-11*, `docs.github.com/en/rest/authentication/permissions-required-for-github-apps` (read through a summariser):
`PATCH` and `DELETE /repos/{owner}/{repo}` and the two repository-creation endpoints are under **Administration** (write); the
merge endpoint and the deletion of a ref are under **Contents** (write); reading a pull request is **Pull requests** (read), the
combined status is **Commit statuses** (read) and the check runs are **Checks** (read); **Workflows** and **Repository creation**
are permissions of their own on that page. *Unverified:* that **Workflows** is what GitHub checks for a push under
`.github/workflows` (the page names the permission and not the path), and whether creating a repository needs **Repository
creation** in addition to **Administration**. A token needs the `repo` scope for all of this, and `delete_repo` to delete
(*verified 2026-10-11*, `docs.github.com/en/rest/repos/repos`).

## Agent files

The served card lists `child-sessions/v1` (`explorer` and `reviewer` as sessions a person opens; `maxOpen` is `SESSION_MAX_OPEN`, 16 by default, which `config.sessions.maxOpen` sets). A person's round reads the workspace of the latest task of the context it was opened in, and every later round of the session reads the same one (ADR 0045 slice 7; [`bin/adam-coder/README.md`](../../bin/adam-coder/README.md#sessions-a-person-opens)). Roll the workers before the control plane (`topology: split`): a round for a helper an older worker does not know stays `working`.

The binary reads its prompt, card and skills from the folder `ADAM_AGENT_DIR` names, once, at startup
(`bin/adam-coder/README.md`, "Where the prompt and the card live"); unset, it runs the copy embedded in the
image, which is what this chart deploys. **The chart does not expose a folder**: it has no volume for one, and
`config.extraEnv.ADAM_AGENT_DIR` alone would name a path the pod does not have, which stops the pod with exit code
78. What the chart can add to the embedded files is MCP servers, as one extra file
([below](#extra-mcp-servers-web-search-and-context7)): the prompt and the card stay in the binary, so the chart and
the image cannot disagree about them.

## Extra MCP servers: web search and Context7

Two MCP servers the coder can have **in every conversation**, beside the GitHub one, both **off by default**. With
both off the render is byte for byte what it was (`tests/golden/combined.yaml`). The model sees their tools as
`websearch__<tool>` and `context7__<tool>`, listed in its `mcp.json` under the server ids `websearch` and `context7`.

| | `websearch` | `context7` |
|---|---|---|
| What | our web search server (Brave behind our own MCP pod, deployed by the `another-agentic-system` chart) | Context7, hosted (library documentation) |
| Turned on by | `mcp.websearch.url`: **the URL of the Service**, in cluster (empty is off) | `mcp.context7.enabled: true` (a boolean) |
| URL | the value, for example `http://<service>.<namespace>.svc.cluster.local:<port>/mcp` | `mcp.context7.url`, default `https://mcp.context7.com/mcp` |
| Header | `mcp.websearch.header: value`, default `Authorization: Bearer <token>` | `Authorization: Bearer <key>` (`mcp.context7.header` and `valuePrefix` are values too) |
| Secret env var | `SEARCH_MCP_TOKEN` | `CONTEXT7_API_KEY` |
| AWS property | `search_mcp_token` (`externalSecrets.properties.searchMcpToken`) | `context7_api_key` (`externalSecrets.properties.context7ApiKey`) |
| `optional` | `mcp.websearch.optional`, default `true` | `mcp.context7.optional`, default `true` |
| Optional | `mcp.websearch.tools`: an allow-list (a list; empty keeps every tool of the server) | `mcp.context7.tools`, for example `[resolve-library-id, query-docs]` |
| Plain `http` | needs `mcp.websearch.allowInsecure: true` (below) | needs the same opt-in |

```yaml
externalSecrets:
  key: prod/another-agentic/env        # the AWS secret that holds search_mcp_token and context7_api_key
mcp:
  websearch:
    url: https://<service>.<namespace>.svc.cluster.local:<port>/mcp   # the web search Service of the another-agentic-system release
    # url: http://...  needs  allowInsecure: true  (see below)
  context7:
    enabled: true
```

**How it works.** The coder reads one agent folder, and the image holds the shipped one only inside the binary. The
chart therefore does not copy it: with either server on it renders **one file of servers**, the ConfigMap
`<release>-coder-mcp` (`mcp.json` in the shape of the agent's, with only `websearch` and/or `context7`), mounts it
read-only at `/etc/adam/extra-mcp` in the pods that run workers (the combined pod, the split worker; not the front, not a
control plane), and sets `ADAM_EXTRA_MCP_FILE=/etc/adam/extra-mcp/mcp.json`. At startup the worker adds those servers to
the agent's own (`github`) before it connects them ([ADR 0018](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0018-extra-mcp-servers-are-a-file-merged-over-the-agents-own.md),
`bin/adam-coder/README.md`, "Extra MCP servers"); a name clash with one of the agent's own servers stops it (exit 78). A
change to the file rolls the pods (`checksum/extra-mcp`): the file is read at startup only, and a changed tool set can
fail the replay of a run that is mid-turn, as any deploy of new code can
([ADR 0004](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0004-agent-folders-at-run-time.md)). The rendered entries:

```json
"websearch": { "type": "http", "url": "<mcp.websearch.url>", "headers": { "Authorization": "Bearer ${SEARCH_MCP_TOKEN}" }, "optional": true },
"context7":  { "type": "http", "url": "https://mcp.context7.com/mcp", "headers": { "Authorization": "Bearer ${CONTEXT7_API_KEY}" }, "optional": true }
```

`tests/render-check.sh` parses the rendered file with `jq`. The same entries, in a file next to the agent's, were loaded by
`adam_assembly::AgentDef::with_extra_mcp_file` (tests in `crates/adam-assembly/tests/extra_mcp.rs`): the same parser as
`mcp.json`, the `${VAR}` references `CONTEXT7_API_KEY` and `SEARCH_MCP_TOKEN`.

**Order of operations: put the AWS properties in place before turning an option on.**

1. Add `search_mcp_token` and/or `context7_api_key` to the AWS secret `externalSecrets.key` names
   (`prod/another-agentic/env`). Check them: an **empty value** is refused by the binary (below).
2. Make sure the web search Service is up and its token is the one you stored.
3. Then set `mcp.websearch.url` / `mcp.context7.enabled`.

What happens when you do not:

* **A property that is missing in AWS fails the whole ExternalSecret sync**: External Secrets does not create the Secret
  with the keys it could read, it reports the error and keeps the previous Secret. The existing keys (`MODEL_API_KEY`,
  `GITHUB_TOKEN`, `A2A_BEARER_TOKENS`) stop being refreshed too, so a rotation of those is frozen until the property is
  there. This is why the properties come first.
* **A key that is missing from the Secret** (the Secret exists but the sync has not added the key yet) leaves the new pods
  in `CreateContainerConfigError`; the pods that are running keep running.
* **An empty value** (the property exists and is blank) is not sent: the binary refuses a header whose `${VAR}` is empty. A
  required server stops the worker (exit 78, naming the variable, never the value); an `optional` one is skipped with a
  warning (`the optional MCP server is skipped`), so web search is silently absent until the value is fixed. Look for that
  line in the worker's log.

**Optional servers.** Both are `optional: true` by default (`mcp.websearch.optional`, `mcp.context7.optional`): a
third party that is down, a key with no value, a refused credential or an allow-list that names a tool the server lacks is
**skipped with a warning** and the worker starts without it, instead of exiting 69 and crash-looping the coder. The coder
does not retry later: its tools exist from the next restart. Set `optional: false` for a server the coder must not run
without.

**The trust boundary.**

* **The keys are never chart values.** They come from the `ExternalSecret` (`SEARCH_MCP_TOKEN`, `CONTEXT7_API_KEY`) into the
  environment of the roles that run workers only, and the file holds `${SEARCH_MCP_TOKEN}` and `${CONTEXT7_API_KEY}`,
  expanded when a worker starts. The ConfigMap has no secret in it. `valuePrefix` is plain text (`Bearer `): a `${` in it
  fails the render. With `externalSecrets.enabled: false` the render fails too, because a key has nowhere else to come from.
* **The binary keeps those keys from repository code.** Every `${VAR}` a `mcp.json` names (the agent's own and this file's)
  is hidden from every process a run starts (a repository's checks, `run_command`, `run`), and its value is scrubbed from
  tool output, errors and steps, so the model never sees it (commits are not scrubbed). The coder's own `git` starts from an
  empty environment, and the process is non-dumpable, so a child cannot read `/proc/<pid>/environ`. What remains (the token
  of the one `git` invocation that fetches or pushes, a proxy URL with a password, a process with `CAP_SYS_PTRACE`) is listed
  in `bin/adam-coder/README.md`, "Extra MCP servers" and [ADR 0018](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0018-extra-mcp-servers-are-a-file-merged-over-the-agents-own.md).
* **All the properties are read under `externalSecrets.key`.** Set it to the AWS secret that holds `search_mcp_token` and
  `context7_api_key` (and the coder's own properties, or point them at the properties of that secret).
* **The URL of a server is no secret** and the render refuses one with a user name, a password, a `${VAR}` or a scheme other
  than `http`/`https` in it (a URL reaches the logs).
* **Plain `http` is an explicit opt-in, never automatic.** The coder refuses a plain `http` URL to another machine unless
  `MCP_ALLOW_INSECURE=true`. The render **fails** for such a URL (websearch, or a Context7 URL you override) without
  `mcp.websearch.allowInsecure: true` (the chart then sets `MCP_ALLOW_INSECURE=true` on the workers) or the deployment's own
  `config.extraEnv.MCP_ALLOW_INSECURE: "true"` (the chart then sets nothing, so it is not duplicated). **That variable is one
  switch**: it applies to every MCP server of the agent, and to the thread-tools endpoints that A2A senders announce
  (`serve.rs`, `adam-ui`'s thread-tools client), and the bearer crosses the network in the clear. Serve the Service over `https`
  where you can; an `https` or loopback URL needs none of this.
* **Context7 is hosted**: its API key goes out of the cluster, in an `Authorization` header over HTTPS, and what the model
  asks of it (a library name, a question) is sent to Context7.

**NetworkPolicy.** The chart's `NetworkPolicy` restricts ingress only (`policyTypes: [Ingress]`), so egress from the coder to
the web search Service (same namespace or another) and to `mcp.context7.com` on 443 is allowed with nothing added;
`tests/render-check.sh` asserts that no `Egress` rule appears when they are on. Do not add `Egress` to that policy without
adding both. The web search Service's own `NetworkPolicy` (in the `another-agentic-system` chart) must admit the coder's
pods, and a cluster-wide default-deny egress is the cluster's to open for Context7's host.

**The GitHub sidecar's port.** The agent's own `mcp.json` names the `github` server at `http://127.0.0.1:8082/`, and the coder
refuses a `github` URL whose origin is not `GITHUB_MCP_URL`. `githubMcp.port` sets `GITHUB_MCP_URL` and the sidecar's port
but not the embedded file, so **any value other than 8082 stops the worker (exit 78)** until the agent's files name that
port: this was already so before the extra servers, and the extra file never touches `github`.

**Facts about Context7**, *verified 2026-10-04* in Context7's documentation
(<https://context7.com/docs/resources/all-clients>, <https://github.com/upstash/context7>): the remote MCP endpoint is
`https://mcp.context7.com/mcp` (`/mcp/oauth` is its OAuth variant); the API key is sent as `Authorization: Bearer
YOUR_API_KEY` (the documentation's configurations for the clients it lists use that header, not a `CONTEXT7_API_KEY`
header); its tools are `resolve-library-id` and `query-docs`. *Unverified*: that the server accepts a key obtained
from the dashboard for every plan, and the web search server's own header and tool names (the system side is built in
parallel): `mcp.websearch.header`, `valuePrefix` and `tools` are values for that reason. *Unverified*: how External Secrets
behaves for a missing property beyond what its documentation says (the sync fails and the Secret is not updated); not tried
on the cluster.

## Push notifications and the card's signature (`a2a.*`)

Two optional features of the A2A server, **both off by default**; with both off they add nothing
(`tests/golden/combined.yaml` is the default render, which since 0.5.0 carries `podManagementPolicy: Parallel` and the
`helm.sh/chart: coder-0.5.0` label). They belong to the pod that serves A2A: the StatefulSet with `topology: combined`, the front
Deployment with `topology: split` (the worker renders none of it). Design and what a client sees:
[ADR 0030](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0030-a2a-push-notifications-list-tasks-extended-card-signatures.md),
[the A2A server](../../docs/reference/a2a-server.md#push-notifications).

| Value | Environment | Effect |
|---|---|---|
| `a2a.push.allowedUrls` (a list) | `A2A_PUSH_ALLOWED_URLS` (joined by commas) | **turns push notifications on** and is the whole policy: URL prefixes (`https://hooks.example.com/a2a/`) or hosts (`hooks.example.com`, `*.example.com`, `host:8443`). A client's webhook that matches none, is not `https` or resolves to a private address is refused. Entries are not secrets (they show in the pod's environment) |
| `a2a.push.allowPrivateAddresses` | `A2A_PUSH_ALLOW_PRIVATE` | development only: loopback, private and link-local webhooks and `http` to loopback. The render refuses it without `allowedUrls`, and refuses an `http://` entry without it |
| `a2a.push.giveUpAfterSecs`, `a2a.push.requestTimeoutSecs` | `A2A_PUSH_GIVE_UP_AFTER_SECS`, `A2A_PUSH_REQUEST_TIMEOUT_SECS` | how long a notification may keep failing before delivery to that webhook is abandoned (1 to 604800, default 3600), how long one request may take (1 to 120, default 15) |
| `a2a.cardSigning.secretName` | `A2A_CARD_SIGNING_KEY_FILE` | **turns the signature on**: the name of a Secret in the release namespace with one key, `private-key.pem` (PKCS#8 PEM, ECDSA P-256 or Ed25519: `openssl genpkey -algorithm ed25519`). Mounted read-only at `/var/run/secrets/card-signing` (mode 0440, group-readable by the runtime user); read at startup, so a rotated key needs a restart; the server serves the public key at `/.well-known/jwks.json` |
| `a2a.cardSigning.keyId`, `a2a.cardSigning.jku` | `A2A_CARD_SIGNING_KEY_ID`, `A2A_CARD_SIGNING_JKU` | the signature's `kid` (default: the key's thumbprint) and `jku`; they need `secretName` |

The chart never carries the key (the same pattern as `github.app.privateKeySecret`: a Secret you or an `ExternalSecret`
manage). Webhook credentials are **the clients'**, stored in the coder's database as given (clear text: protect the database),
never in values. The pods need egress to the webhook hosts (the chart's `NetworkPolicy` is ingress only). Pushes need a
control plane that runs for as long as a task does: delivery is a loop in the pod that serves A2A, and replicas share it by
leases. `extraEnv` may not set `A2A_PUSH_ALLOWED_URLS` or `A2A_CARD_SIGNING_KEY_FILE` while the value that sets it is on. The
extended agent card needs no value: it is `card.extended` in the agent's folder.

## The activity port (`activity.*`)

`GET /internal/activity` says how busy the coder is (`{"busy": N, "nextDueAt": "..."}`, no run content), for a caller
that scales the service. **Off by default**, and then nothing of it is rendered (the goldens do not move): the route is on
the A2A port behind the A2A tokens, a form that is **deprecated**. On, the route has a port of its own and tokens of its own,
so its caller holds no A2A token and gets no path to the A2A port
([ADR 0083](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0083-the-activity-route-has-a-listener-and-tokens-of-its-own.md)).

| Value | Renders | Effect |
|---|---|---|
| `activity.enabled` | `ACTIVITY_LISTEN_ADDR`, `ACTIVITY_BEARER_TOKENS`, a container port and a Service port `activity` | **turns it on**: the pods the Service selects (the StatefulSet, or the front with `topology: split`) serve the route alone on `activity.port`; the A2A port stops serving it |
| `activity.port` (8081) | `ACTIVITY_LISTEN_ADDR=0.0.0.0:<port>` | not 8080 (A2A) nor `githubMcp.port` |
| `activity.tokensSecret.name`, `.key` (`ACTIVITY_BEARER_TOKENS`) | a `secretKeyRef` | **required**: a Secret you (or another ExternalSecret) manage, comma-separated tokens under `key`. The chart never takes a token as a value, and refuses `ACTIVITY_*` in `config.extraEnv`. A token that is also an A2A token makes the process exit 78 |
| `activity.allowedNamespace` | a second ingress rule of the NetworkPolicy | **required** with `networkPolicy.enabled`: that namespace reaches `activity.port`, and only it |

**The render is a contract**: another-agentic-platform renders its parity goldens from this chart, so a change to what it
renders for these values is said in the pull request.

## Swagger UI

Every A2A server serves Swagger UI at `/docs` and its OpenAPI document at `/openapi.json`, both public, both bindings
(JSON-RPC and HTTP+JSON) behind the bearer token
([ADR 0031](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0031-swagger-ui-and-the-a2a-rest-binding.md)). The chart adds **no route** to them: the
Service stays ClusterIP and in-cluster. Reach them with a port-forward to the Service (the pods that serve A2A):

```sh
kubectl -n another-agentic-system port-forward svc/coder 8080:8080
# then open http://127.0.0.1:8080/docs, press Authorize and paste a token from A2A_BEARER_TOKENS
```

Try it out calls the address the page was opened from, so it works through the port-forward; the `curl` a streaming
operation shows uses the card's URL (`PUBLIC_URL`), replace it with `http://127.0.0.1:8080`. To turn the docs off set
`config.extraEnv.A2A_DOCS: "false"`. *Unverified:* that the chart's ingress-only `NetworkPolicy` lets a port-forward
through (it reaches the pod through the kubelet, not from another namespace); this was not tried on the cluster.

## Run pods

`runPods.enabled: true` ([ADR 0019](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0019-a-runs-processes-in-a-pod-of-their-own.md)) runs the processes of each active
run, the project's checks, the commands that look around and everything they start, in **a pod of the run's own**, so that a build is bounded by
a pod's memory and not by the coder's. The files, git and every credential stay in the coder pod, which then needs about 1Gi instead of 6Gi.
**Off by default, and then invisible**: the render is the golden `tests/golden/combined.yaml`, byte for byte (the chart version moved to 0.3.0, the one
line that differs). Nothing of it is rendered for a control plane (`config.role: control-plane`), which starts no commands.
**With `github.auth: app` it is required**, unless `runPods.allowCommandsNextToSecrets: true` accepts that a command can read the
App's key ([The access tiers](#the-access-tiers)); the value is `false` by default, is rendered as `ALLOW_COMMANDS_NEXT_TO_SECRETS=true`
only when it is `true`, and should be removed when run pods are on.

What it renders, and why each is there:

| Object | What |
|---|---|
| `ConfigMap` `<release>-coder-run-pod` | the pod every run pod is made from (`pod.yaml`), mounted in the coder pod at `/etc/adam/run-pod` and named by `RUN_POD_TEMPLATE_FILE`: the workspace image by tag **and digest**, `requests: {cpu: 250m, memory: 512Mi}`, `limits: {memory: 2Gi}`, `CARGO_BUILD_JOBS=2`, uid 10001 non-root with no escalation and every capability dropped, no service account token, no model key and no Secret reference (ADR 0038), the coder's workspace claim at `/work` **whole, which the coder replaces by the run's own mounts** ([below](#what-a-run-pod-sees)), and an init container that copies `adam-exec`, alone, out of the coder's image into a read-only `emptyDir` at `/opt/adam/bin`. The coder adds the name, labels and annotations and narrows the `/work` mount; it refuses to start when the run container does not mount a volume at its `WORKSPACE_ROOT` once and whole; a changed template is a deploy (a checksum annotation) |
| `PriorityClass` `<release>-run`, `ResourceQuota` | the class is value 0 with `preemptionPolicy: Never` and exists to be **scoped by**: a quota cannot select pods by label, only by priority class. The quota (`limits.memory: 8Gi`, `pods: 4`) counts the run pods and nothing else; a pod beyond it is refused (403 `exceeded quota`) and the coder waits for a slot (`runPods.waitSecs`, refused below `runPods.idleSecs + 62`). `runPods.priorityClassName` names a class you manage instead (then none is rendered) |
| `ServiceAccount`, `Role`, `RoleBinding` | the coder pod's own ServiceAccount (its token is a projected volume mounted in the coder container alone: the pod automounts none, so neither the git sandbox nor the GitHub MCP sidecar has it; the front of `topology: split` and every run pod mount none) may `create`, `delete`, `get`, `list` and `watch` pods and `create` and `get` `pods/exec` (kube's exec is a WebSocket, which the API server authorizes as a GET: *unverified*, from memory), and nothing else: no Secret, no ConfigMap. `runPods.serviceAccount.name` names one you manage |
| `ValidatingAdmissionPolicy` and its binding | **the guard that lets the coder make pods without being able to read the namespace's other Secrets.** Matched to pods created by that ServiceAccount, in this namespace, it denies a pod that lacks the run labels or the priority class, uses an image other than `runPods.image`, the tools image and `admissionPolicy.extraAllowedImages` (**or, for the `run` container alone, an image that starts with a prefix of `runPods.repositoryImages.allowedPrefixes`**: the init containers keep the exact list), has a volume other than an `emptyDir`, the work claim and the claims `cache.allowedClaims` names (so no `hostPath`, and **no Secret volume**), references **any Secret a container can read** (a `secretKeyRef`, or a Secret by `envFrom`: since ADR 0038 a run pod reads none, so the policy no longer names the ExternalSecret's Secret or a key), names a pull secret the chart did not render (`imagePullSecrets` of the values, none by default; a ServiceAccount you name with `runPods.serviceAccount.name` must carry no pull secret that is not in that value, because the cluster adds a ServiceAccount's pull secrets to the pod before the policy looks), is privileged or may escalate, may run as root (a `runAsUser` other than 0 and `runAsNonRoot` are required explicitly), uses the host's network, PID or IPC namespace, or does not set `automountServiceAccountToken: false`. `failurePolicy: Fail`. Without it the RBAC alone would let the coder make any pod in its namespace, so **the chart refuses to turn it off** unless `admissionPolicy.disableAcknowledged: true`, and the chart's `kubeVersion` refuses a cluster older than 1.37 (ADR 0080) |
| `NetworkPolicy` `<release>-coder-run-pods` | **deny by default** ([ADR 0042](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0042-run-pods-reach-the-internet-through-an-egress-proxy.md)): no ingress; egress to DNS, to the egress proxy's pods on TCP 3128 and to `networkPolicy.extraEgress` (an in-cluster target such as a model gateway), and nothing else. There is no rule for the internet and no value that adds one: `networkPolicy.enabled: false` is refused. No rule names an IPv6 range, so IPv6 egress is denied |
| a `git-sandbox` container in the coder pod, and a projected token volume | **the git sandbox**, where the coder's local git runs because a repository's configuration can name a program: [below](#the-git-sandbox) |
| `Deployment`, `Service`, `ServiceAccount`, `ConfigMap`, `PodDisruptionBudget`, `NetworkPolicy` `<release>-coder-egress` | **the egress proxy**, the one way out of a run pod: [below](#the-egress-proxy) |

The coder pod gets `RUN_ENVIRONMENT=kubernetes`, `RUN_POD_TEMPLATE_FILE`, `RUN_POD_NAMESPACE` (its own, by the downward API), `RUN_POD_INSTANCE` (the release),
`RUN_POD_CONTAINER`, `RUN_POD_READY_TIMEOUT_SECS` (600: the first pull of the 2.92 GB image on a node), `RUN_POD_IDLE_SECS` (900) and `RUN_POD_WAIT_SECS` (1020: it
outlasts the idle life, the 60 s sweep and the 2 s delete grace — 900 + 60 + 2 — so a run never gives up while a slot is about to free; the chart refuses a
smaller wait, and when nothing frees it stalls the whole 1020 s, 17 minutes, before the tool fails), a
`WORKER_ID` from the pod name (a worker sweeps only its own idle pods), the ServiceAccount, `GIT_SANDBOX_SOCKET` (the socket of [the git sandbox](#the-git-sandbox)), and **`runPods.coderResources`
(a 1Gi memory limit) instead of `resources`** (6Gi), which is untouched while run pods are off. Set `runPods.coderResources: null` to keep `resources`. The git that
used to run in the coder's memory runs in the sandbox now, which has a memory limit of its own (`runPods.gitSandbox.resources`, 1Gi).

**A repository's own image.** `runPods.repositoryImages.allowedPrefixes` is empty by default: the run pods use the template's image and the coder never offers
`use_repository_environment` ([ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)). With a prefix, the
chart renders `RUN_POD_REPOSITORY_IMAGES` on the workers and the admission policy admits an image that **starts with** a prefix **for the `run` container
alone**; the init containers keep the exact list of `runPods.image`, the tools image and `admissionPolicy.extraAllowedImages`. A prefix must end with `/` (a
registry path, `ghcr.io/acme/`) or `:` (a tag, `ghcr.io/acme/tool:`): a bare host would admit a look-alike (`ghcr.io` admitting `ghcr.io.evil.com`), and the chart
refuses it, and `*` and `${...}` too. A repository's `devcontainer.json` that names such an image in `customizations.adam.image` or `image` moves its run pod to
it; a configuration that only builds (a Dockerfile, features) or uses Compose is refused in words. The pod's user, mounts, resources, network and runtime class do
not move, and the chart's pull secrets are the only ones. This is the one value whose render changes nothing when it is empty: `tests/render-check.sh` compares
the default and the run-pods renders with the goldens.

**Where `/work` comes from.** The run pod mounts the parts of the coder's workspace volume it needs at the same paths ([below](#what-a-run-pod-sees)), so a path means the same in both; the template names the claim:

* `workspace.placement: shared` or `affinity` (a `ReadWriteMany` volume): the run pod mounts that claim, on any node.
* The default, a `ReadWriteOnce` claim of the coder pod (`work-<release>-coder-0`; `isolated` too): the template adds a **required pod affinity** to the coder pod
  (`topologyKey: kubernetes.io/hostname`), so the run pod lands on the node that has the volume attached. **Unverified: that Longhorn lets two pods on one
  node mount one `ReadWriteOnce` volume.** Kubernetes' definition of `ReadWriteOnce` is one *node*, which allows it; the owner checks it on the cluster.
  More than one replica with these claims is refused (a run pod mounts one claim).

### What a run pod sees

A run pod sees its own run and nothing of any other ([ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md), proposed). The template
mounts the claim once, whole, at `/work`; the coder replaces that one mount, for each pod, by `subPath` mounts at the same paths:

| Mount | Mode |
|---|---|
| `workspaces/<run>`, the run's slots | read-write |
| `workspaces/<run>/<slot>`, each slot (a worktree or a scratch project), on top of the run's directory | read-write (the slot's directory is a mount point: the pod cannot rename, move, remove or exchange it) |
| `git/<host>/<owner>/<repo>.git`, the mirror of each worktree slot | **read-only** |
| that mirror's `worktrees/<name>` (`<run>+<slot>`), the worktree's own `HEAD` and `index` | read-write, on top of the mirror |
| that directory's `HEAD`, `commondir`, `gitdir` and `logs` | **read-only**, on top of that (a bind mount of a file or a directory cannot be written, renamed over, replaced by a link or removed from the pod) |

No `meta/`, no other run, no other mirror. Git in the pod reads and refreshes its index; whatever writes an object, a ref or the mirror's
configuration (`git add`, `commit`, `stash`, `reset`, `tag`, `branch`, `config --local`, a hook installer) fails there, and so does moving `HEAD`
(`git switch --detach`: it appends to the read-only reflog), and the coder commits. A slot
the run adds later (a repository, a scratch project) needs a pod made again: when no command runs in it the coder does it at once, right after it adds the slot, and when one does the tool says so and the next command waits for it to end
(`RUN_POD_WAIT_SECS`) like it waits for a quota slot. A pod made by an earlier release is made again the same way, and so is the pod of a run whose slot was lost and added again (the mounts follow a directory, and the slot's directory in the mirror is a new one under the same name). Limits (ADR 0041): the mirror of a
repository is shared by everyone who works on it, so their unpushed `agent/*` branches and worktree directories in it can be read; a cache claim
the deployment admits ([The package cache](#the-package-cache)) is writable by every run that mounts it; a run pod holds no model key and no Secret a container can read (ADR 0038); the pull secrets are the chart's own. `runPods.enabled` no longer needs `externalSecrets.enabled`.

**Checked by:** `tests/render-check.sh` (each object, the pod template, every rule of the policy, the quota's scope, the values and the refusals; the render is
`tests/golden/run-pods.yaml`), kubeconform on the renders (`.github/workflows/coder.yml`), and the `run-pods` job of `.github/workflows/ci.yml`, which applies the
objects to a `kind` cluster and runs the environment against it as the coder's ServiceAccount (`tests/kind-run-pods.sh`): a pod from the template, commands
in it, a kill, the idle sweep, the policy refusing nineteen changes to the pod, the quota refusing the fifth, and a run pod that sees only its own run on a volume the script
seeds with two runs of one mirror, and whose slot it cannot rename, remove or replace (*verified 2026-10-27*: run 40456829784, job 122032008830), and, new with the egress proxy, the network policies: [below](#the-egress-proxy), and `tests/kind-cache-isolation.sh` (no shared cache: a file one run writes under `/cache` is invisible to another, the control that two pods on one claim do share it, and the policy admitting only `cache.allowedClaims`). `tests/git-in-run-pod.sh` runs real git in the pod's mounts (including the read-only `HEAD`, `commondir`, `gitdir` and `logs`: it writes, renames, replaces and removes them as the pod's uid, and the slots as mounts of their own: it renames, removes and exchanges them and gets `EBUSY`) as bind mounts in a private mount
namespace (needs root; CI runs it before the kind job). It does not run the coder over a model. **Unverified on the cluster:** its Kubernetes version (1.37 or later, ADR 0080), Longhorn
sharing a `ReadWriteOnce` volume on one node, the pod and service CIDRs, that its CNI enforces NetworkPolicy (kind's, kindnet, does, and the job fails when it does not), and the HTTP status of an admission refusal (the
coder treats 403, 422 and 400 as the deployment's mistake).

### The git sandbox

`git` runs what a repository's configuration names: a `filter.<x>.clean`, a `core.fsmonitor`, a `diff.<x>.textconv`. Some repositories are the run's own (a scratch
project's `.git/config`, an embedded repository in a worktree), and git has no switch that turns the programs off or a way to override them by name. So the
coder's own `git status`, `git add -A` and `git diff` would run a person's program in the coder's container, as the user that can read the GitHub App's key and, in the
environment of its other processes, the model key and the database URL. With run pods on, **those commands run in a second container of the coder pod where none of that
is readable** ([ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md), open decision 6, closed 2026-10-27; issue
[#118](https://github.com/vymalo/another-adam-rs/issues/118); the server and the relay are [`crates/adam-git-sandbox`](../../crates/adam-git-sandbox/README.md)).

```mermaid
flowchart LR
    subgraph pod["the coder pod (no shareProcessNamespace: two PID namespaces)"]
        subgraph coder["coder container"]
            c["adam-coder<br/>holds: the App's key file, MODEL_API_KEY, DATABASE_URL,<br/>A2A_BEARER_TOKENS, the service-account token"]
        end
        subgraph sandbox["git-sandbox container (native sidecar)"]
            s["adam-git-sandbox, then git<br/>holds: nothing secret. Read-only root file system"]
        end
        work[("work volume<br/>/work in both")]
        sock[("emptyDir<br/>/run/git-sandbox/git.sock")]
    end
    c -- "status, add, diff, commit, worktree, config, apply" --> sock
    sock --> s
    c --- work
    s --- work
    c -- "fetch, push, ls-remote (carry the token)" --> remote["the git host"]
```

| | coder container | `git-sandbox` container |
|---|---|---|
| Image | `image.*` | the same (`adam-git-sandbox` and `adam-git` are in it) |
| User | the pod's `runAsUser` | the same: the pod's setting applies to both, the container sets none of its own |
| Work volume | `/work` | `/work`, the same path (the commands carry paths) |
| Secrets | the App's key file, `MODEL_API_KEY`, `A2A_BEARER_TOKENS`, `DATABASE_URL` | **none**: no Secret volume, no `envFrom`, no variable from a Secret |
| Service-account token | a projected volume (`kube-api-access`: token, the cluster's CA, the namespace) at `/var/run/secrets/kubernetes.io/serviceaccount` | **none**: the pod sets `automountServiceAccountToken: false` |
| Other volumes | the pod template, the extra MCP file, the card-signing key | **none**; its `/tmp` is its own `emptyDir` in memory (`runPods.gitSandbox.tmpSize`) |
| Socket | `GIT_SANDBOX_SOCKET=/run/git-sandbox/git.sock` | `GIT_SANDBOX_LISTEN`, the same `emptyDir`, mode `0600` |
| Root file system | writable | read-only; no escalation, no capability, the default seccomp profile |
| Memory | `runPods.coderResources` | `runPods.gitSandbox.resources` (1Gi limit, required) |

* **A native sidecar** (an init container with `restartPolicy: Always`, the first of them): it starts before the coder after a startup probe that runs `adam-git --version`
  through the relay in the work volume's root, so the coder never starts to a sandbox that does not answer, and it stops after the coder, so a step the coder finishes on SIGTERM
  still finds it. A liveness probe asks the same every 30 s (six failures restart it: a sandbox saturated by hung commands is restarted, which kills them). Kubernetes 1.37 or later (the chart's floor), as for
  the GitHub MCP sidecar.
* **Which commands go where** is the coder's ([`adam-workspace`](../../crates/adam-workspace/README.md#where-git-runs-the-git-sandbox)): everything that carries no credential goes to
  the sandbox, and a sandbox that cannot be reached is an error and never a fallback; `fetch`, `push` and `ls-remote` stay in the coder, on the bare mirror, after the mirror's
  configuration has been put back to what the workspace writes.
* **Values** (`runPods.gitSandbox`): `resources` (a memory limit is required), `tmpSize` (`64Mi`), `maxCommands` (`GIT_SANDBOX_MAX_COMMANDS`, 64). There is **no switch to turn it off**: it is on with
  `runPods.enabled`, the mode where a run's commands leave the coder's container too. `config.extraEnv` may not set `GIT_SANDBOX_SOCKET` while it is on.
* **Without run pods nothing changes and nothing is protected**: no sandbox container, no `GIT_SANDBOX_SOCKET`, the pod automounts no token (as it did not), and git runs in the coder's
  container next to the secrets, as the run's commands do. A deployment that runs its own sandbox sets `GIT_SANDBOX_SOCKET` in `config.extraEnv` itself.
* **Upgrading from a chart that gave run pods the model key (ADR 0038): move the pod template and the coder pin together.** The coder now
  refuses, at startup (exit 78, `<template path>: container run has the variable MODEL_API_KEY from a Secret (secretKeyRef): a run pod
  holds no Secret (ADR 0038), so a template from an older chart that gives the model key must be replaced`), a template with any `secretKeyRef`,
  `envFrom` Secret or Secret volume in a container or init container. A template that names no Secret but whose init container still copies
  `/opt/adam/bin/opencode` (`cp -L /opt/adam/bin/adam-exec /opt/adam/bin/opencode /tools/ ...`) starts, and every run pod then fails in its
  init container (`cp: cannot stat '/opt/adam/bin/opencode'`, the new image has none): no run starts. An operator that mirrors this chart (the
  platform's) must render the new template before, or with, the new coder image.
* **Upgrading** a deployment that has run pods on: the coder rolls once. The GitHub MCP sidecar no longer has the service-account token (it never needed it), and the coder container
  reads its token from the projected volume (`kube-client` 4.2.0 reads `/var/run/secrets/kubernetes.io/serviceaccount/{token,ca.crt,namespace}` and re-reads the token file at
  most every 60 s, so the kubelet's rotation reaches it: *verified 2026-10-27* in its source, `config/incluster_config.rs` and `client/auth/mod.rs`; `adam-kube-exec` reads the same files). A `GIT_CONFIG_GLOBAL` file that the deployment names must exist in the sandbox too (the same image).

**Not covered** (ADR 0041): a program the sandbox runs can still **read and write the whole work volume**, every run's files and every mirror, as the coder's git could (closing that needs
git per run, in the run pod, with another commit path), and the integrity of other people's branches in a shared mirror waits for a mirror per person
([#122](https://github.com/vymalo/another-adam-rs/issues/122)); a writer already in the sandbox can change the mirror's configuration between the repair and a network command's read of it
(a window inside one task, under the mirror lock); local mode and run pods off.

**Checked by** `tests/render-check.sh` (the sandbox exists with run pods and not without, in no role that starts no commands; no Secret volume, `envFrom` or variable from a Secret; the
work volume at the same path; no user of its own, the pod's applies to both; a read-only root file system; the token a projected volume of the coder container alone and the pod automounting
none; no `shareProcessNamespace`; the coder's `GIT_SANDBOX_SOCKET`; the refusals; each broken on purpose once) and the `run-pods` job (`tests/kind-run-pods.sh`, with
`tests/git-sandbox-vector.sh`): on a pod made from this chart's StatefulSet, with canaries for the App's key, the model key, a bearer token and the database URL, the sandbox has no token,
no key, no mount of a secret, none of the canaries in its environment and no view of the coder's processes (its process 1 is its own `tini -- adam-git-sandbox`); the coder container
has them, and its token is accepted by the API server; a commit through the socket is the same commit in both; and a scratch project whose `.git/config` names a clean filter and an
`core.fsmonitor` that write what they can read to a marker runs them **in the sandbox** under `adam-git add -A`, with a marker that holds none of the canaries, where the same
program run by plain git in the coder container (the control) reads all of them. *Unverified* until CI has run it: no cluster exists where this was written.

### The egress proxy

A run pod has **no way to the internet but one**: `adam-egress`, an HTTPS-only forward proxy ([`bin/adam-egress`](../../bin/adam-egress/README.md), [ADR 0042](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0042-run-pods-reach-the-internet-through-an-egress-proxy.md)),
which the chart runs from the coder's own image (`image.*`: no other image to pin) whenever `runPods.enabled` is on. It accepts `CONNECT host:443` to the hosts on its
allow-list and nothing else, resolves the name itself, and connects only to public IPv4 addresses. The template sets `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy`
to its Service (`http://<release>-coder-egress.<namespace>.svc:3128`, or the chart's full name and `-egress`) and `NO_PROXY` and `no_proxy` to `localhost,127.0.0.1`; curl and npm
read them (tried by the kind job), git, cargo, pip and go are documented to (*unverified* here). **A tool that ignores them gets no connection**, because the run pods' policy has
no rule for the internet. Plain `http://` through the proxy is answered `403` "only HTTPS through CONNECT". There is no switch to turn it off.

| Value (`runPods.egressProxy.`) | |
|---|---|
| `allow` | the hosts a run pod may reach. Default: `registry.npmjs.org`; `pypi.org`, `files.pythonhosted.org`; `crates.io`, `index.crates.io`, `static.crates.io`; `proxy.golang.org`, `sum.golang.org`; `github.com`, `codeload.github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com` (where a release asset redirects to: *verified 2026-10-27*); `pub.dev` (it serves its archives itself: *verified 2026-10-27*, so `storage.googleapis.com`, which serves every bucket, is not on it). `example.com` is that host, `.example.com` every subdomain and not the apex |
| `extraAllow` | **how a deployment extends the list**: added to `allow`, lower-cased, once each. Put a model gateway outside the cluster here. The chart refuses an entry that is not a host name (a wildcard, a URL, a port, an IP address) or is a bare suffix such as `.com`, and refuses a list that ends up empty (`adam-egress` would exit 78). A change is a rollout of the proxy (a checksum annotation) |
| `extraNoProxy` | names added to `NO_PROXY`: the host of an in-cluster target that a rule of `networkPolicy.extraEgress` reaches directly. Without it the tools would send that request to the proxy, which refuses it |
| `ports` | the ports a `CONNECT` may name and the only TCP ports the proxy's pods may reach (`[443]`) |
| `replicas`, `resources`, `nodeSelector`, `tolerations`, `affinity` | two replicas (with a `PodDisruptionBudget` of `minAvailable: 1`), `25m`/`32Mi` requested and `256Mi` as the limit |

The proxy's pods run as uid 10001 with a read-only root file system, no privilege escalation, no capability, the default seccomp profile and no service account token, and log one
line per decision (`decision`, `reason`, `host`, `port`; never a path, a query or a header). Their policy (`<release>-coder-egress`) admits **only the run pods, on 3128**, and lets them
reach DNS and `0.0.0.0/0` **on TCP 443 only, except `networkPolicy.blockedCIDRs` and `clusterCIDRs`** (the proxy refuses the same ranges itself: two layers). The kubelet's probes need
no rule: a policy does not block the node's access to its own pods (*verified 2026-10-27* in the Kubernetes documentation). **IPv6 is denied**: no policy has an IPv6 rule and the proxy
connects over IPv4 only.

**Upgrading** a deployment that has run pods on: the coder rolls once (the template changed), and run pods made before it have no proxy variables, and so no way out, until the idle sweep
(`runPods.idleSecs`) or the end of their run replaces them. `runPods.networkPolicy.enabled` is removed and `false` is refused. A deployment that had an `extraEgress` rule for an
in-cluster gateway adds its host to `extraNoProxy`; one that fetched from a host outside the list adds it to `extraAllow`.

**Not covered** (ADR 0042): domain fronting (a client names an allowed host and sends another SNI: seeing it needs TLS interception); what an allowed host accepts (a hostile prompt can bring
its own credential for an allowed registry or for GitHub and publish a repository there: this removes the open internet, it does not make exfiltration impossible); DNS, which carries data to a
name server the attacker runs; the coder's own egress and that of agent folders (the chart's own `NetworkPolicy` is still ingress only).

**Checked by** `tests/render-check.sh` (the three policies, the template's variables, `extraAllow` in the ConfigMap, the refusals, nothing of it with run pods off) and the `run-pods` job
(`tests/kind-run-pods.sh`, on `kindest/node:v1.37.0`, whose kindnet enforces `NetworkPolicy`): a direct connection from a run pod to a public address, to the API server and to another pod's IP
is refused after a control that the proxy's own pod reaches the public address, while DNS works; `curl` and `npm view` through the proxy succeed; `example.com` is answered 403 and the log has
the refusal and nothing of a `Proxy-Authorization` header or a query sent to it; no policy names an IPv6 range. The script **fails** where a policy is not enforced
(`ADAM_TEST_CNI_MAY_IGNORE_POLICIES=1` says a cluster is known not to), and retries a refusal for 60 s. *Unverified* until CI has run it.

## The package cache

The chart mounts **no cache** ([ADR 0040](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0040-a-shared-package-cache-at-cache.md), amended
2026-11-26). The image keeps the caches of npm (`/cache/npm`), pnpm (`/cache/pnpm-store`) and cargo (`/cache/cargo`:
registry and git sources) under `/cache`, and `/cache` is a directory of each container's own file system, lost with the
pod. A deployment that wants its runs to keep them across pods gives each run its own claim through the platform
(`AgentConfig.environment.cache.existingClaim` of the operator); there is no shared writable cache.

| Value | |
|---|---|
| `cache.allowedClaims` | the names of `PersistentVolumeClaim`s in this namespace that a **run pod** may mount, besides the work claim. Empty by default: a run pod may mount no cache at all |

The chart creates no claim and mounts none in the coder pod, the `split` worker or the run pod template. The list is the
admission policy's, and nothing else: a run pod that mounts a claim the list does not name is refused, so a deployment
admits exactly the cache it configured through the platform.

* **A claim is one trust domain.** Every run that mounts it reads whatever any run on it wrote: list only the claims of
  one deployment's own runs, never one shared between people.
* **Prepare the claim.** Its root must be writable by uid and gid 10001. The pods set `fsGroup: 10001`
  (`OnRootMismatch`), which does it where the storage driver supports it; otherwise `chown` it once.
* **The storage class matters.** cargo takes **no lock at all on an NFS mount** (*verified* in its source, ADR 0040) and
  pnpm's store is documented for one machine: Longhorn's ReadWriteMany is NFS (*unverified* here). Prefer a class with
  real locks.
* **Give runs no registry credential.** npm may write a token into its cache when a registry answers `Vary:
  Authorization`; a claim shared with a run that has a token is not a cache you can trust.
* Installed binaries (`cargo install`) stay private in the home. Nothing prunes the claim: size it, and clean it
  (`pnpm store prune`, `npm cache verify`) if it fills.
* The image must have the caches under `/cache`: `image.tag` and `runPods.image` are on `1.98.1-8c297d3` or later of the
  workspace image.

Checked by `tests/render-check.sh` (no cache volume, mount or claim; the policy's list; the refusals; the render with run
pods is `tests/golden/cache.yaml`), kubeconform on the renders, and `tests/kind-cache-isolation.sh`: a file one run writes
under `/cache` is invisible to another run, with the control that two pods on one claim do share it, and the policy admits
a claim the list names and refuses one it does not.

## Known risks

* **No database backups.** Losing the CNPG volume loses the run ledger (what
  is running, what finished), not the pushed branches or pull requests. With
  `database.enabled: false` backups are the existing database's owner's business.
* **A pinned run whose worker never returns is stranded.** With `affinity` or `isolated` a
  run is stepped only by the worker that first claimed it. If that pod is scaled in, or its
  volume is deleted (always the case for `isolated` when the PVC is lost), no other worker
  claims the run and nothing reports it. Adoption is future work (ADR 0002, Consequences). Keep
  `replicaCount` from going down and keep the volumes; do not use `isolated` for storage you
  cannot afford to lose.
* **`flock` on network volumes is unverified.** `shared` relies on the cross-process mirror
  lock, which uses `flock(2)` on the volume. *Unverified 2026-09-29* for NFS and for Longhorn
  RWX (which is NFS behind a share manager). Before relying on `shared` on such a volume, run
  two workers against one repository. `affinity` gives each worker its own folder, so two
  workers never share a mirror; it still needs the ReadWriteMany volume but not a working
  `flock`.
* **The chart has not been applied with more than one worker.** The renders are checked
  (`tests/render-check.sh`, kubeconform); a live two-worker rollout is not. The front
  (`topology: split`) is stateless and scales with `front.replicas`.
* The `NetworkPolicy` depends on the cluster's CNI enforcing policies (it is
  otherwise inert) and on the namespace label `kubernetes.io/metadata.name`
  (set automatically by Kubernetes 1.21+).

## Verified and unverified

* `external-secrets.io/v1` is what the cluster's other charts use (checked in
  `WhyThatFunction/home-os`, 2026-09-29).
* The CNPG `Cluster` fields and the `<cluster>-app` Secret with a `uri` key are
  from the CloudNativePG documentation; not yet checked against the installed
  operator version on the cluster. Which operator release and which PostgreSQL image a deployed
  `Cluster` runs today is *unverified*, so whether the `database.imageName` pin is a minor or a major
  upgrade for it is too ([PostgreSQL 18](#postgresql-18)).
* Rendered with Helm v4.3.2 (`helm lint`, `helm template`, `tests/render-check.sh`); kubeconform checks the core
  kinds and the two CRDs in CI; not applied to a cluster.
* The git sandbox ([above](#the-git-sandbox)): the render's guarantees are asserted by `tests/render-check.sh`; that the sandbox container of a pod made from
  this chart has no token, no Secret and no view of the coder's processes, and runs the program a repository's configuration names without exposing a
  canary, is what `tests/kind-run-pods.sh` shows and is *unverified* until the `run-pods` job has run it (its assertions were walked on one machine with
  Linux namespaces standing in for the two containers, the real `adam-git-sandbox`, `adam-git`, git and this chart's rendered StatefulSet, and each leak the
  script is meant to catch, a mounted token, a variable of a secret and a shared process namespace, was introduced on purpose and caught: that is not a cluster).
  `kube-client` 4.2.0 reads the service-account files from the standard path and re-reads the token: *verified 2026-10-27*, in its source.
