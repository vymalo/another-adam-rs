{{/*
The configuration of the coder, as a file (ADR 0099, slice C4).

The chart used to put every setting in the container's `env`. The binaries read an `adam.yaml` too
(`adam-agent config print` with `ADAM_PROFILE=coder`), and the environment still beats it. So the chart renders each setting that is not
a secret and not per pod into a ConfigMap, `adam.yaml`, mounted at /etc/adam/adam.yaml (the path the binaries
read without being told), and leaves in `env` only:

  * the secrets (a `secretKeyRef`), which the file names as `${VAR}` references;
  * the per-pod values: ROLE (the front and the worker of topology=split differ by it), RUN_POD_INSTANCE, and
    what comes from the Downward API (WORKER_ID, RUN_POD_NAMESPACE);
  * `config.extraEnv`, the environment layer, which wins over the file.

The two lists at the end of this file (`coder.workerEnvRaw`, `coder.frontEnvRaw`) are the environment the chart
used to render, in the same order and under the same conditions. Nothing else decides what is a setting:
`coder.configSplit` reads the list and the table. A variable the table has no row for stays in `env`.
*/}}

{{/*
The table: one row for each variable of the coder profile of adam-agent, "VARIABLE key kind". The kind is s (a string), i (an
integer), n (a number), b (a boolean), l (a list: the variable's comma-separated text) and j (a JSON value). It is the
schema's table (docs/reference/adam-coder.config.schema.json: `x-adam-env`, the path, the type);
`cargo xtask chart render-check` generates it again from the schema and fails when the two differ.
*/}}
{{- define "coder.configKeys" }}
A2A_BEARER_TOKENS a2a.bearer_tokens l
A2A_CARD_SIGNING_JKU a2a.card_signing.jku s
A2A_CARD_SIGNING_KEY_FILE a2a.card_signing.key_file s
A2A_CARD_SIGNING_KEY_ID a2a.card_signing.key_id s
A2A_CATALOG a2a.catalog j
A2A_DOCS a2a.docs b
A2A_MEMORY a2a.memory b
A2A_PUSH_ALLOWED_URLS a2a.push.allowed_urls l
A2A_PUSH_ALLOW_PRIVATE a2a.push.allow_private b
A2A_PUSH_GIVE_UP_AFTER_SECS a2a.push.give_up_after_secs i
A2A_PUSH_REQUEST_TIMEOUT_SECS a2a.push.request_timeout_secs i
A2A_RESOURCES a2a.resources b
A2A_RESOURCES_BEARER_TOKENS a2a.resources_bearer_tokens l
A2A_SCHEDULES a2a.schedules b
A2A_SCHEDULES_MAX_PER_CALLER a2a.schedules_max_per_caller i
A2A_SCHEDULES_MAX_PROMPT_BYTES a2a.schedules_max_prompt_bytes i
A2A_SCHEDULES_MIN_INTERVAL_SECS a2a.schedules_min_interval_secs i
A2A_BINDINGS a2a.bindings l
ACTIVITY_BEARER_TOKENS activity.bearer_tokens l
ACTIVITY_LISTEN_ADDR activity.listen_addr s
ADAM_AGENT_DIR agent.dir s
ADAM_DATABASE_DIRECT_URL database.direct_url s
ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS database.pool.acquire_timeout_ms i
ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS database.pool.idle_timeout_ms i
ADAM_DATABASE_POOL_MAX_CONNECTIONS database.pool.max_connections i
ADAM_DATABASE_POOL_MAX_LIFETIME_MS database.pool.max_lifetime_ms i
ADAM_DATABASE_POOL_MIN_CONNECTIONS database.pool.min_connections i
ADAM_DATABASE_STATEMENT_TIMEOUT_MS database.statement_timeout_ms i
ADAM_EXTRA_MCP_FILE agent.extra_mcp_file s
ADAM_HOOKS_FILE hooks.file s
ADAM_REFERENCES_FILE agent.references_file s
ADAM_STORE_WRITE_PATH store.write_path s
ALLOWED_REPO_HOSTS coder.allowed_repo_hosts l
ALLOW_COMMANDS_NEXT_TO_SECRETS coder.allow_commands_next_to_secrets b
ALLOW_LOCAL_REPOS coder.allow_local_repos b
BACKGROUND_COMMANDS_MAX coder.background.max i
BACKGROUND_COMMAND_MAX_SECS coder.background.max_secs i
BACKGROUND_SWEEP_SECS coder.background.sweep_secs i
CHECK_OUTPUT_TAIL_BYTES coder.checks.output_tail_bytes i
CHECK_TIMEOUT_SECS coder.checks.timeout_secs i
COMMAND_CPU_MAX limits.command_cpu_max s
COMMAND_MEMORY_MAX limits.command_memory_max s
CREATE_REPO_OWNERS coder.create_repo_owners l
DATABASE_URL database.url s
DEFAULT_LOCALE locale.default s
DEFAULT_MODEL_CONTEXT_WINDOW model.context_window i
EXPORT_PSEUDONYM_KEY export.pseudonym_key s
GITHUB_API_URL github.api_url s
GITHUB_APP_ID github.app.id s
GITHUB_APP_INSTALLATION_ID github.app.installation_id i
GITHUB_APP_OWNERS github.app.owners l
GITHUB_APP_PRIVATE_KEY github.app.private_key s
GITHUB_APP_PRIVATE_KEY_PATH github.app.private_key_path s
GITHUB_MCP_URL github.mcp_url s
GITHUB_TOKEN github.token s
GIT_AUTHOR_EMAIL coder.git_author.email s
GIT_AUTHOR_NAME coder.git_author.name s
GIT_SANDBOX_SOCKET git_sandbox.socket s
HOOKS_ALLOW_PROGRAMS hooks.allow_programs b
IDENTITY_AGENT_NAMES identity.agent_names l
IDENTITY_MODE identity.mode s
IDENTITY_PROMPT_AUDIENCE identity.prompt_audience s
LANGUAGE_SERVERS coder.language_servers.enabled s
LANGUAGE_SERVERS_MAX coder.language_servers.max i
LANGUAGE_SERVER_IDLE_SECS coder.language_servers.idle_secs i
LEAF_CHAIN_FILE leaf.chain_file s
LEAF_ISSUER_AUDIENCE leaf.issuer.audience s
LEAF_ISSUER_URL leaf.issuer.url s
LEAF_KEY_FILE leaf.key_file s
LEAF_SOURCE leaf.source s
LEAF_TOKEN_PATH leaf.token_path s
LISTEN_ADDR a2a.listen_addr s
MAX_ACCESS_TIER coder.max_access_tier s
MAX_CHECK_CYCLES coder.checks.max_cycles i
MAX_GIT_PROCESSES limits.max_git_processes i
MAX_MODEL_CALLS limits.max_model_calls i
MAX_PARALLEL_TOOL_CALLS limits.max_parallel_tool_calls i
MAX_PROCESSES limits.max_processes i
MAX_RUN_CONTINUATIONS limits.max_run_continuations i
MAX_TOOL_CALLS_IN_FLIGHT limits.max_tool_calls_in_flight i
MCP_ALLOW_INSECURE mcp.allow_insecure b
MCP_ALLOW_STDIO mcp.allow_stdio b
MCP_ALLOW_URL_VARS mcp.allow_url_vars b
MCP_CA_FILE mcp.ca_file s
MCP_MAX_CALL_SECS mcp.max_call_secs i
MEMORY_PROMOTION memory.promotion.mode s
MEMORY_PROMOTION_LABEL_KEY memory.promotion.label_key s
MEMORY_PROMOTION_REVIEWER_API_KEY memory.promotion.reviewer.api_key s
MEMORY_PROMOTION_REVIEWER_BASE_URL memory.promotion.reviewer.base_url s
MEMORY_PROMOTION_REVIEWER_MODEL memory.promotion.reviewer.model s
MEMORY_PROMOTION_REVIEWER_WIRE memory.promotion.reviewer.wire s
MEMORY_PROMOTION_SCHEDULE memory.promotion.schedule s
MEMORY_PROMOTION_TIMEOUT memory.promotion.timeout s
MEMORY_PROMOTION_TOKEN memory.promotion.token s
MEMORY_PROMOTION_URL memory.promotion.url s
MEMORY_URL memory.url s
MIRROR_IDLE_TTL coder.workspace.mirror_idle_ttl i
MODEL model.alias s
MODEL_ALIASES_FILE model.aliases_file s
MODEL_ANTHROPIC_AUTH model.anthropic.auth s
MODEL_ANTHROPIC_VERSION model.anthropic.version s
MODEL_API_KEY model.api_key s
MODEL_AUTH model.auth s
MODEL_BACKGROUND_WINDOW model.background_window s
MODEL_BASE_URL model.base_url s
MODEL_BATCH model.batch b
MODEL_CA_FILE model.ca_file s
MODEL_ECHO_REASONING model.echo_reasoning s
MODEL_EXTRA_BODY model.extra_body j
MODEL_IMAGE_MAX_BYTES model.image.max_bytes i
MODEL_IMAGE_MAX_COUNT model.image.max_count i
MODEL_IMAGE_MAX_SIDE model.image.max_side i
MODEL_IMAGE_SOURCES model.image.sources l
MODEL_INPUT_MODALITIES model.input_modalities l
MODEL_JOB_MAX_WAIT model.job_max_wait s
MODEL_OAUTH_CLIENT_ID model.oauth.client_id s
MODEL_OAUTH_ISSUER model.oauth.issuer s
MODEL_OAUTH_SCOPE model.oauth.scope s
MODEL_OUTPUT_MODALITIES model.output_modalities l
MODEL_PARK_LIMIT model.park_limit s
MODEL_PEAK_HOURS model.peak_hours s
MODEL_PROMPT_CACHE_KEY model.prompt_cache_key s
MODEL_PROVIDER model.provider s
MODEL_SERVICE_TIER model.service_tier s
MODEL_SWITCH_CONFIRM model.switch_confirm s
MODEL_TIER_BUDGET_BACKOFF model.tier_budget.backoff s
MODEL_TIER_BUDGET_MAX_WAIT model.tier_budget.max_wait s
MODEL_TIER_BUDGET_RETRIES model.tier_budget.retries i
MODEL_TOKENS_PER_MINUTE model.tokens_per_minute i
MODEL_URGENCY_CEILING model.urgency.ceiling s
MODEL_URGENCY_DEFERRED_ORDER model.urgency.deferred_order s
MODEL_URGENCY_FALLBACK model.urgency.fallback s
MODEL_URGENCY_RETENTION model.urgency.retention s
MODEL_WIRE model.wire s
NOTIFY_LOCAL_ONLY notify.local_only b
OTEL_EXPORTER_OTLP_ENDPOINT otel.endpoint s
OTEL_SERVICE_NAME otel.service_name s
PERSON_AUDIENCE person.audience s
PERSON_CA_FILE person.ca_file s
PERSON_ISSUER person.issuer s
PERSON_JWKS_URL person.jwks_url s
PERSON_LEASE_KEY person.lease_key s
PERSON_LEASE_KEY_FILE person.lease_key_file s
PERSON_MODE person.mode s
PERSON_REQUIRED person.required b
PR_DRAFT coder.pr_draft b
PUBLIC_URL a2a.public_url s
ROLE role s
RUN_ENVIRONMENT run_pod.environment s
RUN_POD_CONTAINER run_pod.container s
RUN_POD_CPU_GUARD run_pod.cpu_guard.enabled b
RUN_POD_CPU_GUARD_ACTION run_pod.cpu_guard.action s
RUN_POD_CPU_GUARD_HIGH_FRACTION run_pod.cpu_guard.high_fraction n
RUN_POD_CPU_GUARD_QUIET_SECS run_pod.cpu_guard.quiet_secs i
RUN_POD_CPU_GUARD_SAMPLE_SECS run_pod.cpu_guard.sample_secs i
RUN_POD_CPU_GUARD_SOURCE run_pod.cpu_guard.source s
RUN_POD_CPU_GUARD_SUSTAINED_SECS run_pod.cpu_guard.sustained_secs i
RUN_POD_CPU_GUARD_WARMUP_SECS run_pod.cpu_guard.warmup_secs i
RUN_POD_CPU_GUARD_WARN_SECS run_pod.cpu_guard.warn_secs i
RUN_POD_EXEC_BINARY run_pod.exec_binary s
RUN_POD_IDLE_SECS run_pod.idle_secs i
RUN_POD_INSTANCE run_pod.instance s
RUN_POD_NAMESPACE run_pod.namespace s
RUN_POD_READY_TIMEOUT_SECS run_pod.ready_timeout_secs i
RUN_POD_REPOSITORY_IMAGES run_pod.repository_images l
RUN_POD_TEMPLATE_FILE run_pod.template_file s
RUN_POD_WORKSPACE_IMAGE run_pod.workspace_image s
RUN_POD_WAIT_SECS run_pod.wait_secs i
RUN_RETENTION_DAYS retention.days s
RUN_RETENTION_SWEEP_SECS retention.sweep_secs i
RUST_LOG log.filter s
SCRATCH_CHECK_CYCLES coder.scratch.check_cycles i
SCRATCH_IDLE_DAYS coder.scratch.idle_days i
SESSION_IDLE_DAYS session.idle_days i
SESSION_MAX_OPEN session.max_open i
SESSION_MAX_ROUNDS session.max_rounds i
SESSION_MAX_WORKING session.max_working i
SI_MEMORY memory.si s
SI_MEMORY_DIR memory.si_dir s
THREAD_TOOLS_MAX_CALL_SECS limits.thread_tools_max_call_secs i
UPLOADS_INLINE_MAX_BYTES uploads.inline_max_bytes i
VERIFY_IDP_KEY verify.idp_key s
VERIFY_RECORDS_PREFIX verify.records_prefix s
VERIFY_REDIS_CA_FILE verify.redis.ca_file s
VERIFY_REDIS_CLUSTER verify.redis.cluster b
VERIFY_REDIS_URL verify.redis.url s
VERIFY_REPLAY_PREFIX verify.replay_prefix s
WORKERS workers i
WORKER_ID worker_id s
WORKSPACE_PLACEMENT coder.workspace.placement s
WORKSPACE_ROOT coder.workspace.root s
WORKSPACE_SWEEP_SECS coder.workspace.sweep_secs i
{{- end }}

{{/* Names the pod keeps in its environment though the table has a row for them: they differ from pod to pod. */}}
{{- define "coder.configPerPod" -}}
ROLE RUN_POD_INSTANCE WORKER_ID RUN_POD_NAMESPACE
{{- end -}}

{{/*
Split an environment list (the text of `- name:` items) into what stays in the environment and the settings of
the file. The argument is a dict, {kind: "worker" or "front", ctx: the chart's context}. Renders JSON,
{"env": [...], "settings": {...}}; read it with `fromJson`.

  * `value` of a variable with a row: a setting. A blank value is unset for the binary, so it is left out.
  * `secretKeyRef` of a variable with a row: stays in `env`, and the file names it, `${VAR}`.
  * anything else (a `fieldRef`, a variable with no row, a per-pod name): stays in `env`.
*/}}
{{- define "coder.configSplit" -}}
{{- $table := dict -}}
{{- range $line := splitList "\n" (include "coder.configKeys" . | trim) -}}
{{- $f := splitList " " (trim $line) -}}
{{- if eq (len $f) 3 -}}
{{- $_ := set $table (index $f 0) (dict "key" (index $f 1) "kind" (index $f 2)) -}}
{{- end -}}
{{- end -}}
{{- $perPod := splitList " " (include "coder.configPerPod" .) -}}
{{- $text := ternary (include "coder.frontEnvRaw" .ctx) (include "coder.workerEnvRaw" .ctx) (eq .kind "front") -}}
{{- $keep := list -}}
{{- $root := dict -}}
{{- range $e := (fromYamlArray $text) -}}
{{- $name := $e.name -}}
{{- $row := dict -}}
{{- if and (hasKey $table $name) (not (has $name $perPod)) -}}{{- $row = get $table $name -}}{{- end -}}
{{- $val := "" -}}
{{- $set := false -}}
{{- if not $row -}}
{{- $keep = append $keep $e -}}
{{- else if hasKey $e "value" -}}
{{- $t := toString $e.value | trim -}}
{{- if $t -}}
{{- $set = true -}}
{{- if eq $row.kind "i" -}}
{{- $val = ternary (int64 $t) $t (regexMatch "^-?[0-9]+$" $t) -}}
{{- else if eq $row.kind "n" -}}
{{- $val = ternary (float64 $t) $t (regexMatch "^[0-9]+(\\.[0-9]+)?$" $t) -}}
{{- else if eq $row.kind "b" -}}
{{- $val = ternary (eq $t "true") $t (has $t (list "true" "false")) -}}
{{- else if eq $row.kind "l" -}}
{{- $items := list -}}
{{- range $i := splitList "," $t -}}{{- if trim $i -}}{{- $items = append $items (trim $i) -}}{{- end -}}{{- end -}}
{{- $val = $items -}}
{{- else if eq $row.kind "j" -}}
{{- $val = mustFromJson $t -}}
{{- else -}}
{{- $val = $t -}}
{{- end -}}
{{- end -}}
{{- else if and (kindIs "map" $e.valueFrom) (hasKey $e.valueFrom "secretKeyRef") -}}
{{- $keep = append $keep $e -}}
{{- $set = true -}}
{{- $ref := printf "${%s}" $name -}}
{{- $val = ternary (list $ref) $ref (eq $row.kind "l") -}}
{{- else -}}
{{- $keep = append $keep $e -}}
{{- end -}}
{{- if $set -}}
{{- $cur := $root -}}
{{- $parts := splitList "." $row.key -}}
{{- range $i, $p := $parts -}}
{{- if eq $i (sub (len $parts) 1) -}}
{{- $_ := set $cur $p $val -}}
{{- else -}}
{{- if not (hasKey $cur $p) -}}{{- $_ := set $cur $p (dict) -}}{{- end -}}
{{- $cur = get $cur $p -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- dict "env" $keep "settings" $root | toJson -}}
{{- end -}}

{{/* The environment and the settings of the combined pod or the split worker, and of the split front. */}}
{{- define "coder.workerEnvSplit" -}}{{- include "coder.configSplit" (dict "kind" "worker" "ctx" .) -}}{{- end -}}
{{- define "coder.frontEnvSplit" -}}{{- include "coder.configSplit" (dict "kind" "front" "ctx" .) -}}{{- end -}}

{{/*
Environment items as the chart always wrote them (name, then value or valueFrom, a value always quoted), for the
items coder.configSplit left in `env`. Indent the result to the env list.
*/}}
{{- define "coder.envItems" -}}
{{- range . }}
- name: {{ .name }}
{{- if hasKey . "value" }}
  value: {{ .value | quote }}
{{- else if and (kindIs "map" .valueFrom) (hasKey .valueFrom "secretKeyRef") }}
  valueFrom:
    secretKeyRef:
      name: {{ .valueFrom.secretKeyRef.name }}
      key: {{ .valueFrom.secretKeyRef.key }}
{{- else }}
  {{- omit . "name" | toYaml | nindent 2 }}
{{- end }}
{{- end }}
{{- end -}}

{{- define "coder.configMapName" -}}{{ include "coder.fullname" . }}-config{{- end -}}
{{- define "coder.frontConfigMapName" -}}{{ include "coder.frontName" . }}-config{{- end -}}
{{- define "coder.configFile" -}}/etc/adam/adam.yaml{{- end -}}

{{/*
The body of adam.yaml for one workload (the argument is the JSON of coder.workerEnvSplit or coder.frontEnvSplit).
The schema line is for an editor. Keys are sorted, so the file, and its checksum, do not depend on the order of
the values.
*/}}
{{- define "coder.configYaml" -}}
# yaml-language-server: $schema=https://raw.githubusercontent.com/vymalo/another-adam-rs/main/docs/reference/adam-coder.config.schema.json
# Rendered by the chart (ADR 0099): the settings of this deployment. The environment of the pod wins over it, and
# a secret is a reference, ${VAR}, to a variable the pod gets from a Secret. A change is a restart.
{{ (fromJson .).settings | toYaml }}
{{- end -}}

{{/*
The leaf's settings (adam ADR 0109): the issuer, its address and name, and where the projected token is. Every role reads
them, so both lists below include it. Nothing is rendered when `leaf.enabled` is off.
*/}}
{{- define "coder.leafEnv" -}}
{{- if include "coder.leaf" . }}
- name: LEAF_SOURCE
  value: "issuer"
- name: LEAF_ISSUER_URL
  value: {{ .Values.leaf.issuerUrl | quote }}
- name: LEAF_ISSUER_AUDIENCE
  value: {{ .Values.leaf.audience | quote }}
- name: LEAF_TOKEN_PATH
  value: {{ include "coder.leafTokenPath" . | quote }}
{{- end }}
{{- end -}}

{{/*
The private CA file of the MCP servers and the thread-tools endpoint (adam MCP_CA_FILE, values `mcp.caConfigMap`). Every role that
runs the agent reads it, so both lists below include it. Nothing is rendered without a named ConfigMap.
*/}}
{{- define "coder.mcpCaEnv" -}}
{{- if include "coder.mcpCa" . }}
- name: MCP_CA_FILE
  value: {{ include "coder.mcpCaPath" . | quote }}
{{- end }}
{{- end -}}

{{/*
The check of a call on /rpc and who the user is (adam ADRs 0108 and 0110, values `verify` and `identity`): the identity provider's
Redis (its URL from a Secret, never a value), the key that seals its records, the prefixes and the identity mode. Every role that
serves A2A reads them, so both lists below include it. Nothing is rendered while `verify.enabled` is off: the agent then serves no /rpc.
*/}}
{{- define "coder.verifyEnv" -}}
{{- if .Values.verify.enabled }}
- name: VERIFY_REDIS_URL
  valueFrom:
    secretKeyRef:
      name: {{ .Values.verify.redisUrlSecret.name }}
      key: {{ .Values.verify.redisUrlSecret.key }}
- name: VERIFY_IDP_KEY
  value: {{ .Values.verify.idpKey | quote }}
{{- if .Values.verify.cluster }}
- name: VERIFY_REDIS_CLUSTER
  value: "true"
{{- end }}
{{- with .Values.verify.caFile }}
- name: VERIFY_REDIS_CA_FILE
  value: {{ . | quote }}
{{- end }}
{{- with .Values.verify.recordsPrefix }}
- name: VERIFY_RECORDS_PREFIX
  value: {{ . | quote }}
{{- end }}
{{- with .Values.verify.replayPrefix }}
- name: VERIFY_REPLAY_PREFIX
  value: {{ . | quote }}
{{- end }}
{{- with .Values.identity.mode }}
- name: IDENTITY_MODE
  value: {{ . | quote }}
{{- end }}
{{- with .Values.identity.agentNames }}
- name: IDENTITY_AGENT_NAMES
  value: {{ . | quote }}
{{- end }}
{{- with .Values.identity.promptAudience }}
- name: IDENTITY_PROMPT_AUDIENCE
  value: {{ . | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{- define "coder.workerEnvRaw" -}}
{{- $split := eq .Values.topology "split" -}}
{{- $githubApp := include "coder.githubApp" . -}}
{{- /* The image's binary is `adam-agent`, which serves the profile this names (ADR 0109). It has no key: the profile decides which table the file is read against. */}}
- name: ADAM_PROFILE
  value: "coder"
- name: LISTEN_ADDR
  value: "0.0.0.0:8080"
{{- if include "coder.runsWorkers" . }}
- name: WORKSPACE_ROOT
  value: /work
{{- with include "coder.placement" . }}
- name: WORKSPACE_PLACEMENT
  value: {{ . | quote }}
{{- end }}
{{- if or (include "coder.pinsRuns" .) (include "coder.runPods" .) }}
{{- /* A pinned run stays with the worker of that name: the pod name is stable per StatefulSet ordinal. Run pods are annotated with it, and a worker sweeps only its own. */}}
- name: WORKER_ID
  valueFrom:
    fieldRef:
      fieldPath: metadata.name
{{- end }}
{{- end }}
{{- /* topology=split: this StatefulSet is the worker; the front is its own Deployment. */}}
{{- with (ternary "worker" .Values.config.role $split) }}
- name: ROLE
  value: {{ . | quote }}
{{- end }}
{{- if not $split }}
- name: PUBLIC_URL
  value: {{ include "coder.publicUrl" . | quote }}
{{- end }}
{{- with include "coder.maxAccessTier" . }}
{{- /* accessTiers.max: the highest access tier a person may pick, read by every role. Nothing is rendered for the default (auto). */}}
- name: MAX_ACCESS_TIER
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.uploadsInlineMaxBytes" . }}
{{- /* uploads.inlineMaxBytes: the largest upload the card lists (uploads/v1). Nothing is rendered for the default. */}}
- name: UPLOADS_INLINE_MAX_BYTES
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.maxParallelToolCalls" . }}
{{- /* config.maxParallelToolCalls: the tool calls of a model turn that run at once (ADR 0049), read by every role for the session bounds a control plane holds a person's start.config to (ADR 0054). Unset: the binary's 10. */}}
- name: MAX_PARALLEL_TOOL_CALLS
  value: {{ . | quote }}
{{- end }}
{{- with (include "coder.leafEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- with (include "coder.mcpCaEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- with (include "coder.verifyEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- /* config.a2aBindings: the A2A bindings the agent serves, `signed` (its own API on /rpc) and `standard` (JSON-RPC at `/`, HTTP+JSON, for callers that are not ours), any, both or none (adam ADR 0108, amended 2026-12-06). Empty by default: nothing is rendered. */}}
{{- with .Values.config.a2aBindings }}
- name: A2A_BINDINGS
  value: {{ join "," . | quote }}
{{- end }}
{{- /* config.a2aSchedules: the `schedules/v1` extension (a caller's own schedules). Off by default: nothing is rendered. The limits are A2A_SCHEDULES_* in config.extraEnv. */}}
{{- if .Values.config.a2aSchedules }}
- name: A2A_SCHEDULES
  value: "true"
{{- end }}
{{- if include "coder.runsWorkers" . }}
- name: MODEL_BASE_URL
  {{- if include "coder.modelBaseUrlFromSecret" . }}
  {{- /* config.modelBaseUrlFromSecret: the gateway's URL is in AWS, never in values or git. */}}
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: MODEL_BASE_URL
  {{- else }}
  value: {{ .Values.config.modelBaseUrl | quote }}
  {{- end }}
- name: MODEL
  value: {{ .Values.config.model | quote }}
{{- with include "coder.modelAuth" . }}
{{- /* config.modelAuth: key, device, injector or leaf (MODEL_AUTH). */}}
- name: MODEL_AUTH
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelWire }}
{{- /* config.modelWire: responses, chat or anthropic (MODEL_WIRE, ADR 0097); nothing is rendered when it is empty. */}}
- name: MODEL_WIRE
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelAnthropicAuth }}
{{- /* config.modelAnthropicAuth: x-api-key or bearer (MODEL_ANTHROPIC_AUTH, the anthropic wire only). */}}
- name: MODEL_ANTHROPIC_AUTH
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelAnthropicVersion }}
{{- /* config.modelAnthropicVersion: the anthropic-version header (MODEL_ANTHROPIC_VERSION, the anthropic wire only). */}}
- name: MODEL_ANTHROPIC_VERSION
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.modelExtraBody" . }}
{{- /* config.modelExtraBody: a JSON object merged into every model request (not a secret). */}}
- name: MODEL_EXTRA_BODY
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelEchoReasoning }}
- name: MODEL_ECHO_REASONING
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.modelContextWindow" . }}
{{- /* config.modelContextWindow: the window of a model whose profile names none (ADR 0088). */}}
- name: DEFAULT_MODEL_CONTEXT_WINDOW
  value: {{ . | quote }}
{{- end }}
{{- /* The urgency settings (ADR 0098): each rendered only when set. */}}
{{- range $line := splitList "\n" (include "coder.urgencyKeys" .) }}
{{- $p := splitList " " $line }}
{{- with include "coder.urgencyText" (get $.Values.config (index $p 0)) }}
- name: {{ index $p 1 }}
  value: {{ . | quote }}
{{- end }}
{{- end }}
{{- if include "coder.modelProfiles" . }}
{{- /* config.modelProfiles: the per-model profiles file (ADR 0063, ADR 0064). */}}
- name: MODEL_ALIASES_FILE
  value: {{ include "coder.modelProfilesFile" . | quote }}
{{- end }}
- name: WORKERS
  value: {{ .Values.config.workers | quote }}
{{- /* The process pools and the limits of one command (ADR 0065). Unset: nothing is rendered and the binary's own defaults apply. */}}
{{- with include "coder.settingText" .Values.config.maxProcesses }}
- name: MAX_PROCESSES
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.settingText" .Values.config.maxGitProcesses }}
- name: MAX_GIT_PROCESSES
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.settingText" .Values.config.commandMemoryMax }}
- name: COMMAND_MEMORY_MAX
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.settingText" .Values.config.commandCpuMax }}
- name: COMMAND_CPU_MAX
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelPromptCacheKey }}
- name: MODEL_PROMPT_CACHE_KEY
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.modelInputModalities }}
- name: MODEL_INPUT_MODALITIES
  value: {{ . | quote }}
{{- end }}
{{- with .Values.config.languageServers }}
- name: LANGUAGE_SERVERS
  value: {{ . | quote }}
{{- end }}
{{- with (include "coder.sessionEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- if include "coder.runsWorkers" . }}
{{- /* The coder's memory (ADR 0081): config.siMemory (SI_MEMORY, on or off), config.siMemoryDir (SI_MEMORY_DIR, the folder L1 keeps its problems in) and config.memory.urlSecret (MEMORY_URL, the L2 store, always from a Secret and never a literal). Each unset renders nothing. */}}
{{- with .Values.config.siMemory }}
- name: SI_MEMORY
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.siMemoryDir" . }}
- name: SI_MEMORY_DIR
  value: {{ . | quote }}
{{- end }}
{{- if include "coder.memoryUrlSecret" . }}
- name: MEMORY_URL
  valueFrom:
    secretKeyRef:
      name: {{ .Values.config.memory.urlSecret.name }}
      key: {{ .Values.config.memory.urlSecret.key }}
{{- end }}
{{- /* The promotion pass (ADR 0096): config.memoryPromotion.mode (MEMORY_PROMOTION), .schedule, .url, .timeout, and the delegate's token from a Secret, never a literal. Nothing renders while the mode is empty. */}}
{{- with include "coder.memoryPromotionMode" . }}
- name: MEMORY_PROMOTION
  value: {{ . | quote }}
{{- with $.Values.config.memoryPromotion.schedule }}
- name: MEMORY_PROMOTION_SCHEDULE
  value: {{ . | quote }}
{{- end }}
{{- with $.Values.config.memoryPromotion.timeout }}
- name: MEMORY_PROMOTION_TIMEOUT
  value: {{ . | quote }}
{{- end }}
{{- if eq . "a2a" }}
- name: MEMORY_PROMOTION_URL
  value: {{ $.Values.config.memoryPromotion.url | quote }}
{{- end }}
{{- end }}
{{- if include "coder.memoryPromotionTokenSecret" . }}
- name: MEMORY_PROMOTION_TOKEN
  valueFrom:
    secretKeyRef:
      name: {{ .Values.config.memoryPromotion.tokenSecret.name }}
      key: {{ .Values.config.memoryPromotion.tokenSecret.key }}
{{- end }}
{{- end }}
{{- if include "coder.hooks" . }}
{{- /* config.hooks: the deployment's hook programs (ADR 0050, slice P3). The switch is the deployment's own and is validated true. */}}
- name: ADAM_HOOKS_FILE
  value: {{ include "coder.hooksFile" . | quote }}
- name: HOOKS_ALLOW_PROGRAMS
  value: {{ .Values.config.hooks.allowPrograms | quote }}
{{- end }}
{{- if include "coder.references" . }}
{{- /* config.references: the read-only repositories file. */}}
- name: ADAM_REFERENCES_FILE
  value: {{ include "coder.referencesFile" . | quote }}
{{- end }}
- name: MAX_CHECK_CYCLES
  value: {{ .Values.config.maxCheckCycles | quote }}
- name: CHECK_TIMEOUT_SECS
  value: {{ .Values.config.checkTimeoutSecs | quote }}
- name: WORKSPACE_SWEEP_SECS
  value: {{ .Values.config.workspaceSweepSecs | quote }}
{{- /* config.mirrorIdleTtl (days): the janitor removes a mirror nothing has used for that long. 0, the binary's default, renders nothing. */}}
{{- if .Values.config.mirrorIdleTtl }}
- name: MIRROR_IDLE_TTL
  value: {{ .Values.config.mirrorIdleTtl | quote }}
{{- end }}
{{- /* Kept for one release: a vendored agent folder written before the GitHub MCP server became a sidecar (ADR 0017, D4) still starts it as a child process. The shipped mcp.json no longer does. The image sets nothing; a control plane connects no MCP server. */}}
- name: MCP_ALLOW_STDIO
  value: "true"
{{- if include "coder.extraMcp" . }}
{{- /* The extra MCP servers (mcp.*): merged over the agent's own mcp.json at startup. */}}
- name: ADAM_EXTRA_MCP_FILE
  value: {{ include "coder.extraMcpFile" . | quote }}
{{- end }}
{{- if include "coder.mcpInsecure" . }}
{{- /* mcp.websearch.allowInsecure: plain http to another machine, for EVERY server of the agent and for the thread-tools endpoints a sender announces. Never automatic. */}}
- name: MCP_ALLOW_INSECURE
  value: "true"
{{- end }}
{{- if include "coder.githubMcp" . }}
{{- /* The sidecar below, on loopback: the coder gives each call to it the credentials of that call. The shipped mcp.json names port 8082. */}}
- name: GITHUB_MCP_URL
  value: {{ printf "http://127.0.0.1:%d" (int64 .Values.githubMcp.port) | quote }}
{{- end }}
- name: ALLOWED_REPO_HOSTS
  value: {{ join "," .Values.config.allowedRepoHosts | quote }}
- name: GITHUB_API_URL
  value: {{ .Values.config.githubApiUrl | quote }}
{{- with .Values.github.createRepoOwners }}
{{- /* Off (no variable) unless owners are listed: the coder may create a repository for these, after the person agrees. */}}
- name: CREATE_REPO_OWNERS
  value: {{ join "," . | quote }}
{{- end }}
{{- if $githubApp }}
{{- /* github.auth=app: no GITHUB_TOKEN; the key is a file from the Secret mounted below. */}}
- name: GITHUB_APP_ID
  value: {{ include "coder.githubAppId" . | quote }}
{{- if include "coder.githubAppPinned" . }}
{{- /* A pin: this installation serves every repository. */}}
- name: GITHUB_APP_INSTALLATION_ID
  value: {{ include "coder.githubAppInstallationId" . | quote }}
{{- else }}
{{- /* No pin: the installation of each repository's owner is found, for these accounts only. */}}
- name: GITHUB_APP_OWNERS
  value: {{ include "coder.githubAppOwners" . | quote }}
{{- end }}
- name: GITHUB_APP_PRIVATE_KEY_PATH
  value: /var/run/secrets/github-app/private-key.pem
{{- end }}
{{- if include "coder.allowCommandsNextToSecrets" . }}
{{- /* runPods.allowCommandsNextToSecrets: the deployment accepts that a command can read the App's key file. Only ever rendered true. */}}
- name: ALLOW_COMMANDS_NEXT_TO_SECRETS
  value: "true"
{{- end }}
- name: PR_DRAFT
  value: {{ .Values.config.prDraft | quote }}
- name: GIT_AUTHOR_NAME
  value: {{ .Values.config.gitAuthorName | quote }}
- name: GIT_AUTHOR_EMAIL
  value: {{ .Values.config.gitAuthorEmail | quote }}
{{- if include "coder.runPods" . }}
{{- /* runPods.enabled (ADR 0019): a run's processes run in a pod of their own, made from the template below. */}}
- name: RUN_ENVIRONMENT
  value: kubernetes
- name: RUN_POD_TEMPLATE_FILE
  value: {{ include "coder.runPodTemplateFile" . | quote }}
- name: RUN_POD_NAMESPACE
  valueFrom:
    fieldRef:
      fieldPath: metadata.namespace
- name: RUN_POD_INSTANCE
  value: {{ .Release.Name | quote }}
- name: RUN_POD_CONTAINER
  value: {{ .Values.runPods.container | quote }}
- name: RUN_POD_READY_TIMEOUT_SECS
  value: {{ .Values.runPods.readyTimeoutSecs | quote }}
- name: RUN_POD_IDLE_SECS
  value: {{ .Values.runPods.idleSecs | quote }}
- name: RUN_POD_WAIT_SECS
  value: {{ .Values.runPods.waitSecs | quote }}
{{- with include "coder.runPodRepositoryImages" . }}
{{- /* ADR 0052: the image prefixes a repository's devcontainer.json may name (use_repository_environment). */}}
- name: RUN_POD_REPOSITORY_IMAGES
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.runPodWorkspaceImage" . }}
{{- /* ADR 0052, slice 7b: the workspace image a repository that opted in gets, pinned by digest. */}}
- name: RUN_POD_WORKSPACE_IMAGE
  value: {{ . | quote }}
{{- end }}
{{- if .Values.runPods.cpuGuard.enabled }}
{{- /* The CPU guard (draft, mining detection): off by default, and then nothing of it is rendered. */}}
- name: RUN_POD_CPU_GUARD
  value: "true"
- name: RUN_POD_CPU_GUARD_ACTION
  value: {{ .Values.runPods.cpuGuard.action | quote }}
- name: RUN_POD_CPU_GUARD_SOURCE
  value: {{ .Values.runPods.cpuGuard.source | quote }}
- name: RUN_POD_CPU_GUARD_SAMPLE_SECS
  value: {{ .Values.runPods.cpuGuard.sampleSecs | quote }}
- name: RUN_POD_CPU_GUARD_HIGH_FRACTION
  value: {{ .Values.runPods.cpuGuard.highFraction | quote }}
- name: RUN_POD_CPU_GUARD_QUIET_SECS
  value: {{ .Values.runPods.cpuGuard.quietSecs | quote }}
- name: RUN_POD_CPU_GUARD_SUSTAINED_SECS
  value: {{ .Values.runPods.cpuGuard.sustainedSecs | quote }}
- name: RUN_POD_CPU_GUARD_WARMUP_SECS
  value: {{ .Values.runPods.cpuGuard.warmupSecs | quote }}
- name: RUN_POD_CPU_GUARD_WARN_SECS
  value: {{ .Values.runPods.cpuGuard.warnSecs | quote }}
{{- end }}
{{- /* The git sandbox container below: the coder's git commands that carry no credential run there, and are never run here instead. */}}
- name: GIT_SANDBOX_SOCKET
  value: {{ include "coder.gitSandboxSocket" . | quote }}
{{- end }}
{{- end }}
{{- with (include "coder.otelEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- include "coder.databaseUrlEnv" . | nindent 0 }}
{{- with (include "coder.databasePoolEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- if .Values.externalSecrets.enabled }}
{{- if include "coder.runsWorkers" . }}
- name: MODEL_API_KEY
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: MODEL_API_KEY
{{- if not $githubApp }}
- name: GITHUB_TOKEN
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: GITHUB_TOKEN
{{- end }}
{{- if include "coder.mcpWebsearch" . }}
- name: SEARCH_MCP_TOKEN
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: SEARCH_MCP_TOKEN
{{- end }}
{{- if include "coder.mcpContext7" . }}
- name: CONTEXT7_API_KEY
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: CONTEXT7_API_KEY
{{- end }}
{{- end }}
{{- if not $split }}
- name: A2A_BEARER_TOKENS
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: A2A_BEARER_TOKENS
{{- end }}
{{- end }}
{{- if not $split }}
{{- /* a2a.*: the optional A2A features, off by default; the split worker serves no A2A. */}}
{{- with (include "coder.a2aEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- /* activity.*: its listener and its own tokens, from the Secret that was named. */}}
{{- with (include "coder.activityEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- end }}
{{- end -}}

{{- define "coder.frontEnvRaw" -}}
- name: ADAM_PROFILE
  value: "coder"
- name: LISTEN_ADDR
  value: "0.0.0.0:8080"
- name: ROLE
  value: "control-plane"
- name: PUBLIC_URL
  value: {{ include "coder.publicUrl" . | quote }}
{{- with include "coder.maxAccessTier" . }}
{{- /* accessTiers.max: the front declares the tiers up to it on the card and refuses a higher one. */}}
- name: MAX_ACCESS_TIER
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.uploadsInlineMaxBytes" . }}
{{- /* uploads.inlineMaxBytes: the largest upload the card lists (uploads/v1). Nothing is rendered for the default. */}}
- name: UPLOADS_INLINE_MAX_BYTES
  value: {{ . | quote }}
{{- end }}
{{- with include "coder.maxParallelToolCalls" . }}
{{- /* config.maxParallelToolCalls: read by every role, so the control plane holds a person's start.config to the same bound the workers apply (ADR 0054). Unset: the binary's 10. */}}
- name: MAX_PARALLEL_TOOL_CALLS
  value: {{ . | quote }}
{{- end }}
{{- with (include "coder.leafEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- with (include "coder.mcpCaEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- with (include "coder.verifyEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- /* config.a2aBindings: the A2A bindings the agent serves, `signed` (its own API on /rpc) and `standard` (JSON-RPC at `/`, HTTP+JSON, for callers that are not ours), any, both or none (adam ADR 0108, amended 2026-12-06). Empty by default: nothing is rendered. */}}
{{- with .Values.config.a2aBindings }}
- name: A2A_BINDINGS
  value: {{ join "," . | quote }}
{{- end }}
{{- /* config.a2aSchedules: the `schedules/v1` extension (a caller's own schedules). Off by default: nothing is rendered. The limits are A2A_SCHEDULES_* in config.extraEnv. */}}
{{- if .Values.config.a2aSchedules }}
- name: A2A_SCHEDULES
  value: "true"
{{- end }}
{{- with (include "coder.sessionEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- with (include "coder.otelEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- include "coder.databaseUrlEnv" . | nindent 0 }}
{{- with (include "coder.databasePoolEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- if .Values.externalSecrets.enabled }}
- name: A2A_BEARER_TOKENS
  valueFrom:
    secretKeyRef:
      name: {{ include "coder.secretName" . }}
      key: A2A_BEARER_TOKENS
{{- end }}
{{- /* a2a.*: the optional A2A features, off by default. */}}
{{- with (include "coder.a2aEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- /* activity.*: its listener and its own tokens, from the Secret that was named. */}}
{{- with (include "coder.activityEnv" . | trim) }}
{{- . | nindent 0 }}
{{- end }}
{{- end -}}
