{{/* Names and labels. */}}
{{- define "coder.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "coder.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "coder.selectorLabels" -}}
app.kubernetes.io/name: {{ include "coder.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "coder.labels" -}}
{{ include "coder.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end -}}

{{/* Name of the Secret the ExternalSecret creates. */}}
{{- define "coder.secretName" -}}
{{- default (include "coder.fullname" .) .Values.externalSecrets.targetSecretName -}}
{{- end -}}

{{/* Name of the CNPG Cluster; CNPG names its app Secret <cluster>-app. */}}
{{- define "coder.dbName" -}}
{{- printf "%s-db" (include "coder.fullname" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{/*
The DATABASE_URL entry of a container's env, for every pod that connects to the store (the
StatefulSet and the front). With `database.enabled` it is the `uri` key of the Secret CNPG
creates for the chart's own Cluster; otherwise it is `database.existingSecret` (the render
refuses to get here without one, see coder.validate). Indent it to the env list.
*/}}
{{- define "coder.databaseUrlEnv" -}}
- name: DATABASE_URL
  valueFrom:
    secretKeyRef:
{{- if .Values.database.enabled }}
      # Created by CloudNativePG for the app database and owner.
      name: {{ include "coder.dbName" . }}-app
      key: uri
{{- else }}
      # An existing database: the Secret is not this chart's.
      name: {{ .Values.database.existingSecret.name }}
      key: {{ default "uri" .Values.database.existingSecret.key }}
{{- end }}
{{- end -}}

{{/*
The database settings beyond DATABASE_URL (adam ADR 0092): ADAM_DATABASE_DIRECT_URL from
`database.directUrlSecret` and the pool's numbers from `database.pool.*` and
`database.statementTimeoutMs`. A value left null renders nothing, so the default render is the one
before these values existed. `0` is a value (min, idle, lifetime and the statement timeout use it for
"none"). Indent it to the env list; it may be empty.
*/}}
{{- define "coder.databasePoolEnv" -}}
{{- $db := .Values.database -}}
{{- $pool := default dict $db.pool -}}
{{- $direct := default dict $db.directUrlSecret -}}
{{- if $direct.name }}
- name: ADAM_DATABASE_DIRECT_URL
  valueFrom:
    secretKeyRef:
      name: {{ $direct.name }}
      key: {{ default "uri" $direct.key }}
{{- end }}
{{- range $env, $value := dict "ADAM_DATABASE_POOL_MAX_CONNECTIONS" $pool.maxConnections "ADAM_DATABASE_POOL_MIN_CONNECTIONS" $pool.minConnections "ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS" $pool.acquireTimeoutMs "ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS" $pool.idleTimeoutMs "ADAM_DATABASE_POOL_MAX_LIFETIME_MS" $pool.maxLifetimeMs "ADAM_DATABASE_STATEMENT_TIMEOUT_MS" $db.statementTimeoutMs }}
{{- if not (kindIs "invalid" $value) }}
- name: {{ $env }}
  value: {{ $value | int64 | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{/*
accessTiers.max (the highest access tier a person may pick), trimmed and folded to lower case. Empty
means the coder's own default, auto, and nothing is rendered.
*/}}
{{- define "coder.maxAccessTier" -}}
{{- default "" .Values.accessTiers.max | toString | trim | lower -}}
{{- end -}}

{{/*
uploads.inlineMaxBytes (the largest file the agent sends inline; a larger one asks for an upload slot), as the digits
of a whole number. A YAML number is read as a float by Helm, so it is formatted, not printed. Empty
means the binary's own default (10 MiB) and nothing is rendered.
*/}}
{{- define "coder.uploadsInlineMaxBytes" -}}
{{- $v := .Values.uploads.inlineMaxBytes -}}
{{- if kindIs "float64" $v -}}{{- printf "%d" (int64 $v) -}}{{- else -}}{{- default "" $v | toString | trim -}}{{- end -}}
{{- end -}}

{{/*
Whether this pod runs workers: every role but `control-plane` (an empty role is
`all`). The role is trimmed and lower-cased first, as the binary parses it, so
" Control-Plane " is a control plane here too. Renders "true" or nothing, so
`{{ if include "coder.runsWorkers" . }}` works. Only workers need the model, GitHub and workspace settings; a control
plane starts runs without them (see docs/architecture.md, "Roles").
*/}}
{{- define "coder.runsWorkers" -}}
{{- if ne (default "" .Values.config.role | trim | lower) "control-plane" -}}true{{- end -}}
{{- end -}}

{{/*
config.modelAuth (MODEL_AUTH): `key`, `device` or `injector`. The chart normalises it before rendering
(trim and lower case), so the binary sees one of the three words; the binary folds case but not
whitespace. Empty means nothing is rendered and the binary's own default, `key`, applies.
*/}}
{{- define "coder.modelAuth" -}}
{{- default "" .Values.config.modelAuth | toString | trim | lower -}}
{{- end -}}

{{/*
The value of config.modelBaseUrl in values.yaml, a placeholder that is never a real gateway (the
`.invalid` TLD is reserved, RFC 6761). It counts as "no URL given": with config.modelBaseUrlFromSecret
the chart accepts an empty value or this one, and refuses anything else. Keep it equal to values.yaml
(render-check.sh renders the option on with the default, so a drift fails there).
*/}}
{{- define "coder.modelBaseUrlPlaceholder" -}}https://gateway.example.invalid/v1{{- end -}}

{{/*
config.modelExtraBody as the JSON text MODEL_EXTRA_BODY holds: a map is rendered as compact JSON, a
string is used as written, and empty (or an empty map) is nothing at all.
*/}}
{{- define "coder.modelExtraBody" -}}
{{- $v := .Values.config.modelExtraBody -}}
{{- if kindIs "string" $v -}}
{{- trim $v -}}
{{- else if $v -}}
{{- toJson $v -}}
{{- end -}}
{{- end -}}

{{/*
config.modelContextWindow as the text DEFAULT_MODEL_CONTEXT_WINDOW holds (ADR 0088 of adam-rs; it rendered
MODEL_CONTEXT_WINDOW, now the binary's deprecated alias, before): Helm reads the numbers of a values file as
floats, so a whole one is written in full (1000000, not 1e+06); anything else is written as it is, for
_validate.tpl to refuse. Null or empty is nothing at all.
*/}}
{{- define "coder.modelContextWindow" -}}
{{- $v := .Values.config.modelContextWindow -}}
{{- if and (kindIs "float64" $v) (eq $v (floor $v)) -}}
{{- printf "%.0f" $v -}}
{{- else if not (kindIs "invalid" $v) -}}
{{- toString $v | trim -}}
{{- end -}}
{{- end -}}

{{/*
config.maxParallelToolCalls as the text MAX_PARALLEL_TOOL_CALLS holds: Helm reads the numbers of a values
file as floats, so a whole one is written in full; anything else is written as it is, for _validate.tpl to
refuse. Null or empty is nothing at all.
*/}}
{{- define "coder.maxParallelToolCalls" -}}
{{- $v := .Values.config.maxParallelToolCalls -}}
{{- if and (kindIs "float64" $v) (eq $v (floor $v)) -}}
{{- printf "%.0f" $v -}}
{{- else if not (kindIs "invalid" $v) -}}
{{- toString $v | trim -}}
{{- end -}}
{{- end -}}

{{/*
A setting's value as the text its variable holds (config.maxProcesses, config.maxGitProcesses,
config.commandMemoryMax, config.commandCpuMax): Helm reads the numbers of a values file as floats, so a
whole one is written in full; anything else is written as it is, for _validate.tpl or the binary to
refuse. Null or empty is nothing at all.
*/}}
{{- define "coder.settingText" -}}
{{- if and (kindIs "float64" .) (eq . (floor .)) -}}
{{- printf "%.0f" . -}}
{{- else if not (kindIs "invalid" .) -}}
{{- toString . | trim -}}
{{- end -}}
{{- end -}}

{{/*
Whether config.modelBaseUrl holds a URL somebody chose: not empty and not the placeholder above.
Renders "true" or nothing.
*/}}
{{- define "coder.modelBaseUrlLiteral" -}}
{{- $url := trim (toString (default "" .Values.config.modelBaseUrl)) -}}
{{- if and $url (ne $url (include "coder.modelBaseUrlPlaceholder" .)) -}}true{{- end -}}
{{- end -}}

{{/*
Whether MODEL_BASE_URL comes from the ExternalSecret (config.modelBaseUrlFromSecret) instead of
config.modelBaseUrl: the option is on and the role runs workers (a control plane never reads the
model). Renders "true" or nothing, like coder.runsWorkers.
*/}}
{{- define "coder.modelBaseUrlFromSecret" -}}
{{- if and (include "coder.runsWorkers" .) (eq (toString .Values.config.modelBaseUrlFromSecret) "true") -}}true{{- end -}}
{{- end -}}

{{/*
The optional A2A features (values `a2a.*`). Each renders "true" or nothing, like coder.runsWorkers.
Push notifications are on when the allow-list is not empty; the card signature when a Secret is named.
*/}}
{{- define "coder.a2aPush" -}}
{{- if .Values.a2a.push.allowedUrls -}}true{{- end -}}
{{- end -}}
{{- define "coder.a2aCardSigning" -}}
{{- if .Values.a2a.cardSigning.secretName -}}true{{- end -}}
{{- end -}}
{{/* Where the signing key's Secret is mounted. */}}
{{- define "coder.a2aCardSigningDir" -}}/var/run/secrets/card-signing{{- end -}}

{{/*
Whether the deployment signs model calls: the turn key is on (`externalSecrets.properties.turnSigningKey` or
`turnSigning.generate`), or `config.extraEnv` names a TURN_SIGNING_*, TURN_VERIFY_* or RUN_CERT_* variable (a
certificate for each run has no chart value of its own). The plain image does not sign and refuses every such
setting (exit 78), so a signing deployment runs the signed image: see `coder.image`. "true" or nothing.
*/}}
{{- define "coder.signing" -}}
{{- $on := false -}}
{{- if include "coder.turnSigning" . -}}{{- $on = true -}}{{- end -}}
{{- range $name, $_ := (.Values.config.extraEnv | default dict) -}}
{{- if or (hasPrefix "RUN_CERT_" $name) (hasPrefix "TURN_SIGNING_" $name) (hasPrefix "TURN_VERIFY_" $name) -}}{{- $on = true -}}{{- end -}}
{{- end -}}
{{- if $on -}}true{{- end -}}
{{- end -}}
{{/* Whether `config.extraEnv` names a RUN_CERT_* variable (a certificate for each run). "true" or nothing. */}}
{{- define "coder.runCertEnv" -}}
{{- $on := false -}}
{{- range $name, $_ := (.Values.config.extraEnv | default dict) -}}
{{- if hasPrefix "RUN_CERT_" $name -}}{{- $on = true -}}{{- end -}}
{{- end -}}
{{- if $on -}}true{{- end -}}
{{- end -}}
{{/*
The image of every container that runs the coder's own binaries: `image.repository`, or, when the deployment signs
(`coder.signing`), `image.signedRepository` (the `coder-signed` package: the same release, built with the `signing`
feature). Same `image.tag` either way. A default render, which signs nothing, is the plain image as it always was.
*/}}
{{- define "coder.image" -}}
{{- if include "coder.signing" . -}}{{ .Values.image.signedRepository }}{{- else -}}{{ .Values.image.repository }}{{- end -}}:{{ .Values.image.tag }}
{{- end -}}

{{/*
The turn key (values `externalSecrets.properties.turnSigningKey`, adam ADR 0068). Every role reads
it, so it is not under coder.runsWorkers. On when the ExternalSecret is enabled and names the
property; the chart never carries the key itself.
*/}}
{{- define "coder.turnSigning" -}}
{{- if include "coder.turnKeyGenerated" . -}}true
{{- else if and .Values.externalSecrets.enabled .Values.externalSecrets.properties.turnSigningKey -}}true{{- end -}}
{{- end -}}
{{/* Whether the turn key is generated in the cluster and pushed, rather than pulled. */}}
{{- define "coder.turnKeyGenerated" -}}
{{- if and .Values.externalSecrets.enabled .Values.turnSigning.generate.enabled -}}true{{- end -}}
{{- end -}}
{{/*
The Secret and the PushSecret that hold the key, and the Job that writes it. The first two must keep their name for
the life of the release (the Secret is what the pods mount); the Job's carries a hash of its pod template (see
`coder.turnKeyJobHash`). Every one of them stays within 63 characters, the limit a Job's name meets through the
`job-name` label its pods carry, so the fullname is shortened before the suffix is added rather than after.
*/}}
{{- define "coder.turnKeyJobName" -}}{{ printf "%s-turn-key" (include "coder.fullname" . | trunc 54 | trimSuffix "-") }}{{- end -}}
{{/* The Job's own name: the fullname shortened to 45 so that `-turn-key-<8 hex>` fits in 63. */}}
{{- define "coder.turnKeyJobResourceName" -}}{{ printf "%s-turn-key-%s" (include "coder.fullname" . | trunc 45 | trimSuffix "-") (include "coder.turnKeyJobHash" .) }}{{- end -}}
{{/*
The script the generating Job runs: idempotent, it writes the key only when the Secret holds none.
It is a helper so that the Job's name can hash it (`coder.turnKeyJobHash`).
*/}}
{{- define "coder.turnKeyScript" -}}
set -eu
name={{ include "coder.turnKeySecretName" . }}
if kubectl -n "$NAMESPACE" get secret "$name" -o jsonpath='{.data.private-key\.pem}' 2>/dev/null | grep -q .; then
  echo "the turn key already exists in $name; nothing to do"
  exit 0
fi
openssl genpkey -algorithm ed25519 -out /tmp/private-key.pem
kubectl -n "$NAMESPACE" create secret generic "$name" --from-file=private-key.pem=/tmp/private-key.pem --dry-run=client -o yaml \
  | kubectl -n "$NAMESPACE" apply -f -
rm -f /tmp/private-key.pem
{{- end -}}
{{/*
The ServiceAccount the generating Job runs as. Its own, not the namespace's `default` and not the coder's: the coder's
Role deliberately holds no Secret verb (run-pods-rbac.yaml), and the default account is granted nothing.
*/}}
{{- define "coder.turnKeyServiceAccountName" -}}{{ printf "%s-turn-key" (include "coder.fullname" . | trunc 54 | trimSuffix "-") }}{{- end -}}
{{/*
The Job's name carries a hash of what its pod template holds (the image, the account and the script): a Job's template
is immutable, so a change makes a **new** Job instead of failing `helm upgrade` with "field is immutable" for as long
as `ttlSecondsAfterFinished` keeps the finished one. The Secret and the PushSecret keep the stable name above.
*/}}
{{- define "coder.turnKeyJobHash" -}}
{{- printf "%s|%s|%s" .Values.turnSigning.generate.image (include "coder.turnKeyServiceAccountName" .) (include "coder.turnKeyScript" .) | sha256sum | trunc 8 }}
{{- end -}}
{{/* The Secret the key lives in: the generated one, or the ExternalSecret's. */}}
{{- define "coder.turnKeySecretName" -}}
{{- if include "coder.turnKeyGenerated" . -}}
{{ include "coder.turnKeyJobName" . }}
{{- else -}}
{{ include "coder.secretName" . }}
{{- end -}}
{{- end -}}
{{/* The Secret's key that holds the PEM: `private-key.pem` when generated, `TURN_SIGNING_KEY.pem` when pulled. */}}
{{- define "coder.turnKeyItemKey" -}}
{{- if include "coder.turnKeyGenerated" . -}}private-key.pem{{- else -}}TURN_SIGNING_KEY.pem{{- end -}}
{{- end -}}

{{/* Where the turn key's Secret is mounted. */}}
{{- define "coder.turnSigningDir" -}}/var/run/secrets/turn-signing{{- end -}}
{{/* The verify set, when the ExternalSecret also copies one. */}}
{{- define "coder.turnVerifyKeys" -}}
{{- if and (include "coder.turnSigning" .) .Values.externalSecrets.properties.turnVerifyKeys -}}true{{- end -}}
{{- end -}}

{{/*
The environment of the turn key, as list items for a container's `env`. Include it in every role:
a control plane signs and verifies too (ADR 0068 decision 9).
*/}}
{{- define "coder.turnSigningEnv" -}}
{{- if include "coder.turnSigning" . }}
- name: TURN_SIGNING_KEY_FILE
  value: {{ printf "%s/private-key.pem" (include "coder.turnSigningDir" .) | quote }}
{{- with .Values.turnSigning.keyId }}
- name: TURN_SIGNING_KEY_ID
  value: {{ . | quote }}
{{- end }}
{{- if include "coder.turnVerifyKeys" . }}
- name: TURN_VERIFY_KEYS_FILE
  value: {{ printf "%s/verify-keys.json" (include "coder.turnSigningDir" .) | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{/*
GET /internal/activity on a port of its own (values `activity`, adam ADR 0083): on the pods that serve
A2A, so on the Service's pods. Off by default, and then nothing of it is rendered.
*/}}
{{- define "coder.activity" -}}
{{- if .Values.activity.enabled -}}true{{- end -}}
{{- end -}}

{{/*
The environment of the activity listener, as list items for a container's `env`: the address, and the
tokens from the Secret that was named (never a value of the chart).
*/}}
{{- define "coder.activityEnv" -}}
{{- if include "coder.activity" . }}
- name: ACTIVITY_LISTEN_ADDR
  value: {{ printf "0.0.0.0:%d" (int64 .Values.activity.port) | quote }}
- name: ACTIVITY_BEARER_TOKENS
  valueFrom:
    secretKeyRef:
      name: {{ .Values.activity.tokensSecret.name | toString | trim }}
      key: {{ .Values.activity.tokensSecret.key }}
{{- end }}
{{- end -}}

{{/* The container port of the activity listener, as a list item for a container's `ports`. */}}
{{- define "coder.activityPort" -}}
{{- if include "coder.activity" . }}
- name: activity
  containerPort: {{ int64 .Values.activity.port }}
  protocol: TCP
{{- end }}
{{- end -}}

{{/*
The environment of the optional A2A features, as list items for a container's `env`. Include it only in
a pod that serves A2A (the combined StatefulSet, the split front).
*/}}
{{- define "coder.a2aEnv" -}}
{{- if include "coder.a2aPush" . }}
- name: A2A_PUSH_ALLOWED_URLS
  value: {{ join "," .Values.a2a.push.allowedUrls | quote }}
{{- if .Values.a2a.push.allowPrivateAddresses }}
- name: A2A_PUSH_ALLOW_PRIVATE
  value: "true"
{{- end }}
- name: A2A_PUSH_GIVE_UP_AFTER_SECS
  value: {{ int64 .Values.a2a.push.giveUpAfterSecs | quote }}
- name: A2A_PUSH_REQUEST_TIMEOUT_SECS
  value: {{ int64 .Values.a2a.push.requestTimeoutSecs | quote }}
{{- end }}
{{- if include "coder.a2aCardSigning" . }}
- name: A2A_CARD_SIGNING_KEY_FILE
  value: {{ printf "%s/private-key.pem" (include "coder.a2aCardSigningDir" .) | quote }}
{{- with .Values.a2a.cardSigning.keyId }}
- name: A2A_CARD_SIGNING_KEY_ID
  value: {{ . | quote }}
{{- end }}
{{- with .Values.a2a.cardSigning.jku }}
- name: A2A_CARD_SIGNING_JKU
  value: {{ . | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{/*
Whether this pod authenticates to GitHub as an App installation: github.auth=app, and the role runs workers
(a control plane never talks to GitHub). Renders "true" or nothing, like coder.runsWorkers.
*/}}
{{- define "coder.githubApp" -}}
{{- if and (eq (toString .Values.github.auth) "app") (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/*
Whether the deployment accepts that a command can read a secret of the coder's own container
(runPods.allowCommandsNextToSecrets): the value is true and the role runs workers (a control plane runs no
command). Renders "true" or nothing, like coder.runsWorkers. ALLOW_COMMANDS_NEXT_TO_SECRETS is rendered only then.
*/}}
{{- define "coder.allowCommandsNextToSecrets" -}}
{{- if and (eq (toString .Values.runPods.allowCommandsNextToSecrets) "true") (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/*
Whether a command of a run can read the GitHub App's private key: the pod authenticates as an App, whose key the
chart always mounts as a file, and the commands run in the coder's own container (no run pods: ADR 0052 removed
every other place they could run). The chart refuses it unless it is accepted, as the coder does
(`WorkerConfig::commands_can_read_the_app_key`, bin/adam-coder/src/config.rs). Renders "true" or nothing.
*/}}
{{- define "coder.commandsReadTheAppKey" -}}
{{- if and (include "coder.githubApp" .) (not (include "coder.runPods" .)) -}}true{{- end -}}
{{- end -}}

{{/*
Whether this pod runs the GitHub MCP server beside the coder (a native sidecar): githubMcp.enabled, and the
role runs workers (a control plane connects no MCP server). Renders "true" or nothing, like coder.runsWorkers.
*/}}
{{- define "coder.githubMcp" -}}
{{- if and .Values.githubMcp.enabled (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/*
GITHUB_APP_ID: the application ID or the client ID. A number from a values file is a float64 to Helm
and would print as 1.234567e+06, so numbers go through int64; a string (a client ID, or a quoted ID) is
used as it is.
*/}}
{{- define "coder.githubAppId" -}}
{{- $id := .Values.github.app.id -}}
{{- if kindIs "string" $id -}}{{- trim $id -}}{{- else if gt (int64 $id) 0 -}}{{- int64 $id -}}{{- end -}}
{{- end -}}

{{/*
Whether github.app.installationId is set at all (a pin): anything but empty or null, so that a bad value (0, abc) is
still caught by the validation and is not mistaken for "no pin". Renders "true" or nothing.
*/}}
{{- define "coder.githubAppPinned" -}}
{{- $n := .Values.github.app.installationId -}}
{{- if and (not (kindIs "invalid" $n)) (ne (trim (toString $n)) "") -}}true{{- end -}}
{{- end -}}

{{/* GITHUB_APP_INSTALLATION_ID: a positive integer, from a number or a string; 0 when it is neither. */}}
{{- define "coder.githubAppInstallationId" -}}
{{- $n := .Values.github.app.installationId -}}
{{- if kindIs "string" $n -}}{{- $n = trim $n -}}{{- end -}}
{{- if and (kindIs "string" $n) (not (regexMatch "^[0-9]+$" $n)) -}}0{{- else -}}{{- int64 $n -}}{{- end -}}
{{- end -}}

{{/*
GITHUB_APP_OWNERS: the accounts the App may act for when no installation is pinned, as the list github.app.owners
is (or a string of names separated by commas or spaces), joined with commas. Entries are trimmed and blanks dropped;
`*` is every account the App is installed on (the binary refuses it beside others). Empty when there are none.
*/}}
{{- define "coder.githubAppOwners" -}}
{{- $owners := .Values.github.app.owners -}}
{{- $names := list -}}
{{- if kindIs "string" $owners -}}
{{- range regexSplit "[,[:space:]]+" (trim $owners) -1 -}}
{{- if . -}}{{- $names = append $names . -}}{{- end -}}
{{- end -}}
{{- else -}}
{{- range $owners -}}
{{- $name := trim (toString .) -}}
{{- if $name -}}{{- $names = append $names $name -}}{{- end -}}
{{- end -}}
{{- end -}}
{{- join "," $names -}}
{{- end -}}

{{/* The URL clients use for the JSON-RPC endpoint (the agent card advertises it). */}}
{{- define "coder.publicUrl" -}}
{{- if .Values.config.publicUrl -}}
{{- .Values.config.publicUrl -}}
{{- else -}}
{{- printf "http://%s.%s.svc.cluster.local:%d/" (include "coder.fullname" .) .Release.Namespace (int .Values.service.port) -}}
{{- end -}}
{{- end -}}

{{/*
topology=split: the front is its own Deployment. Its pods carry a different
`app.kubernetes.io/name` (<name>-front) from the worker StatefulSet's, so the
StatefulSet's selector (name + instance, immutable) never matches a front pod,
and a helm upgrade between the two topologies keeps the StatefulSet as it is.
*/}}
{{- define "coder.frontName" -}}
{{- printf "%s-front" (include "coder.fullname" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "coder.frontSelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-front" (include "coder.name" .) | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: front
{{- end -}}

{{- define "coder.frontLabels" -}}
{{ include "coder.frontSelectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end -}}

{{/*
The workspace placement, trimmed and lower-cased as the binary parses it. Empty
means "not set": the chart sets no WORKSPACE_PLACEMENT and each pod has a volume
of its own, which is today's single-worker render.
*/}}
{{- define "coder.placement" -}}
{{- default "" .Values.workspace.placement | toString | trim | lower -}}
{{- end -}}

{{/* Whether the placement pins runs to a worker (affinity, isolated): renders "true" or nothing. */}}
{{- define "coder.pinsRuns" -}}
{{- if has (include "coder.placement" .) (list "affinity" "isolated") -}}true{{- end -}}
{{- end -}}

{{/* Whether /work is one ReadWriteMany volume for all workers (shared, affinity): "true" or nothing. */}}
{{- define "coder.sharedWork" -}}
{{- if has (include "coder.placement" .) (list "affinity" "shared") -}}true{{- end -}}
{{- end -}}

{{/* Name of the claim behind /work when it is shared: the existing claim, or the one the chart creates. */}}
{{- define "coder.workClaim" -}}
{{- default (printf "%s-work" (include "coder.fullname" .) | trunc 63 | trimSuffix "-") .Values.workspace.sharedVolume.existingClaim -}}
{{- end -}}

{{/*
The extra MCP servers (values `mcp.*`, off by default). websearch is on when its url is set, context7 when
mcp.context7.enabled is true (the string "false" is off). Each renders "true" or nothing. The binary merges
them over the agent's own mcp.json at startup (ADAM_EXTRA_MCP_FILE): the chart ships no copy of the agent's files.
*/}}
{{- define "coder.mcpWebsearch" -}}
{{- if trim (toString .Values.mcp.websearch.url) -}}true{{- end -}}
{{- end -}}

{{- define "coder.mcpContext7" -}}
{{- if eq (toString .Values.mcp.context7.enabled) "true" -}}true{{- end -}}
{{- end -}}

{{/*
Whether this pod gets the extra servers file: one is on, and the role runs workers (only a worker connects an MCP
server). "true" or nothing.
*/}}
{{- define "coder.extraMcp" -}}
{{- if and (or (include "coder.mcpWebsearch" .) (include "coder.mcpContext7" .)) (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/* Name of the ConfigMap that holds the extra servers file. */}}
{{- define "coder.extraMcpConfigMapName" -}}
{{- printf "%s-mcp" (include "coder.fullname" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{/* Where it is mounted, and ADAM_EXTRA_MCP_FILE. */}}
{{- define "coder.extraMcpDir" -}}/etc/adam/extra-mcp{{- end -}}
{{- define "coder.extraMcpFile" -}}/etc/adam/extra-mcp/mcp.json{{- end -}}

{{/*
Whether an extra server's URL is plain http to another machine, which the coder refuses unless the deployment sets
MCP_ALLOW_INSECURE (the same rule as crates/adam-mcp/src/url.rs: https, or http to localhost, *.localhost and loopback).
Takes the URL; renders "true" or nothing.
*/}}
{{- define "coder.plainHttpRemote" -}}
{{- $url := lower (trim (toString .)) -}}
{{- if and (hasPrefix "http://" $url) (not (regexMatch "^http://(localhost|[^/:?#]*\\.localhost|127\\.[0-9.]+|\\[::1\\])([:/?#]|$)" $url)) -}}true{{- end -}}
{{- end -}}

{{/* Whether a server of the extra file is at a plain http URL to another machine. "true" or nothing. */}}
{{- define "coder.mcpPlainHttp" -}}
{{- if or (and (include "coder.mcpWebsearch" .) (include "coder.plainHttpRemote" .Values.mcp.websearch.url)) (and (include "coder.mcpContext7" .) (include "coder.plainHttpRemote" .Values.mcp.context7.url)) -}}true{{- end -}}
{{- end -}}

{{/*
Whether config.extraEnv sets MCP_ALLOW_INSECURE to a true value (the binary reads true and 1, without case).
"true" or nothing.
*/}}
{{- define "coder.extraEnvInsecure" -}}
{{- if has (lower (toString (get .Values.config.extraEnv "MCP_ALLOW_INSECURE"))) (list "true" "1") -}}true{{- end -}}
{{- end -}}

{{/*
Whether the chart sets MCP_ALLOW_INSECURE on the workers: a server of the extra file is at a plain http URL to
another machine (Context7's included, whichever servers are on), mcp.websearch.allowInsecure is true, and
extraEnv does not set the variable already. Never automatic. "true" or nothing.
*/}}
{{- define "coder.mcpInsecure" -}}
{{- if and (include "coder.runsWorkers" .) (include "coder.mcpPlainHttp" .) (eq (toString .Values.mcp.websearch.allowInsecure) "true") (not (hasKey .Values.config.extraEnv "MCP_ALLOW_INSECURE")) -}}true{{- end -}}
{{- end -}}

{{/*
The extra servers file: `{"mcpServers": {...}}` with the servers that are on, in the shape of mcp.json. A server's
key is its id: the model sees its tools as `<id>__<tool>`. Credentials are `${VAR}` references, filled from the
environment when a worker starts, never values: SEARCH_MCP_TOKEN and CONTEXT7_API_KEY come from the ExternalSecret.
`optional` is written only when true (the binary's default is required).
*/}}
{{- define "coder.extraMcpJson" -}}
{{- $servers := dict -}}
{{- if include "coder.mcpWebsearch" . -}}
{{- $s := .Values.mcp.websearch -}}
{{- $server := dict "type" "http" "url" (trim $s.url) "headers" (dict $s.header (printf "%s${SEARCH_MCP_TOKEN}" (toString $s.valuePrefix))) -}}
{{- if $s.tools -}}{{- $_ := set $server "tools" $s.tools -}}{{- end -}}
{{- if $s.optional -}}{{- $_ := set $server "optional" true -}}{{- end -}}
{{- $_ := set $servers "websearch" $server -}}
{{- end -}}
{{- if include "coder.mcpContext7" . -}}
{{- $s := .Values.mcp.context7 -}}
{{- $server := dict "type" "http" "url" (trim $s.url) "headers" (dict $s.header (printf "%s${CONTEXT7_API_KEY}" (toString $s.valuePrefix))) -}}
{{- if $s.tools -}}{{- $_ := set $server "tools" $s.tools -}}{{- end -}}
{{- if $s.optional -}}{{- $_ := set $server "optional" true -}}{{- end -}}
{{- $_ := set $servers "context7" $server -}}
{{- end -}}
{{- toPrettyJson (dict "mcpServers" $servers) -}}
{{- end -}}

{{/*
The per-model profiles (values `config.modelProfiles`, ADR 0063 and ADR 0064): one JSON file of profiles and presets,
read at startup by the pods that run workers (MODEL_ALIASES_FILE). Unset (an empty map) renders nothing, so the goldens
are unchanged. JSON only for now: the binary refuses a file that does not parse.
*/}}
{{- define "coder.modelProfiles" -}}
{{- if and .Values.config.modelProfiles (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/* Name of the ConfigMap that holds the profiles file. */}}
{{- define "coder.modelProfilesConfigMapName" -}}
{{- printf "%s-model-profiles" (include "coder.fullname" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{/* Where it is mounted, and MODEL_ALIASES_FILE. */}}
{{- define "coder.modelProfilesFile" -}}/etc/adam/model-profiles.json{{- end -}}

{{/* The file: the value as pretty JSON. */}}
{{- define "coder.modelProfilesJson" -}}
{{- toPrettyJson .Values.config.modelProfiles -}}
{{- end -}}

{{/*
The sessions' limits (values config.sessions): every role reads them, so the control plane and the workers get the
same lines. Nothing for a value that is not set.
*/}}
{{- define "coder.sessionEnv" -}}
{{- range $key, $name := dict "maxOpen" "SESSION_MAX_OPEN" "maxWorking" "SESSION_MAX_WORKING" "maxRounds" "SESSION_MAX_ROUNDS" "idleDays" "SESSION_IDLE_DAYS" }}
{{- with include "coder.settingText" (get $.Values.config.sessions $key) }}
- name: {{ $name }}
  value: {{ . | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{/*
The coder's read-only references (values config.references): a JSON file of repositories, read at startup
(ADAM_REFERENCES_FILE). Workers only. Renders "true" or nothing.
*/}}
{{- define "coder.references" -}}
{{- if and .Values.config.references (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/*
The folder the coder's L1 self-improvement memory lives in (values config.siMemoryDir, SI_MEMORY_DIR; ADR 0081
decision 2). Workers only. Renders the path, or nothing when it is unset.
*/}}
{{- define "coder.siMemoryDir" -}}
{{- if and .Values.config.siMemoryDir (include "coder.runsWorkers" .) -}}{{ .Values.config.siMemoryDir }}{{- end -}}
{{- end -}}

{{/*
The Secret and key that hold MEMORY_URL, the deployment's L2 store (values config.memory.urlSecret). Workers only.
Renders "true" or nothing. The URL may carry a password, so it is never a value of the chart.
*/}}
{{- define "coder.memoryUrlSecret" -}}
{{- $m := default dict .Values.config.memory -}}
{{- $s := default dict $m.urlSecret -}}
{{- if and $s.name (include "coder.runsWorkers" .) -}}true{{- end -}}
{{- end -}}

{{/*
The promotion pass's settings (values config.memoryPromotion, MEMORY_PROMOTION*; adam ADR 0096). Workers only.
Renders the mode, or nothing when it is empty, so a chart that does not set it renders as it always did.
*/}}
{{- define "coder.memoryPromotionMode" -}}
{{- $p := default dict .Values.config.memoryPromotion -}}
{{- if and $p.mode (include "coder.runsWorkers" .) -}}{{ $p.mode }}{{- end -}}
{{- end -}}

{{/* The Secret and key that hold MEMORY_PROMOTION_TOKEN. Renders "true" or nothing; `a2a` only. */}}
{{- define "coder.memoryPromotionTokenSecret" -}}
{{- $p := default dict .Values.config.memoryPromotion -}}
{{- $s := default dict $p.tokenSecret -}}
{{- if and $s.name (eq (include "coder.memoryPromotionMode" .) "a2a") -}}true{{- end -}}
{{- end -}}

{{- define "coder.referencesConfigMapName" -}}{{ include "coder.fullname" . }}-references{{- end -}}

{{- define "coder.referencesFile" -}}/etc/adam/references.json{{- end -}}

{{- define "coder.referencesJson" -}}
{{- toPrettyJson (dict "references" .Values.config.references) -}}
{{- end -}}

{{/*
The OTel exporter's environment (ADR 0075): nothing when otel.endpoint is empty, and the two
variables otherwise. Off is the default and renders no line, so a release that never sets it sees no
change at all.
*/}}
{{- define "coder.otelEnv" -}}
{{- with .Values.otel.endpoint }}
- name: OTEL_EXPORTER_OTLP_ENDPOINT
  value: {{ . | quote }}
- name: OTEL_SERVICE_NAME
  value: {{ $.Values.otel.serviceName | default (include "coder.fullname" $) | quote }}
{{- end }}
{{- end }}
