# 0099: the evidence, the inventory and the gates

For people: [0099. adam is configured by a file, the environment overrides it, and the environment carries the secrets](../../../docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md),
which states the decisions. This page holds where configuration is read today (with `path:line`), the full inventory of
variables with their proposed keys, what complicates the plan, and what each slice must prove. Surveyed at `origin/main`
`444245f1` on 2026-11-29; line numbers are at that commit, re-read them before a slice. Built (C1 to C5, 2026-11-30); the text below is the plan each slice followed.

## What exists, and what the plan reuses

| Piece | Where | Used as |
|---|---|---|
| The reference says "environment variables only", problems reported all at once, exit 78 | `docs/reference/environment.md:3-4`; exit mapping `bin/adam-coder/src/exit.rs:12` | the file's problems join the same list and the same exit |
| Every common parser takes a lookup, not the environment: `ServiceConfig::parse(lookup, problems)`, `ModelConfig::parse`, the other `parse` fns | `crates/adam-service/src/config.rs:405`, `:1620`, `:675`, `:886`, `:1086`; helpers `parse_or`, `parse_flag` at `:269`, `:289` | **the seam**: the file becomes one more source behind `Fn(&str) -> Option<String>`; no parser is rewritten |
| `Config::from_env` is `from_lookup(\|name\| std::env::var(name).ok())`; blank counts as unset except `MODEL_API_KEY` | `bin/adam-coder/src/config.rs:874-883`, doc at `:877-879`; `bin/adam-agent/src/config.rs:121` | the layered lookup replaces that closure; the blank rule is kept (decision 4) |
| Tests already feed a map through `from_lookup` / `parse` | `bin/adam-coder/src/config.rs:1368`, `:2485`; `crates/adam-service/src/config.rs:2405-2420` | the precedence and equivalence tests use the same entry |
| Secrets are `SecretString`, absent from `Debug` | `crates/adam-service/src/config.rs:109`, `:323`, `:331`, `:1497`; `docs/reference/environment.md:8-9` | a resolved secret enters the parsers exactly as an env one does |
| `${VAR}` / `${VAR:-default}` grammar for `mcp.json`, one place; a malformed `${` stays literal | `crates/adam-agent-fs/src/schema/mcp.rs:306-315`; the run-time expansion `crates/adam-mcp/src/expand.rs:109-144`, with `SecretSource` (`adam_core::ProcessEnv`) | reuse the splitter; the file's grammar is stricter (a malformed `${` is 78) and adds `file:` and `$${` |
| No `${VAR}` in agent front matter | `docs/reference/agent-files.md:150` | the boundary of decision 8 |
| A deployment file the repository can never supply: no cwd, no agent folder, no message | `ADAM_HOOKS_FILE` row, `docs/reference/environment.md:56`; ADR 0050 | the rule behind "never discovered in the cwd or a folder" |
| Files already mounted with a checksum annotation: `checksum/extra-mcp`, `checksum/model-profiles`, `checksum/run-pod` | `deploy/coder/templates/statefulset.yaml:36-47`; `model-profiles-configmap.yaml`, `extra-mcp-configmap.yaml` | the pattern for `checksum/config` |
| Chart env rendering: `config.extraEnv` loop, `WORKER_ID` from `fieldRef`, secrets by `secretKeyRef` | `deploy/coder/templates/statefulset.yaml:192-194`, `:406-409`, `:424-452`; `front-deployment.yaml:75`, `:92`; `deploy/coder/values.yaml:45` (`config:`) | what moves into the ConfigMap, and what stays env |
| The chart's contract and goldens | `deploy/coder/tests/render-goldens.sh:10-26` (five goldens); `deploy/coder/tests/golden/{combined,run-pods,a2a-split,cache,database-pool}.yaml`; `deploy/coder/tests/render-check.sh` (13 `env_value` assertions); CLAUDE.md layout row; ADR 0084 for the platform's `tools/adam-parity/regen.sh` at a pinned revision | what C4 changes |
| Run pods read no Secret | `deploy/coder/templates/run-pods-admission.yaml:64` | the config ConfigMap is mounted in the coder pod only; a run pod gets no file |
| The existing `schema` feature is for **tool argument** schemas, not configuration | `crates/adam-llm-agent/Cargo.toml:13-16`; `schemars` in `Cargo.toml:160` | not reused (decision 7, alternatives); the schema is generated from the table; `jsonschema` is already a dependency (`crates/adam-llm-agent/Cargo.toml:33`) for the test |
| The workspace has no YAML parser | `docs/reference/environment.md` (`MODEL_ALIASES_FILE` row: "JSON only for now (the workspace has no YAML parser)") | C1 adds one: a dependency decision, below |
| Request signing and credentials asked per call | [ADR 0086](../../../docs/decisions/0086-a-run-signs-its-model-requests-with-a-certificate.md), [ADR 0058](../../../docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md) | `MODEL_AUTH=device\|injector` keep a key out of the file entirely; `model.apiKey` is empty then, and the file's interpolation is not the channel for those |
| Rule 4 (fail closed, secrets never in files or logs) | `CLAUDE.md`, Rules | decision 6 |

## The inventory

Every variable the reference documents for the two agents and the three small binaries, 148 (the `Local stack`, `Tests`
and `Removed, ignored with a warning` sections are not configuration and are excluded; the 14 removed names stay
ignored with their warning and get no key). **147 keys and 9 secrets**; `MODEL_CONTEXT_WINDOW` is a deprecated alias
of `DEFAULT_MODEL_CONTEXT_WINDOW` and has no key (the file uses the new name only), and so have the two deprecated
aliases `ADAM_PG_POOL_SIZE` and `ADAM_PG_STATEMENT_TIMEOUT_MS`. Of the 148, 14 belong to the three small binaries
(`EGRESS_*` 7, `RUN_SIGNER_*` 3, `GIT_SANDBOX_*` 4, of which `GIT_SANDBOX_SOCKET` is the coder's), and `RUN_CERT_*` (9)
is read by `adam-service` and by `run-signer`. The `Section` column is the heading of `docs/reference/environment.md`.

Secrets (9): `DATABASE_URL`, `ADAM_DATABASE_DIRECT_URL`, `MEMORY_URL` (a Redis or MongoDB URL carries a password),
`A2A_BEARER_TOKENS`, `ACTIVITY_BEARER_TOKENS`, `MODEL_API_KEY`, `GITHUB_TOKEN`, `GITHUB_APP_PRIVATE_KEY`,
`EXPORT_PSEUDONYM_KEY`. A `*_FILE`, `*_PATH` or `*_KEY_FILE` variable holds a path, not a secret, and stays a path in the
file (`A2A_CARD_SIGNING_KEY_FILE`, `TURN_SIGNING_KEY_FILE`, `GITHUB_APP_PRIVATE_KEY_PATH`, `RUN_CERT_TOKEN_FILE`,
`MODEL_CA_FILE`...). Not mapped, on purpose: `ADAM_CONFIG` (the locator), the variables the Kubernetes client passes
through (`crates/adam-env-kubernetes/src/settings.rs:91`) and any `HTTP_PROXY`-style variable a library reads.

Kinds for the schema: a list variable (`A2A_BEARER_TOKENS`, `ALLOWED_REPO_HOSTS`, `CREATE_REPO_OWNERS`,
`MODEL_IMAGE_SOURCES`, `A2A_PUSH_ALLOWED_URLS`, `EGRESS_ALLOW`, `EGRESS_PORTS`, `EGRESS_DENY_CIDRS`,
`GITHUB_APP_OWNERS`, `RUN_POD_REPOSITORY_IMAGES`, `MODEL_INPUT_MODALITIES`) is a YAML list, joined with `,` into the
string the parser expects; `MODEL_EXTRA_BODY` is an object, serialised as JSON; the others are a string, an integer or
a boolean, written as the text the variable takes. The key names are the proposal; the owner may rename any before C2
(the variable names are fixed by the answer "keep today's names").

| Variable | Key | Secret | Section |
|---|---|---|---|
| `DATABASE_URL` | `database.url` | yes | The store DATABASE_URL selects |
| `ROLE` | `role` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_DIRECT_URL` | `database.directUrl` | yes | Both binaries (adam-service) |
| `ADAM_DATABASE_POOL_MAX_CONNECTIONS` | `database.pool.maxConnections` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_POOL_MIN_CONNECTIONS` | `database.pool.minConnections` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS` | `database.pool.acquireTimeoutMs` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS` | `database.pool.idleTimeoutMs` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_POOL_MAX_LIFETIME_MS` | `database.pool.maxLifetimeMs` | no | Both binaries (adam-service) |
| `ADAM_DATABASE_STATEMENT_TIMEOUT_MS` | `database.statementTimeoutMs` | no | Both binaries (adam-service) |
| `A2A_BEARER_TOKENS` | `a2a.bearerTokens` | yes | Both binaries (adam-service) |
| `PUBLIC_URL` | `a2a.publicUrl` | no | Both binaries (adam-service) |
| `LISTEN_ADDR` | `a2a.listenAddr` | no | Both binaries (adam-service) |
| `ACTIVITY_LISTEN_ADDR` | `activity.listenAddr` | no | Both binaries (adam-service) |
| `ACTIVITY_BEARER_TOKENS` | `activity.bearerTokens` | yes | Both binaries (adam-service) |
| `WORKERS` | `workers` | no | Both binaries (adam-service) |
| `MAX_PARALLEL_TOOL_CALLS` | `limits.maxParallelToolCalls` | no | Both binaries (adam-service) |
| `MAX_RUN_CONTINUATIONS` | `limits.maxRunContinuations` | no | Both binaries (adam-service) |
| `ADAM_HOOKS_FILE` | `hooks.file` | no | Both binaries (adam-service) |
| `HOOKS_ALLOW_PROGRAMS` | `hooks.allowPrograms` | no | Both binaries (adam-service) |
| `MAX_TOOL_CALLS_IN_FLIGHT` | `limits.maxToolCallsInFlight` | no | Both binaries (adam-service) |
| `MAX_MODEL_CALLS` | `limits.maxModelCalls` | no | Both binaries (adam-service) |
| `MAX_PROCESSES` | `limits.maxProcesses` | no | Both binaries (adam-service) |
| `MAX_GIT_PROCESSES` | `limits.maxGitProcesses` | no | Both binaries (adam-service) |
| `COMMAND_MEMORY_MAX` | `limits.commandMemoryMax` | no | Both binaries (adam-service) |
| `COMMAND_CPU_MAX` | `limits.commandCpuMax` | no | Both binaries (adam-service) |
| `MODEL_TOKENS_PER_MINUTE` | `model.tokensPerMinute` | no | Both binaries (adam-service) |
| `SESSION_MAX_OPEN` | `session.maxOpen` | no | Both binaries (adam-service) |
| `SESSION_MAX_WORKING` | `session.maxWorking` | no | Both binaries (adam-service) |
| `SESSION_MAX_ROUNDS` | `session.maxRounds` | no | Both binaries (adam-service) |
| `SESSION_IDLE_DAYS` | `session.idleDays` | no | Both binaries (adam-service) |
| `RUN_RETENTION_DAYS` | `retention.days` | no | Both binaries (adam-service) |
| `RUN_RETENTION_SWEEP_SECS` | `retention.sweepSecs` | no | Both binaries (adam-service) |
| `WORKER_ID` | `workerId` | no | Both binaries (adam-service) |
| `MODEL_BASE_URL` | `model.baseUrl` | no | Both binaries (adam-service) |
| `MODEL_API_KEY` | `model.apiKey` | yes | Both binaries (adam-service) |
| `MODEL_AUTH` | `model.auth` | no | Both binaries (adam-service) |
| `MODEL_CA_FILE` | `model.caFile` | no | Both binaries (adam-service) |
| `MODEL_PARK_LIMIT` | `model.parkLimit` | no | Both binaries (adam-service) |
| `MODEL_OAUTH_ISSUER` | `model.oauth.issuer` | no | Both binaries (adam-service) |
| `MODEL_OAUTH_CLIENT_ID` | `model.oauth.clientId` | no | Both binaries (adam-service) |
| `MODEL_OAUTH_SCOPE` | `model.oauth.scope` | no | Both binaries (adam-service) |
| `MODEL` | `model.alias` | no | Both binaries (adam-service) |
| `MODEL_ALIASES_FILE` | `model.aliasesFile` | no | Both binaries (adam-service) |
| `MODEL_EXTRA_BODY` | `model.extraBody` | no | Both binaries (adam-service) |
| `MODEL_ECHO_REASONING` | `model.echoReasoning` | no | Both binaries (adam-service) |
| `MODEL_PROMPT_CACHE_KEY` | `model.promptCacheKey` | no | Both binaries (adam-service) |
| `DEFAULT_MODEL_CONTEXT_WINDOW` | `model.contextWindow` | no | Both binaries (adam-service) |
| `MODEL_CONTEXT_WINDOW` | (none: deprecated alias of `DEFAULT_MODEL_CONTEXT_WINDOW`) | no | Both binaries (adam-service) |
| `MODEL_INPUT_MODALITIES` | `model.inputModalities` | no | Both binaries (adam-service) |
| `MODEL_IMAGE_MAX_BYTES` | `model.image.maxBytes` | no | Both binaries (adam-service) |
| `MODEL_IMAGE_MAX_COUNT` | `model.image.maxCount` | no | Both binaries (adam-service) |
| `MODEL_IMAGE_MAX_SIDE` | `model.image.maxSide` | no | Both binaries (adam-service) |
| `MODEL_IMAGE_SOURCES` | `model.image.sources` | no | Both binaries (adam-service) |
| `MODEL_OUTPUT_MODALITIES` | `model.outputModalities` | no | Both binaries (adam-service) |
| `MCP_ALLOW_STDIO` | `mcp.allowStdio` | no | Both binaries (adam-service) |
| `MCP_ALLOW_INSECURE` | `mcp.allowInsecure` | no | Both binaries (adam-service) |
| `MCP_ALLOW_URL_VARS` | `mcp.allowUrlVars` | no | Both binaries (adam-service) |
| `MCP_MAX_CALL_SECS` | `mcp.maxCallSecs` | no | Both binaries (adam-service) |
| `THREAD_TOOLS_MAX_CALL_SECS` | `limits.threadToolsMaxCallSecs` | no | Both binaries (adam-service) |
| `RUST_LOG` | `log.filter` | no | Both binaries (adam-service) |
| `A2A_PUSH_ALLOWED_URLS` | `a2a.push.allowedUrls` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_PUSH_ALLOW_PRIVATE` | `a2a.push.allowPrivate` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_PUSH_GIVE_UP_AFTER_SECS` | `a2a.push.giveUpAfterSecs` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_PUSH_REQUEST_TIMEOUT_SECS` | `a2a.push.requestTimeoutSecs` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_CARD_SIGNING_KEY_FILE` | `a2a.cardSigning.keyFile` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_CARD_SIGNING_KEY_ID` | `a2a.cardSigning.keyId` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_CARD_SIGNING_JKU` | `a2a.cardSigning.jku` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `A2A_DOCS` | `a2a.docs` | no | Optional A2A features (roles that serve A2A: all, control-plane) |
| `TURN_SIGNING_KEY_FILE` | `signing.turn.keyFile` | no | Turn signing |
| `TURN_SIGNING_KEY_ID` | `signing.turn.keyId` | no | Turn signing |
| `TURN_VERIFY_KEYS_FILE` | `signing.turn.verifyKeysFile` | no | Turn signing |
| `RUN_CERT_ISSUER` | `runCert.issuer` | no | Run certificates (adam-service) |
| `RUN_CERT_OPENBAO_MOUNT` | `runCert.openbao.mount` | no | Run certificates (adam-service) |
| `RUN_CERT_OPENBAO_ROLE` | `runCert.openbao.role` | no | Run certificates (adam-service) |
| `RUN_CERT_OPENBAO_AUTH_MOUNT` | `runCert.openbao.authMount` | no | Run certificates (adam-service) |
| `RUN_CERT_OPENBAO_AUTH_ROLE` | `runCert.openbao.authRole` | no | Run certificates (adam-service) |
| `RUN_CERT_ISSUER_URL` | `runCert.issuerUrl` | no | Run certificates (adam-service) |
| `RUN_CERT_TOKEN_FILE` | `runCert.tokenFile` | no | Run certificates (adam-service) |
| `RUN_CERT_CA_FILE` | `runCert.caFile` | no | Run certificates (adam-service) |
| `RUN_CERT_RENEW_FRACTION` | `runCert.renewFraction` | no | Run certificates (adam-service) |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `otel.endpoint` | no | Traces (adam-otel) |
| `OTEL_SERVICE_NAME` | `otel.serviceName` | no | Traces (adam-otel) |
| `NOTIFY_LOCAL_ONLY` | `notify.localOnly` | no | Cross-process notifications (adam-notify-postgres) |
| `UPLOADS_INLINE_MAX_BYTES` | `uploads.inlineMaxBytes` | no | Cross-process notifications (adam-notify-postgres) |
| `DEFAULT_LOCALE` | `locale.default` | no | Cross-process notifications (adam-notify-postgres) |
| `ADAM_AGENT_DIR` | `agent.dir` | no | Agent folder (both binaries) |
| `ADAM_EXTRA_MCP_FILE` | `agent.extraMcpFile` | no | Agent folder (both binaries) |
| `ADAM_REFERENCES_FILE` | `agent.referencesFile` | no | Agent folder (both binaries) |
| `A2A_ALLOW_INSECURE_REMOTES` | `a2a.allowInsecureRemotes` | no | Agent folder (both binaries) |
| `SI_MEMORY` | `memory.si` | no | Agent folder (both binaries) |
| `SI_MEMORY_DIR` | `memory.siDir` | no | Agent folder (both binaries) |
| `MEMORY_URL` | `memory.url` | yes | Agent folder (both binaries) |
| `EXPORT_PSEUDONYM_KEY` | `export.pseudonymKey` | yes | Export (adam-agent export, adam-coder export) |
| `GITHUB_TOKEN` | `github.token` | yes | The coder (adam-coder) |
| `GITHUB_APP_ID` | `github.app.id` | no | The coder (adam-coder) |
| `GITHUB_APP_INSTALLATION_ID` | `github.app.installationId` | no | The coder (adam-coder) |
| `GITHUB_APP_OWNERS` | `github.app.owners` | no | The coder (adam-coder) |
| `GITHUB_APP_PRIVATE_KEY_PATH` | `github.app.privateKeyPath` | no | The coder (adam-coder) |
| `GITHUB_APP_PRIVATE_KEY` | `github.app.privateKey` | yes | The coder (adam-coder) |
| `ALLOW_COMMANDS_NEXT_TO_SECRETS` | `coder.allowCommandsNextToSecrets` | no | The coder (adam-coder) |
| `ALLOWED_REPO_HOSTS` | `coder.allowedRepoHosts` | no | The coder (adam-coder) |
| `GITHUB_API_URL` | `github.apiUrl` | no | The coder (adam-coder) |
| `GITHUB_MCP_URL` | `github.mcpUrl` | no | The coder (adam-coder) |
| `CREATE_REPO_OWNERS` | `coder.createRepoOwners` | no | The coder (adam-coder) |
| `MAX_ACCESS_TIER` | `coder.maxAccessTier` | no | The coder (adam-coder) |
| `ALLOW_LOCAL_REPOS` | `coder.allowLocalRepos` | no | The coder (adam-coder) |
| `WORKSPACE_ROOT` | `coder.workspace.root` | no | The coder (adam-coder) |
| `GIT_SANDBOX_SOCKET` | `gitSandbox.socket` | no | The coder (adam-coder) |
| `WORKSPACE_PLACEMENT` | `coder.workspace.placement` | no | The coder (adam-coder) |
| `WORKSPACE_SWEEP_SECS` | `coder.workspace.sweepSecs` | no | The coder (adam-coder) |
| `SCRATCH_IDLE_DAYS` | `coder.scratch.idleDays` | no | The coder (adam-coder) |
| `MAX_CHECK_CYCLES` | `coder.checks.maxCycles` | no | The coder (adam-coder) |
| `SCRATCH_CHECK_CYCLES` | `coder.scratch.checkCycles` | no | The coder (adam-coder) |
| `CHECK_TIMEOUT_SECS` | `coder.checks.timeoutSecs` | no | The coder (adam-coder) |
| `CHECK_OUTPUT_TAIL_BYTES` | `coder.checks.outputTailBytes` | no | The coder (adam-coder) |
| `BACKGROUND_COMMANDS_MAX` | `coder.background.max` | no | The coder (adam-coder) |
| `BACKGROUND_COMMAND_MAX_SECS` | `coder.background.maxSecs` | no | The coder (adam-coder) |
| `BACKGROUND_SWEEP_SECS` | `coder.background.sweepSecs` | no | The coder (adam-coder) |
| `LANGUAGE_SERVERS` | `coder.languageServers.enabled` | no | The coder (adam-coder) |
| `LANGUAGE_SERVER_IDLE_SECS` | `coder.languageServers.idleSecs` | no | The coder (adam-coder) |
| `LANGUAGE_SERVERS_MAX` | `coder.languageServers.max` | no | The coder (adam-coder) |
| `GIT_AUTHOR_NAME` | `coder.gitAuthor.name` | no | The coder (adam-coder) |
| `GIT_AUTHOR_EMAIL` | `coder.gitAuthor.email` | no | The coder (adam-coder) |
| `PR_DRAFT` | `coder.prDraft` | no | The coder (adam-coder) |
| `RUN_ENVIRONMENT` | `runPod.environment` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_TEMPLATE_FILE` | `runPod.templateFile` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_NAMESPACE` | `runPod.namespace` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_INSTANCE` | `runPod.instance` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_CONTAINER` | `runPod.container` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_EXEC_BINARY` | `runPod.execBinary` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_READY_TIMEOUT_SECS` | `runPod.readyTimeoutSecs` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_IDLE_SECS` | `runPod.idleSecs` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_WAIT_SECS` | `runPod.waitSecs` | no | Where a run's processes run (adam-coder) |
| `RUN_POD_REPOSITORY_IMAGES` | `runPod.repositoryImages` | no | Where a run's processes run (adam-coder) |
| `RUN_SIGNER_LISTEN` | `signer.listen` | no | The run signer (run-signer) |
| `RUN_SIGNER_UPSTREAM` | `signer.upstream` | no | The run signer (run-signer) |
| `RUN_SIGNER_UPSTREAM_CA_FILE` | `signer.upstreamCaFile` | no | The run signer (run-signer) |
| `EGRESS_LISTEN` | `egress.listen` | no | Egress proxy (adam-egress) |
| `EGRESS_ALLOW_FILE` | `egress.allowFile` | no | Egress proxy (adam-egress) |
| `EGRESS_ALLOW` | `egress.allow` | no | Egress proxy (adam-egress) |
| `EGRESS_PORTS` | `egress.ports` | no | Egress proxy (adam-egress) |
| `EGRESS_DENY_CIDRS` | `egress.denyCidrs` | no | Egress proxy (adam-egress) |
| `EGRESS_IDLE_SECS` | `egress.idleSecs` | no | Egress proxy (adam-egress) |
| `EGRESS_MAX_CONNECTIONS` | `egress.maxConnections` | no | Egress proxy (adam-egress) |
| `GIT_SANDBOX_LISTEN` | `gitSandbox.listen` | no | Git sandbox (adam-git-sandbox, adam-git) |
| `GIT_SANDBOX_ROOT` | `gitSandbox.root` | no | Git sandbox (adam-git-sandbox, adam-git) |
| `GIT_SANDBOX_GIT` | `gitSandbox.git` | no | Git sandbox (adam-git-sandbox, adam-git) |
| `GIT_SANDBOX_MAX_COMMANDS` | `gitSandbox.maxCommands` | no | Git sandbox (adam-git-sandbox, adam-git) |

## What complicates the plan

1. **Logging and tracing start before the configuration is read.** `bin/adam-coder/src/main.rs:30-48` builds the log
   filter (`adam_service::logging::env_filter`, `crates/adam-service/src/logging.rs:13`) and the OTel layer
   (`adam_otel::init`, which reads `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_SERVICE_NAME` straight from the environment,
   `crates/adam-otel/src/sdk.rs:75-80`) before `Config::from_env()` at `:65`; `bin/adam-agent/src/main.rs:31-77` is the
   same. `log.filter`, `otel.endpoint` and `otel.serviceName` need the file loaded first. C1 moves the load to the top of
   `main`; a file error is then printed with no logger (plain standard error, exit 78) and the redactor does not exist
   yet (`main.rs:67-69` says nothing is known to be secret until the configuration is read): the loader's errors name
   the key and the reference, never a value, so nothing needs redacting.
2. **Some parsers read `std::env` themselves, not through a lookup**: `adam-otel` (`sdk.rs:77`, `from_env`),
   `adam-notify-postgres` (`crates/adam-notify-postgres/src/lib.rs:208-210`, `NOTIFY_LOCAL_ONLY`, through `var_os`),
   `adam-git-sandbox` (`crates/adam-git-sandbox/src/config.rs:61`, `var_os`, because its values are paths that need not be
   UTF-8), `adam-egress` and `run-signer` (their own `from_lookup`, `bin/adam-egress/src/config.rs:100`,
   `bin/run-signer/src/config.rs:140`, which are already seams). `adam-otel`, `adam-notify-postgres` and the sandbox need
   a `from_lookup` entry; `adam-git-sandbox` keeps its `OsString` lookup for paths, and the file's values for it are
   converted from the UTF-8 file text (a non-UTF-8 path can only come from the environment, which still wins).
3. **Two parse entry points, one table.** `ServiceConfig::parse` and `ModelConfig::parse` are in `adam-service`, the
   coder's `Config::parse` in `bin/adam-coder`, the agent's in `bin/adam-agent`, plus three small binaries. The table
   cannot live in one crate that all depend on without `adam-config` knowing coder-only names. Decision for C2: each
   crate exports its slice (`pub const KEYS: &[Key]`), and the binary concatenates `adam_service::KEYS` and its own; the
   completeness test runs in each binary crate with a recording lookup.
4. **The completeness test is not free.** "Every variable a parser reads is in the table" needs a recording lookup
   that returns a value for each name, which makes some parsers fail (a role that requires the other variables).
   Run each parser once per role with a recording lookup that answers `None` and collect the asked names (a parser asks
   before it checks), and compare with the table; the reverse (a table row nobody asks) falls out of the same run.
5. **Lists and objects through a string seam.** The parsers split a comma list themselves; a YAML element with a comma
   would be split in two. The loader refuses an element containing `,` in a list key (exit 78), which today's variable
   cannot carry either. `MODEL_EXTRA_BODY` is the one object: it round-trips through `serde_json`.
6. **Blank is unset.** The parsers treat a blank variable as unset (`bin/adam-coder/src/config.rs:877-879`); the layered
   lookup must apply the same to the file's `""` and to `null`, and must not let a blank variable hide a file value
   (decision 4), except `MODEL_API_KEY`, which may be empty (and an empty `${...}` for it is allowed).
7. **A literal secret is hard to define for URLs.** `DATABASE_URL`, `ADAM_DATABASE_DIRECT_URL` and `MEMORY_URL` are
   secrets only when they carry credentials. The rule (decision 6): a URL value with a password component or a
   `password=` query is refused unless the password is a reference; a URL with no credentials may be literal. The other
   six secrets must contain a reference.
8. **The default path is a silent discovery.** A pod that mounts anything at `/etc/adam/adam.yaml` changes behaviour. The
   startup log line (file, key count) and `config print --sources` are the remedy; an `ADAM_CONFIG=` set and empty
   disables discovery.
9. **`WORKER_ID`, `ROLE` and `RUN_POD_INSTANCE` are per pod.** `WORKER_ID` comes from `fieldRef` (`statefulset.yaml:192`),
   so one ConfigMap shared by a StatefulSet cannot hold it; the three stay variables in the chart (they remain keys, so a
   single-process deployment can put them in its file). In `topology: split` the front and the worker share one
   ConfigMap and differ by `ROLE`, which stays a variable.
10. **The chart's `render-check.sh` asserts on env** (13 `env_value` calls and many `has`/`dhas` greps on `name: ...`
    lines). C4 rewrites them to read the ConfigMap's `adam.yaml` (`yq`-free: `awk` on the block, or the image's
    `config print`); the ones about secrets (`secretKeyRef`) and `fieldRef` stay.
11. **YAML dependency.** *Unverified (2026-11-29):* `serde_yaml` was archived by its author in 2024 and
    maintained forks and other YAML 1.2 parsers exist; pick one in C1 by: YAML 1.2 core schema, no tags or merge keys
    needed (refuse them), a limit on aliases and depth, a licence the workspace allows (`cargo deny`), MSRV. Record the
    choice and its date in this page. A cheap alternative that keeps the dependency out of the library crates: only
    `adam-config` depends on it.
12. **`adam-config` is a new crate**: README, `readme = "README.md"`, a conformance-style test module (Rule 1); no trait
    changes, so no implementer breaks (Rule 2). Its error type implements `adam_error::Classify` with the class that maps
    to exit 78 (Rule 6), and is folded into the binaries' existing `ConfigError` so the exit mapping at
    `bin/adam-coder/src/exit.rs:12` and its agent twin hold.

## What each slice must prove, and how to check

| Slice | The cases that must exist (names are the tests) | Gate |
|---|---|---|
| C1 | `the_environment_beats_the_file_and_the_file_beats_the_default`; `a_flag_beats_the_environment` (`--config` only); `a_blank_variable_does_not_hide_the_file`; `a_yaml_and_a_json_file_give_the_same_configuration`; `an_unknown_key_is_78_and_names_the_closest`; `a_wrong_kind_is_78`; `no_extension_match_is_78`; `a_missing_explicit_path_is_78_and_a_missing_default_is_not`; `a_file_over_1_mib_is_78`; `an_alias_bomb_is_refused` (a YAML anchor chain within 1 MiB); `a_var_reference_reads_the_environment`; `an_unset_or_blank_var_is_78`; `a_file_reference_is_trimmed_bounded_and_utf8`; `a_missing_or_empty_file_reference_is_78`; `a_default_is_refused_in_a_secret_key`; `a_literal_in_a_secret_key_is_78_and_never_printed`; `a_url_without_credentials_may_be_literal`; `dollar_dollar_brace_is_a_literal_brace`; `a_malformed_brace_is_78`; `a_substituted_value_is_not_scanned_again`; `no_resolved_secret_is_in_debug_or_the_error` | `cargo nextest run -p adam-config`; clippy; the crate README |
| C2 | `every_variable_a_parser_asks_for_is_in_the_table_once` and the reverse, per binary; `the_reference_lists_the_tables_names` (reads `docs/reference/environment.md`); `each_key_alone_in_a_file_equals_its_variable_alone` (generated over the table, with a sample per kind); `a_deprecated_alias_has_no_key`; the three small binaries read through their `from_lookup`; `otel`, `notify`, `git-sandbox` take a lookup | `cargo nextest run --workspace --locked` with the features CI uses; `node tools/docs-check/check-docs.mjs` |
| C3 | `the_committed_schema_equals_the_generated_one` (regenerated with `ADAM_UPDATE_GOLDEN=1`); `every_example_file_validates_against_the_schema` (repository examples, the chart's values examples); `config_print_redacts_every_secret_key`; `config_print_sources_names_the_layer`; `emit_file_writes_references_not_values`; `config_check_exits_78_with_every_problem`; `--config` after a subcommand and before it | the same, plus a test that greps the output of `print` for a planted secret |
| C4 | `render-check.sh`: the ConfigMap `adam.yaml` exists in every topology, is mounted at `/etc/adam/adam.yaml`, `checksum/config` changes with a value, no non-secret setting is left in `env`, every secret is still a `secretKeyRef`, and `extraEnv` wins (no `config.mode: env`: the owner's answer 2); the rendered file passes `adam-coder config check` in the image (`coder.yml`) | `sh deploy/coder/tests/render-check.sh`; `sh deploy/coder/tests/render-goldens.sh` and read the diff; the PR announcement below |
| C5 | `docs/reference/environment.md` section generated from the table; `docs/how-to/deploy-the-coder.md`, `deploy/coder/README.md`, `docs/reference/parity.md` (every column), `docs/reference/agent-files.md` (the boundary), the crate README; the skill rows below | `node tools/docs-check/check-docs.mjs` prints `docs OK` |

### What the C4 pull request announces, and what the platform does

CLAUDE.md says `deploy/coder` is read by `vymalo/another-agentic-platform`, which renders its parity goldens from the
chart at a pinned revision with `tools/adam-parity/regen.sh` (ADR 0084). The C4 pull request:

1. says in its **title** that the chart's render changes (for example `feat(deploy): render adam.yaml, the settings leave
   the pod's env`; Conventional Commits, `tools/commit-lint.sh`, under 100 characters) and in its **body**, under a
   heading `Contract change: deploy/coder render`, lists: the five goldens that change (`combined`, `run-pods`,
   `a2a-split`, `cache`, `database-pool`); the new objects (ConfigMap `<release>-config` with `adam.yaml`, a
   `config` volume mounted at `/etc/adam/adam.yaml`, annotation `checksum/config`); the env names that leave the pod
   spec (all non-secret, non-per-pod names; generate the list by diffing `combined.yaml`); and that no chart **value** is
   renamed or removed, so a platform values file renders without edits. There is no `config.mode: env` escape;
2. does not touch `deploy/coder/values.yaml` `image.tag` (the coder workflow bumps it);
3. is followed, after merge and the tag bump, by a note to the platform: pin the new revision, run `regen.sh`, review the
   diff against the list above. There is no way to stay byte-identical.

## The adam-upgrade rows (C5)

Add to the table in `.agents/skills/adam-upgrade/SKILL.md` (rows from line 86 on; the skill has no relative links, so
use the absolute GitHub URLs it uses), one row per change, dated at the slice:

| Row | What it says |
|---|---|
| ADR 0099 C1/C2 | an optional `adam.yaml` and `--config`/`ADAM_CONFIG`; every variable has a key; the environment wins; **nothing to migrate**; the default path `/etc/adam/adam.yaml` is read when it exists, so remove a stray file there |
| ADR 0099 C3 | `config print`, `config check`, `config print --emit-file` to adopt a file; the schema URL |
| ADR 0099 C4 | the chart renders the settings as a ConfigMap by default; a consumer that renders the chart (the platform) re-renders its goldens (no `config.mode: env` escape); per-pod `WORKER_ID` and `ROLE` stay variables |
| ADR 0099 (removal) | the release in which `config.mode` goes (an Amended note) |

`adam-coder-deploy` gains the chart facts (ConfigMap, checksum, `config.mode`); `adam-agent-folder` gains the boundary
paragraph. Skills have no relative links (`writing-docs.md`).

## The owner's answers (2026-11-29)

All four questions below are answered (people page, "The owner's answers"): keys are **snake_case**; C4 has **no
`config.mode: env` escape**, so drop it from C4 and from the announcement checklist (the platform re-renders at C4's
revision); a **blank variable is unset**; the **three small binaries stay env-only**, so the inventory table's 14 sidecar
rows leave C2 and the completeness test covers `adam-coder` and `adam-agent` only. The camelCase keys in the inventory
table above become snake_case in C2.

## Questions that need the owner

1. **Key names.** The proposed keys are camelCase and grouped (`limits.maxProcesses`, `model.baseUrl`, `a2a.push.allowedUrls`),
   matching the chart's values. Any you want renamed before C2? Renaming later is a deprecated alias for a release.
2. **The `config.mode: env` escape for one release.** It keeps the platform byte-identical until it re-renders. If you
   would rather not carry it (the platform re-renders in the same breath), say so and C4 drops it.
3. **Blank beats file or not.** Today a blank variable is unset, so it cannot clear a file value (decision 4). If you want
   an explicit variable to be able to clear a file value, the rule changes to "set, even blank, wins" and the chart must
   never render a blank variable.
4. **The three small binaries** (`adam-egress`, `run-signer`, `adam-git-sandbox`) read the same file format, each its own
   section. If they should stay environment-only (they run in sidecars with a handful of variables), C2 shrinks by 14 keys.

## Slice C1 built (2026-11-29)

The `adam-config` crate ([README](../../../crates/adam-config/README.md)): the loader only. No binary reads it yet (C2 maps
the variables, C3 adds `config print`, C4 the chart).

| Piece | Where |
|---|---|
| Entry point, layering default < file < env, blank is unset, `allow_empty` | `crates/adam-config/src/lib.rs:131` (`Loader::load`) |
| Location: `--config`, `ADAM_CONFIG` (blank turns discovery off), default path | `lib.rs:175` (`locate`) |
| File value to the variable's text, kind checks | `lib.rs:229` (`convert`) |
| Interpolation and the secret rules (literal, default, URL password) | `lib.rs:315` (`text`), `lib.rs:366` (`url_passwords`) |
| One-pass `${VAR}`, `${VAR:-d}`, `${file:}`, `$${` | `src/interp.rs:41`, `:71`, `:102` |
| 1 MiB bound; YAML/JSON parse with alias, merge, tag and duplicate limits; closest key | `src/source.rs:33`, `:56` (limits at `:79-82`), `:98`, `:145` |
| Errors, one class (`Invalid`, exit 78 per `bin/adam-coder/src/exit.rs:12`) | `src/error.rs` |
| `Debug` redacts secrets and anything resolved from a reference | `lib.rs:493` |
| The 22 tests (the C1 row's names, plus `a_document_must_be_a_mapping_and_duplicates_are_refused`) | `crates/adam-config/tests/loader.rs`; `cargo nextest run -p adam-config`: 22 passed; doctests: 1 passed |

**Dependency.** No new package: `serde-saphyr 1.3` (YAML 1.2, already used by `adam-agent-fs` and `adam-env-kubernetes`),
`serde_json`, `secrecy`, `thiserror`, `adam-error`; `tempfile` for tests. The closest-key search is a small Levenshtein,
not `strsim`. Verified 2026-11-29 in the `serde-saphyr` 1.3.0 source: `Options` has `merge_keys`, `duplicate_keys`,
`reject_unsupported_tags`, `strict_booleans`, `alias_limits`, and a `Budget` with `max_aliases` and `max_anchors`.

**Decisions and deviations.**

* Settings are a map of variable to entry behind a `Lookup` trait (`name -> Option<String>`); a secret is a `SecretString`
  inside, and `Settings::get` exposes it, as the environment does. The caller owns the table (`&[Key]`): `Key` has
  `default`, `secret` (`No`, `Always`, `UrlPassword`) and `allow_empty` (for `MODEL_API_KEY`, complication 6).
* The `--config` flag is a `Loader::config_flag` argument; there is no general flag layer (there is no other flag).
* `ADAM_CONFIG` set and blank turns discovery off (complication 8) although a blank variable is otherwise unset; it is the
  one place where "set and blank" is read as a value.
* A string where a number or a boolean goes is `WrongKind`, unless it holds a reference: a reference may stand for a
  number and the resolved text must then parse (`BadValue` otherwise).
* A secret key given a number is `WrongKind`; its value is not printed.
* `Kind::Json` values are not interpolated (a reference inside JSON would need escaping); a comma in a list element is an error.
* Parser bounds beyond the ADR: 256 aliases and anchors, 10 000 replayed events, replay depth 16; merge keys, unknown
  tags and duplicate keys are refused. A syntax error reports the line only, never the parser's message, which can
  quote the text and so a literal secret.
* A default in a URL secret key is refused only in the password position; a default in the host is fine.

**Mutations seen turning tests red** (each reverted; 22 pass again):

| Mutation | Result |
|---|---|
| alias limits and budget removed | `an_alias_bomb_is_refused` never finishes (2^28 replays), killed at the timeout |
| a resolved variable's value is interpolated again | `a_substituted_value_is_not_scanned_again`, `dollar_dollar_brace_is_a_literal_brace`, `a_literal_in_a_secret_key_is_78_and_never_printed` fail |
| the "secret key must hold a reference" check off | `a_literal_in_a_secret_key_is_78_and_never_printed`, `dollar_dollar_brace_is_a_literal_brace` fail |
| a blank variable overrides the file | `a_blank_variable_does_not_hide_the_file` fails |

**Left for C2.** The table and the key names (snake_case); the `adam-service`, `adam-coder` and `adam-agent` parsers read
through `Settings` as their lookup; folding `ConfigErrors` into the binaries' `ConfigError` (it is `Invalid`, so
`exit_code` already gives 78); moving the load before logging in `main`; `--config` parsing in the binaries;
`adam-otel` and `adam-notify-postgres` taking a lookup; the startup log line (file, `file_keys()`).

## Slice C2 built (2026-11-29)

The tables and the start of `adam-coder` and `adam-agent`. The three sidecars stay environment only (the owner's answer 4).

| Piece | Where |
|---|---|
| Shared table, 98 rows, deprecated aliases | `crates/adam-service/src/keys.rs` (`KEYS`, `DEPRECATED_ALIASES`) |
| Coder table (`keys()`: shared + 42 own = 140 rows) and `ENV_ONLY` (14 removed names) | `bin/adam-coder/src/config.rs` (`CODER_KEYS`, `keys`, `ENV_ONLY`, `Config::from_settings`) |
| Agent table (`keys()`: shared + 1 = 99 rows) | `bin/adam-agent/src/config.rs` (`AGENT_KEYS`, `keys`, `Config::from_settings`) |
| `--config`, load, lookup, startup line, `ConfigErrors` into `ConfigError` | `crates/adam-service/src/settings.rs` |
| Load before logger and traces, exit 78 on standard error | `bin/adam-coder/src/main.rs`, `bin/adam-agent/src/main.rs` |
| `RUST_LOG`, `otel.*`, `NOTIFY_LOCAL_ONLY`, export key through a lookup | `logging.rs` (`env_filter_from`), `adam-otel` (`Settings::from_lookup`, `init_with`), `adam-notify-postgres` (`PgNotify::with_lookup`), `export.rs` (`run_with`) of each binary |
| The checks | `crates/adam-config/src/testkit.rs`; `bin/adam-coder/tests/config_table.rs`, `bin/adam-agent/tests/config_table.rs` |

Proofs: `every_variable_a_parser_asks_for_is_in_the_table_once` (recording lookup over role, auth, run-pod, App, promotion, push and hooks
scenarios; the reverse inside `assert_complete`), `the_reference_lists_the_tables_names` (both directions, over the sections
from `## Both binaries` to `### Removed`), `each_key_alone_in_a_file_equals_its_variable_alone`, `a_default_in_the_table_is_what_the_parser_assumes`
(no file: the parser over the loader equals the parser over the bare map), `a_deprecated_alias_has_no_key`.

**Deviations.** Keys are snake_case (the owner's answer 1). Variables added since the survey got keys: `MODEL_WIRE` `model.wire`,
`ADAM_STORE_WRITE_PATH` `store.write_path`, `MEMORY_PROMOTION*` `memory.promotion.{mode,schedule,url,token,timeout,label_key}`
(`token` and `label_key` are secrets). `ADAM_REFERENCES_FILE` is `agent.references_file`, coder only. Defaults are in the table only where
the equivalence test proved them: none for the two aliased database settings, `DEFAULT_MODEL_CONTEXT_WINDOW`, `SESSION_MAX_WORKING`
(cut down from `SESSION_MAX_OPEN`), the four `MODEL_IMAGE_*` and `RUN_CERT_RENEW_FRACTION` (setting any of them changes validation).
`RUST_LOG` and `EXPORT_PSEUDONYM_KEY` are `allow_empty` (blank was a value). A number-or-word setting is a string key (write `"30"`);
C3's schema should say so. A secret list is written as one `${VAR}` element. Through a lookup a non-UTF-8 `OTEL_*` is unset (it was a warning).

**For C3:** `config print` and `check` read `keys()` and `Settings::layer`; the schema comes from the same rows (`Kind`, `Secret`, `default`).
**For C4:** nothing in the chart changed; the keys to render are the rows of the two tables, per-pod `WORKER_ID`, `ROLE` and `RUN_POD_INSTANCE` stay variables.

## Slice C3 built (2026-11-29)

The schema, `config print`, `config print --emit-file` and `config check` for `adam-coder` and `adam-agent`.

| Piece | Where |
|---|---|
| Schema from the table (`generate`, `render`: keys sorted, so the golden does not depend on `serde_json`'s map order) | `crates/adam-config/src/schema.rs:36`, `:78` |
| `effective` (YAML, `<redacted>`, `# layer`) and `emit_file` (`${VAR}`, `$${` escape) | `crates/adam-config/src/print.rs:106`, `:137` |
| `Settings::is_secret`; a top-level `$schema` string is ignored | `crates/adam-config/src/lib.rs` (`is_secret`), `src/source.rs:124` |
| The `config` command (`parse`, `run`, the exit codes 0, 64, 78, 71) | `crates/adam-service/src/config_cmd.rs:60`, `:134` |
| Wiring before the logger starts; `SCHEMA_URL` | `bin/adam-coder/src/main.rs:91`, `bin/adam-agent/src/main.rs:106`, `config.rs` of each |
| Committed schemas and examples | `docs/reference/adam-coder.config.schema.json`, `adam-agent.config.schema.json`, `docs/reference/config-examples/` |
| The checks | `crates/adam-config/src/testkit.rs` (C3 section); `bin/*/tests/config_schema.rs`, `bin/*/tests/config_command.rs` |

Proofs (the C3 row): `the_committed_schema_equals_the_generated_one` (`ADAM_UPDATE_GOLDEN=1` rewrites it),
`every_example_file_validates_against_the_schema` (each example validates, loads with its references set, and the `.full.` one
sets every key), `the_schema_agrees_with_the_loader_on_every_key` (right kind accepted, wrong kind, a literal secret and an unknown key
refused), `config_print_redacts_every_secret_key`, `config_print_sources_names_the_layer`, `emit_file_writes_references_not_values`
(and the adopted file loads to the same texts), `config_check_exits_78_with_every_problem`, `config_works_before_and_after_the_subcommand`,
`no_command_prints_a_planted_secret` (the process: `print`, `print --sources`, `check`, `--emit-file` and `--help` over planted
secrets in the environment and in a `${file:...}` reference).

**Decisions and deviations.**

* A schema for each binary, not one (the people page, Amended). The schema's descriptions are the first sentence of each variable's row
  on `docs/reference/environment.md` (the table has no prose); a variable that shares a row shares its sentence.
* No new dependency: `jsonschema` 0.58 is already in the lockfile (used by `adam-ui`, `adam-a2a`, `adam-runtime`,
  `adam-llm-agent`) and is now an optional dependency of `adam-config`, behind `testkit`. `schemars` is not used, as the ADR said.
* `config check` runs the loader and then the binary's own `Config::from_settings`, so it holds what a start holds (ranges, required
  values, files that must exist). It reads no deprecated alias into the file's keys, as before.
* `print` shows a value held as a secret as `"<redacted>"`: a secret key, a URL key (its password may be in it) and anything that came
  from a `${...}` reference. A key no layer set is not printed. `--sources` is the ADR's flag; without it no layer is named.
* `--emit-file` takes the keys the environment sets, and a URL key becomes `${VAR}` only when it carries a password. The names that have
  no key (`WORKER_ID`'s siblings in `ENV_ONLY`, the deprecated aliases) are not written.
* "The chart's values examples" of the C3 row are C4's: the chart does not render an `adam.yaml` yet.
* The adam-upgrade rows are C5's (the skill has no ADR 0099 row yet); C3 changes nothing a consumer must migrate.

**For C4:** `config check` is the check the chart's render test and `coder.yml` run on the rendered file
(`adam-coder config check --config <file>` in the image); `docs/reference/config-examples/*.minimal.yaml` is the shape to render.

## Slice C4 built (2026-11-30)

The chart `deploy/coder` renders the settings as `adam.yaml`. **Risk tier: high** (`aa-ssdlc`: the change touches infrastructure and
how secrets reach a pod, and it changes a contract another repository reads).

| Piece | Where |
|---|---|
| Key table (`VARIABLE key kind`, 143 rows, the schema's), the split of env into file and env, the env writer | `deploy/coder/templates/_config.tpl` (`coder.configKeys`, `coder.configSplit`, `coder.envItems`) |
| The env the templates always wrote, moved unchanged into two defines (no `extraEnv`) | `_config.tpl`: `coder.workerEnvRaw`, `coder.frontEnvRaw` |
| ConfigMaps `<release>-config` and, in split, `<release>-coder-front-config` | `templates/config-configmap.yaml`, `templates/front-config-configmap.yaml` |
| Mount (`config`, `subPath: adam.yaml`, read-only, `/etc/adam/adam.yaml`), volume, `checksum/config` | `templates/statefulset.yaml`, `templates/front-deployment.yaml` |
| The checks | `deploy/coder/tests/render-check.sh` (the section "The settings are a file"), `deploy/coder/tests/config-check-in-image.sh`, step "The rendered adam.yaml passes config check, in the image" of `coder.yml` |

**What moves.** Every `value:` variable that has a row in the table and is not per pod leaves `env` for the file, typed by its row
(an integer, a boolean, a list from the comma text, `MODEL_EXTRA_BODY` as a mapping); a blank value is left out (blank is unset). A
`secretKeyRef` of a variable with a row stays in `env` and the file names it `${VAR}` (a list as one element). **Stays in env:** the
secrets, `ROLE`, `RUN_POD_INSTANCE`, `WORKER_ID` and `RUN_POD_NAMESPACE` (Downward API), `config.extraEnv` (the environment is above the
file), and the variables without a row (`SEARCH_MCP_TOKEN`, `CONTEXT7_API_KEY` are secrets the extra MCP file reads; the git sandbox's
own `GIT_SANDBOX_*`, `GITHUB_HOST` of the sidecar). Counts of variables that left the coder container's env, from the goldens:
combined 16, run-pods 23, cache 23, database-pool 22, a2a-split 21 (front 6, worker 15).

**Deviations from the decisions above.**

* **Two ConfigMaps in `topology: split`, not one.** The front reads less than the worker; one shared file would give the front
  `${MODEL_API_KEY}` references to a variable it does not have (exit 78) and the worker A2A settings it never had. Each pod's file is
  what its env was.
* **No `config.mode`** (the owner's answer 2).
* The file also names each secret as `${VAR}`; the variable stays the source.
* The render check reads the render through a *view* that writes each file setting back as the variable it was, so the ~250 existing
  assertions (`name: MODEL_AUTH`, `value: "key"`) still hold of what the pod reads; only the ones about the pod's shape changed
  (volumes and ConfigMap counts, quoting of two paths, the JSON object of `MODEL_EXTRA_BODY`). The helm that wrote the goldens is v4.3.2, CI's.
* The `# Created by CloudNativePG` comment in the DATABASE_URL env entry is gone from the render (the env is rebuilt from data).

**For C5:** the environment reference, `adam-upgrade` and `adam-agent-folder`; `docs/reference/environment.md` is not changed here.
