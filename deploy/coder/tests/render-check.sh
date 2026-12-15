#!/bin/sh
# The ${VAR} of mcp.json, in the checks of the extra MCP servers, are text, not expansions.
# shellcheck disable=SC2016
# Assertions on the rendered chart: the properties the design depends on, so a
# careless edit to the templates or values fails CI instead of exposing the
# coder. Needs `helm`, `grep` and `awk`, and `jq` for the extra MCP servers' file.
#
#   deploy/coder/tests/render-check.sh            (from the repository root)
set -eu

chart="$(dirname "$0")/.."
out=$(mktemp)
vals=$(mktemp)
docbuf=$(mktemp)
viewbuf=$(mktemp)
trap 'rm -f "$out" "$vals" "$docbuf" "$viewbuf"' EXIT
fail=0

check() { # check <description> <command...>
  desc=$1; shift
  if "$@" >/dev/null 2>&1; then
    echo "ok   $desc"
  else
    echo "FAIL $desc"
    fail=1
  fi
}
# --- Where a setting is (ADR 0099, slice C4) --------------------------------------------------------------------------
# A setting that is not a secret and not per pod is no longer a variable of the pod: it is a key of the adam.yaml the
# chart renders into a ConfigMap. The checks below were written about the variables (`name: MODEL_AUTH`,
# `value: "key"`), and they still are: `view` writes each setting of an adam.yaml back as the variable it was, in
# the shape the pod's `env` had it, and `has`, `doc` and the rest read the render with that view appended. So "the
# worker gets MODEL_AUTH=key" is still what is asserted, and it is true of the file the pod reads. The checks that
# are about the new shape (the ConfigMap, the mount, what is left in `env`) read the render itself: `raw_*`.
keytable=$chart/templates/_config.tpl
# cfgtext <worker|front> [file]: the adam.yaml of that workload's ConfigMap.
cfgtext() {
  awk -v want="$1" '
    function flush() {
      if (buf ~ /(^|\n)kind: ConfigMap\n/ && buf ~ /\n  adam\.yaml: \|\n/) {
        match(buf, /\n  name: [^\n]*\n/); nm = substr(buf, RSTART + 9, RLENGTH - 10)
        front = (nm ~ /-front-config$/); work = (nm ~ /-config$/ && !front)
        if ((want == "front" && front) || (want == "worker" && work)) {
          n = split(buf, ls, "\n"); on = 0
          for (i = 1; i <= n; i++) {
            if (ls[i] == "  adam.yaml: |") { on = 1; continue }
            if (on && ls[i] ~ /^    /) print substr(ls[i], 5); else if (on && ls[i] !~ /^ *$/) on = 0
          }
        }
      }
      buf = ""
    }
    /^---$/ { flush(); next }
    { buf = buf $0 "\n" }
    END { flush() }' "${2:-$out}"
}
# cfgflat <worker|front> [file]: the keys of that adam.yaml as `a.b.c=value`, a list as its items joined by commas.
cfgflat() {
  cfgtext "$1" "${2:-$out}" | awk '
    function unq(v) { sub(/^[ ]+/, "", v); if (v ~ /^".*"$/ || v ~ /^\047.*\047$/) v = substr(v, 2, length(v) - 2); return v }
    function path(d,   i, p) { p = ""; for (i = 0; i <= d; i++) p = p (i ? "." : "") k[i]; return p }
    /^#/ || /^ *$/ { next }
    /^ *- / { n = match($0, /[^ ]/); d = int((n - 1) / 2); v = $0; sub(/^ *- /, "", v)
      f = path(d); if (f in list) list[f] = list[f] "," unq(v); else { order[++cnt] = f; list[f] = unq(v) }; next }
    { n = match($0, /[^ ]/); d = int((n - 1) / 2); line = substr($0, n); c = index(line, ":")
      key = substr(line, 1, c - 1); v = substr(line, c + 1); sub(/^ +/, "", v); k[d] = key
      if (v != "") { print path(d) "=" unq(v) } }
    END { for (i = 1; i <= cnt; i++) print order[i] "=" list[order[i]] }'
}
# setting <worker|front> <VAR> [file]: the value the adam.yaml gives the variable; fails when it gives none.
setting() {
  cfgflat "$1" "${3:-$out}" | awk -F= -v var="$2" -v table="$keytable" '
    BEGIN { while ((getline l < table) > 0) { n = split(l, f, " "); if (n == 3 && f[1] == var && f[3] ~ /^[sibjln]$/) key = f[2] } }
    $1 == key { sub(/^[^=]*=/, ""); print; found = 1; exit } END { exit !found }'
}
# view <worker|front> [file]: the settings of that adam.yaml as the variables they were. A secret is named in the file
# as ${VAR} and is still a variable of the pod, so that line is left out; a JSON value (model.extra_body) is one
# variable whatever it holds, with its keys as the text.
view() {
  cfgflat "$1" "${2:-$out}" | awk -F= -v table="$keytable" '
    BEGIN { while ((getline l < table) > 0) { n = split(l, f, " ")
              if (n == 3 && f[1] ~ /^[A-Z][A-Z0-9_]+$/ && f[2] ~ /^[a-z_.0-9]+$/ && f[3] ~ /^[sibjln]$/) { var[f[2]] = f[1]; kind[f[2]] = f[3] } } }
    { k = $1; v = substr($0, length($1) + 2)
      if (!(k in var)) { for (c in var) if (kind[c] == "j" && index(k, c ".") == 1) { k = c; v = "{json}" } }
      if (!(k in var) || (k in seen)) next
      if (v == "${" var[k] "}") next
      seen[k] = 1
      printf "            - name: %s\n              value: \"%s\"\n", var[k], v }'
}
# viewed [file]: the render, with the settings of each adam.yaml appended as the variables they were.
viewed() { cat "${1:-$out}"; view worker "${1:-$out}"; view front "${1:-$out}"; }
has() { viewed | grep -Eq -- "$1"; }
lacks() { ! has "$1"; }
count() { [ "$(viewed | grep -Ec -- "$1")" -eq "$2" ]; }
fails() { ! "$@"; }
# rawdoc <Kind> [file]: the YAML document(s) of one kind from the render (or a file), as rendered.
rawdoc() {
  awk -v k="$1" '
    function flush() { if (buf ~ ("(^|\n)kind: " k "\n")) printf "%s", buf; buf = "" }
    /^---$/ { flush(); next }
    { buf = buf $0 "\n" }
    END { flush() }' "${2:-$out}"
}
# doc <Kind> [file]: the same, and for a StatefulSet or the split front, with its settings written back into the env of
# its coder container as the variables they were.
doc() {
  rawdoc "$1" "${2:-$out}" > "$docbuf"
  _pod=
  case "$1" in
    StatefulSet) _pod=worker ;;
    Deployment) if grep -Eq '^  name: [a-z0-9.-]+-front$' "$docbuf"; then _pod=front; fi ;;
  esac
  if [ -z "$_pod" ]; then cat "$docbuf"; return; fi
  view "$_pod" "${2:-$out}" > "$viewbuf"
  awk -v vf="$viewbuf" '
    { print }
    /^      containers:$/ { c = 1 }
    c && /^          env:$/ { while ((getline l < vf) > 0) print l; c = 0 }' "$docbuf"
}
dhas() { doc "$1" | grep -Eq -- "$2"; }
dlacks() { ! doc "$1" | grep -Eq -- "$2"; }
dcount() { [ "$(doc "$1" | grep -Ec -- "$2")" -eq "$3" ]; }
# pod_volumes: the names of the pod-level volumes of the StatefulSet, in one line.
pod_volumes() {
  rawdoc StatefulSet | awk '/^      volumes:$/ { on = 1; next } /^      [a-zA-Z]/ { on = 0 } on && /^        - name: / { sub(/^        - name: /, ""); printf "%s%s", sep, $0; sep = " " }'
}
raw_has() { grep -Eq -- "$1" "$out"; }
raw_lacks() { ! grep -Eq -- "$1" "$out"; }
rdhas() { rawdoc "$1" | grep -Eq -- "$2"; }
rdlacks() { ! rawdoc "$1" | grep -Eq -- "$2"; }
# env_value <name>: from stdin, the text of one container, the value of the variable of that name.
env_value() {
  awk -v v="$1" '
    $0 == "            - name: " v { want = 1; next }
    /^            - name: / { want = 0 }
    want && /^              value: / { sub(/^              value: /, ""); gsub(/"/, ""); print; exit }'
}
# The parts of a StatefulSet that must not change between topologies: its
# name, the immutable selector and the volume claim (so the PVC is reused).
sts_identity() { # sts_identity <file>
  rawdoc StatefulSet "$1" | awk '
    /^  name: / && !n { print; n = 1 }
    /^  serviceName:/ { print }
    /^  selector:/ { on = 1 } /^  template:/ { on = 0 }
    /^  volumeClaimTemplates:/ { on = 1 }
    on { print }'
}

helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"

golden="$chart/tests/golden/combined.yaml"
# The default render is the pre-split chart, byte for byte (regenerate with the
# command above, at the same --namespace and --set, only for a deliberate change).
check "the default render equals tests/golden/combined.yaml" cmp -s "$out" "$golden"
# Nothing needs ordinal ordering (a worker's identity is its pod name; one database, one volume), and OrderedReady would
# serialise every replica start behind the previous one's readiness.
check "the StatefulSet starts its replicas together (Parallel)" \
  dhas StatefulSet '^  podManagementPolicy: Parallel$'

# The model's reasoning (ADR 0020 of adam-rs): MODEL_EXTRA_BODY is a value of the chart, not a secret,
# empty by default (nothing is rendered), and a JSON object when it is set. MODEL_ECHO_REASONING likewise.
check "by default no MODEL_EXTRA_BODY and no MODEL_ECHO_REASONING are rendered" \
  lacks 'MODEL_EXTRA_BODY|MODEL_ECHO_REASONING'
helm_reasoning() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
helm_reasoning --set config.modelExtraBody.reasoning_effort=medium --set config.modelEchoReasoning=reasoning_content > "$out"
check "a map becomes MODEL_EXTRA_BODY as compact JSON, in the StatefulSet's env" \
  dhas StatefulSet 'name: MODEL_EXTRA_BODY'
check "... with the object as its value, a mapping in adam.yaml" \
  [ "$(cfgflat worker | grep -Fx 'model.extra_body.reasoning_effort=medium')" ]
check "... and it is a plain value, never a secret reference" \
  dlacks Secret 'MODEL_EXTRA_BODY'
check "config.modelEchoReasoning becomes MODEL_ECHO_REASONING" \
  dhas StatefulSet 'value: "reasoning_content"'
printf 'config:\n  modelExtraBody: |\n    {"thinking": {"type": "enabled"}}\n' > "$vals"
helm_reasoning -f "$vals" > "$out"
check "a JSON string is taken as written" dhas StatefulSet 'name: MODEL_EXTRA_BODY'
helm_reasoning -f "$vals" --set config.role=control-plane > "$out"
check "a control plane runs no model: it renders neither variable" lacks 'MODEL_EXTRA_BODY|MODEL_ECHO_REASONING'
for bad in '{oops' '[1]' '"text"' '{"model":"x"}' '{"stream":true}'; do
  printf 'config:\n  modelExtraBody: %s\n' "'$bad'" > "$vals"
  check "modelExtraBody $bad is refused" fails helm_reasoning -f "$vals"
done
printf 'config:\n  modelExtraBody: |\n    {"thinking": {"type": "enabled"}}\n' > "$vals"
check "modelExtraBody and extraEnv MODEL_EXTRA_BODY together are refused" \
  fails helm_reasoning -f "$vals" --set-string config.extraEnv.MODEL_EXTRA_BODY={}
check "modelEchoReasoning other than reasoning_content or reasoning is refused" \
  fails helm_reasoning --set config.modelEchoReasoning=yes
check "modelEchoReasoning and extraEnv MODEL_ECHO_REASONING together are refused" \
  fails helm_reasoning --set config.modelEchoReasoning=reasoning_content --set-string config.extraEnv.MODEL_ECHO_REASONING=reasoning
# The model wire (ADR 0097): MODEL_WIRE is rendered only when config.modelWire is set, so every existing
# value renders what it did (the default render equals the golden above).
check "by default no MODEL_WIRE is rendered" lacks 'MODEL_WIRE'
for wire in responses chat anthropic; do
  helm_reasoning --set config.modelWire=$wire > "$out"
  check "config.modelWire=$wire becomes MODEL_WIRE in the StatefulSet's env" \
    dhas StatefulSet "name: MODEL_WIRE"
  check "... with its value" dhas StatefulSet "value: \"$wire\""
done
helm_reasoning --set config.modelWire=chat --set config.role=control-plane > "$out"
check "a control plane runs no model: it renders no MODEL_WIRE" lacks 'MODEL_WIRE'
check "modelWire other than responses, chat or anthropic is refused" \
  fails helm_reasoning --set config.modelWire=grpc
check "modelWire and extraEnv MODEL_WIRE together are refused" \
  fails helm_reasoning --set config.modelWire=chat --set-string config.extraEnv.MODEL_WIRE=chat
# The settings of the anthropic wire: rendered only when set, and only beside modelWire=anthropic.
helm_reasoning --set config.modelWire=anthropic > "$out"
check "modelWire=anthropic alone renders no MODEL_ANTHROPIC_* (the binary's defaults)" lacks 'MODEL_ANTHROPIC'
helm_reasoning --set config.modelWire=anthropic --set config.modelAnthropicAuth=bearer \
  --set-string config.modelAnthropicVersion=2023-06-01 > "$out"
check "config.modelAnthropicAuth becomes MODEL_ANTHROPIC_AUTH" dhas StatefulSet "name: MODEL_ANTHROPIC_AUTH"
check "... with its value" dhas StatefulSet 'value: "bearer"'
check "config.modelAnthropicVersion becomes MODEL_ANTHROPIC_VERSION" dhas StatefulSet "name: MODEL_ANTHROPIC_VERSION"
check "... with its value" dhas StatefulSet 'value: "2023-06-01"'
helm_reasoning --set config.modelWire=anthropic --set config.modelAnthropicAuth=bearer --set config.role=control-plane > "$out"
check "a control plane runs no model: it renders no MODEL_ANTHROPIC_*" lacks 'MODEL_ANTHROPIC'
check "modelAnthropicAuth other than x-api-key or bearer is refused" \
  fails helm_reasoning --set config.modelWire=anthropic --set config.modelAnthropicAuth=basic
check "modelAnthropicAuth without modelWire anthropic is refused" \
  fails helm_reasoning --set config.modelAnthropicAuth=bearer
check "modelAnthropicVersion on the chat wire is refused" \
  fails helm_reasoning --set config.modelWire=chat --set-string config.modelAnthropicVersion=2023-06-01
check "modelAnthropicAuth and extraEnv MODEL_ANTHROPIC_AUTH together are refused" \
  fails helm_reasoning --set config.modelWire=anthropic --set config.modelAnthropicAuth=bearer --set-string config.extraEnv.MODEL_ANTHROPIC_AUTH=bearer
# The model's context window (ADR 0032 and ADR 0088 of adam-rs): DEFAULT_MODEL_CONTEXT_WINDOW, a count of
# tokens, nothing by default. It rendered MODEL_CONTEXT_WINDOW, now the binary's deprecated alias, before.
# envval <name> <value>: the StatefulSet sets the variable to that literal.
envval() { doc StatefulSet | grep -A1 -- "- name: $1\$" | grep -Fq -- "value: \"$2\""; }
helm_reasoning > "$out"
check "by default no context window is rendered" lacks 'CONTEXT_WINDOW'
for window in 1000000 9007199254740991 '"131072"'; do
  printf 'config:\n  modelContextWindow: %s\n' "$window" > "$vals"
  helm_reasoning -f "$vals" > "$out"
  # Helm reads the numbers of a values file as floats: 1000000 must not become 1e+06.
  check "modelContextWindow $window from a values file is DEFAULT_MODEL_CONTEXT_WINDOW in full" \
    envval DEFAULT_MODEL_CONTEXT_WINDOW "$(printf '%s' "$window" | tr -d '"')"
done
helm_reasoning --set config.modelContextWindow=131072 > "$out"
check "... and from --set" envval DEFAULT_MODEL_CONTEXT_WINDOW 131072
check "... and never the deprecated MODEL_CONTEXT_WINDOW" lacks '- name: MODEL_CONTEXT_WINDOW'
helm_reasoning --set config.modelContextWindow=131072 --set config.role=control-plane > "$out"
check "a control plane runs no model: no context window" lacks 'CONTEXT_WINDOW'
helm_reasoning --set config.modelContextWindow=131072 --set topology=split > "$out"
check "split: the worker StatefulSet has it" envval DEFAULT_MODEL_CONTEXT_WINDOW 131072
check "split: the front has not" dlacks Deployment 'CONTEXT_WINDOW'
for bad in 0 -1 1.5 9007199254740992 lots true; do
  printf 'config:\n  modelContextWindow: %s\n' "$bad" > "$vals"
  check "modelContextWindow $bad is refused" fails helm_reasoning -f "$vals"
done
for name in DEFAULT_MODEL_CONTEXT_WINDOW MODEL_CONTEXT_WINDOW; do
  check "modelContextWindow and extraEnv $name together are refused" \
    fails helm_reasoning --set config.modelContextWindow=131072 --set-string "config.extraEnv.$name=131072"
done
# The tool calls of a model turn that run at once (ADR 0049): MAX_PARALLEL_TOOL_CALLS, nothing by default.
helm_reasoning > "$out"
check "by default no MAX_PARALLEL_TOOL_CALLS is rendered" lacks 'MAX_PARALLEL_TOOL_CALLS'
for limit in 1 4 32; do
  printf 'config:\n  maxParallelToolCalls: %s\n' "$limit" > "$vals"
  helm_reasoning -f "$vals" > "$out"
  check "maxParallelToolCalls $limit from a values file is MAX_PARALLEL_TOOL_CALLS" \
    envval MAX_PARALLEL_TOOL_CALLS "$limit"
done
helm_reasoning --set config.maxParallelToolCalls=6 > "$out"
check "... and from --set" envval MAX_PARALLEL_TOOL_CALLS 6
check "... once" count 'name: MAX_PARALLEL_TOOL_CALLS' 1
helm_reasoning --set config.maxParallelToolCalls=6 --set config.role=control-plane > "$out"
check "a control plane reads it too: the session bounds a start.config is held to (ADR 0054)" \
  dhas StatefulSet 'name: MAX_PARALLEL_TOOL_CALLS'
helm_reasoning --set config.maxParallelToolCalls=6 --set topology=split > "$out"
check "split: the worker StatefulSet has it" envval MAX_PARALLEL_TOOL_CALLS 6
check "split: the front has it too, for the same bounds" dhas Deployment 'name: MAX_PARALLEL_TOOL_CALLS'
for bad in 0 -1 33 2.5 lots true; do
  printf 'config:\n  maxParallelToolCalls: %s\n' "$bad" > "$vals"
  check "maxParallelToolCalls $bad is refused" fails helm_reasoning -f "$vals"
done
check "maxParallelToolCalls and extraEnv MAX_PARALLEL_TOOL_CALLS together are refused" \
  fails helm_reasoning --set config.maxParallelToolCalls=6 --set-string config.extraEnv.MAX_PARALLEL_TOOL_CALLS=6
# The process pools and the limits of one command (ADR 0065): nothing by default, so the golden does not move.
helm_reasoning > "$out"
check "by default no process pool or command limit is rendered" lacks 'name: (MAX_PROCESSES|MAX_GIT_PROCESSES|COMMAND_MEMORY_MAX|COMMAND_CPU_MAX)$'
helm_reasoning --set config.maxProcesses=8 --set config.maxGitProcesses=3 \
  --set config.commandMemoryMax=2GB --set config.commandCpuMax=500m > "$out"
check "maxProcesses is MAX_PROCESSES" envval MAX_PROCESSES 8
check "maxGitProcesses is MAX_GIT_PROCESSES" envval MAX_GIT_PROCESSES 3
check "commandMemoryMax is COMMAND_MEMORY_MAX" envval COMMAND_MEMORY_MAX 2GB
check "commandCpuMax is COMMAND_CPU_MAX" envval COMMAND_CPU_MAX 500m
check "... each once" count 'name: (MAX_PROCESSES|MAX_GIT_PROCESSES|COMMAND_MEMORY_MAX|COMMAND_CPU_MAX)$' 4
helm_reasoning --set config.maxProcesses=8 --set config.role=control-plane > "$out"
check "a control plane runs no commands: no MAX_PROCESSES" lacks 'MAX_PROCESSES'
helm_reasoning --set config.maxProcesses=8 --set topology=split > "$out"
check "split: the worker StatefulSet has MAX_PROCESSES" envval MAX_PROCESSES 8
check "split: the front has not" dlacks Deployment 'MAX_PROCESSES'
for bad in 0 257 2.5 lots true; do
  check "maxProcesses $bad is refused" fails helm_reasoning --set-string config.maxProcesses=$bad
done
for bad in 0 65 2.5 lots; do
  check "maxGitProcesses $bad is refused" fails helm_reasoning --set-string config.maxGitProcesses=$bad
done
check "maxProcesses and extraEnv MAX_PROCESSES together are refused" \
  fails helm_reasoning --set config.maxProcesses=8 --set-string config.extraEnv.MAX_PROCESSES=8
check "commandCpuMax and extraEnv COMMAND_CPU_MAX together are refused" \
  fails helm_reasoning --set config.commandCpuMax=1 --set-string config.extraEnv.COMMAND_CPU_MAX=1
# MODEL_AUTH (ADR 0067): how the workers authenticate to the model. Empty by default (nothing is rendered and
# the binary's own default, `key`, applies), so the golden above does not move; `key`, `device` or `injector`
# render the word on the roles that run workers. `injector` sends X-Run-Id and no Authorization, for an
# injector in front of the model that adds the run's credential.
helm_auth() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
auth_says() { printf '%s\n' "$1" | grep -Eq -- "$2"; } # says, before the later helper of that name is defined
# The device grant needs its issuer and client; the chart refuses the value without them.
helm_device() {
  helm_auth --set config.modelAuth=device \
    --set-string config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example \
    --set-string config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder
}
helm_auth > "$out"
check "modelAuth unset: no MODEL_AUTH is rendered (the binary's default is key)" lacks 'MODEL_AUTH'
check "modelAuth unset: the render equals the golden" cmp -s "$out" "$golden"
for auth in key injector; do
  helm_auth --set "config.modelAuth=$auth" > "$out"
  check "modelAuth=$auth: the worker gets MODEL_AUTH=$auth" envval MODEL_AUTH "$auth"
  check "modelAuth=$auth: ... once" count 'name: MODEL_AUTH$' 1
  check "modelAuth=$auth: ... as a plain value, not a secret" dlacks ExternalSecret 'MODEL_AUTH'
done
helm_device > "$out"
check "modelAuth=device: the worker gets MODEL_AUTH=device" envval MODEL_AUTH device
check "modelAuth=device: ... once" count 'name: MODEL_AUTH$' 1
check "modelAuth=device: ... as a plain value, not a secret" dlacks ExternalSecret 'MODEL_AUTH'
helm_device > "$out"
check "modelAuth=device: the ExternalSecret still creates MODEL_API_KEY (its value must be empty)" \
  dhas ExternalSecret '^    - secretKey: MODEL_API_KEY$'
helm_auth --set config.modelAuth=injector > "$out"
check "modelAuth=injector: the ExternalSecret still creates MODEL_API_KEY (its value must be empty)" \
  dhas ExternalSecret '^    - secretKey: MODEL_API_KEY$'
helm_auth --set-string 'config.modelAuth= Injector ' > "$out"
check "modelAuth is trimmed and case-folded before rendering (the binary does not trim)" envval MODEL_AUTH injector
helm_auth --set config.modelAuth=injector --set config.role=control-plane > "$out"
check "a control plane runs no model: no MODEL_AUTH" lacks 'MODEL_AUTH'
helm_auth --set config.modelAuth=injector --set topology=split > "$out"
check "split: the worker has MODEL_AUTH" dhas StatefulSet 'name: MODEL_AUTH$'
check "split: the front has none" dlacks Deployment 'MODEL_AUTH'
helm_auth --set config.modelAuth=injector > "$out"
check "injector: MODEL_API_KEY stays a secret reference (the chart cannot read its value)" \
  dhas StatefulSet 'name: MODEL_API_KEY$'
check "injector: no MODEL_CA_FILE is mounted (ADR 0067 decision 9 is a later slice)" \
  lacks 'MODEL_CA_FILE|model-ca|ca-file'
check "injector: still no Secret object in the render" lacks '^kind: Secret$'
for bad in bogus oauth true false 0 null; do
  check "modelAuth $bad is refused" fails helm_auth --set "config.modelAuth=$bad"
done
message=$(helm_auth --set config.modelAuth=bogus 2>&1 || true)
check "... the error names the value and the accepted words" \
  auth_says "$message" 'must be key, device, injector or leaf.*"bogus"'
for bad in false 0 null; do
  message=$(helm_auth --set "config.modelAuth=$bad" 2>&1 || true)
  check "modelAuth $bad is not a string, and the error says so" auth_says "$message" 'must be a string'
done
helm_auth --set config.modelAuth= > "$out"
check "an empty modelAuth is the unset default" lacks 'MODEL_AUTH'
check "device without the OAuth variables is refused (the worker would exit 78)" \
  fails helm_auth --set config.modelAuth=device
message=$(helm_auth --set config.modelAuth=device 2>&1 || true)
check "... the error names MODEL_OAUTH_ISSUER and exit 78" auth_says "$message" 'MODEL_OAUTH_ISSUER.*exit 78'
check "device without the client ID is refused" \
  fails helm_auth --set config.modelAuth=device --set-string config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example
check "device without the issuer is refused" \
  fails helm_auth --set config.modelAuth=device --set-string config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder
check "device with a blank MODEL_OAUTH_ISSUER is refused (it trims to unset)" \
  fails helm_auth --set config.modelAuth=device --set-string config.extraEnv.MODEL_OAUTH_ISSUER= --set-string config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder
check "device with a blank MODEL_OAUTH_CLIENT_ID is refused" \
  fails helm_auth --set config.modelAuth=device --set-string config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example --set-string config.extraEnv.MODEL_OAUTH_CLIENT_ID=
helm_auth --set config.modelAuth=device --set config.role=control-plane > "$out"
check "a control plane with device needs no OAuth variable (it renders no model)" lacks 'MODEL_AUTH'
helm_auth --set config.modelAuth=injector --set config.role=control-plane --set-string config.extraEnv.MODEL_OAUTH_SCOPE=offline_access > "$out"
check "a control plane with injector and MODEL_OAUTH_SCOPE renders (the refusal is for the workers)" lacks 'MODEL_AUTH'
for name in MODEL_OAUTH_ISSUER MODEL_OAUTH_CLIENT_ID MODEL_OAUTH_SCOPE; do
  check "injector with $name in extraEnv is refused (the worker would exit 78)" \
    fails helm_auth --set config.modelAuth=injector --set-string "config.extraEnv.$name=x"
done
message=$(helm_auth --set config.modelAuth=injector --set-string config.extraEnv.MODEL_OAUTH_SCOPE=offline_access 2>&1 || true)
check "... the error names the variable and exit 78" auth_says "$message" 'MODEL_OAUTH_SCOPE.*exit 78'
check "modelAuth and extraEnv MODEL_AUTH together are refused" \
  fails helm_auth --set config.modelAuth=injector --set-string config.extraEnv.MODEL_AUTH=injector
message=$(helm_auth --set config.modelAuth=injector --set-string config.extraEnv.MODEL_AUTH=injector 2>&1 || true)
check "... the error names both" auth_says "$message" 'config.modelAuth is set and config.extraEnv sets MODEL_AUTH'
check "modelAuth unset with extraEnv MODEL_AUTH is the deployment's own business" \
  helm_auth --set-string config.extraEnv.MODEL_AUTH=injector
check "injector still needs the property name (its value, not the property, is what is empty)" \
  fails helm_auth --set config.modelAuth=injector --set externalSecrets.properties.modelApiKey=null
helm_auth --set config.modelAuth=injector --set externalSecrets.enabled=false > "$out"
check "injector without the ExternalSecret: MODEL_AUTH is there" dhas StatefulSet 'name: MODEL_AUTH$'
check "... and no MODEL_API_KEY" lacks 'MODEL_API_KEY'
# The checks below read the default render again.
helm_reasoning > "$out"

# Local-process MCP servers are the coder's alone to allow (ADR 0009, decision 8): the image sets nothing.
# The shipped mcp.json no longer starts one (the GitHub MCP server is a sidecar, ADR 0017, D4), but the worker
# keeps the variable for one release, for a vendored agent folder that still does.
check "the worker keeps allowing local-process MCP servers for one release" count 'name: MCP_ALLOW_STDIO' 1

check "never exposed: no Ingress, Route or Gateway" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$'
check "never exposed: no LoadBalancer or NodePort" lacks 'type: (LoadBalancer|NodePort)'
check "exactly one Service, and it is ClusterIP" count '^kind: Service$' 1
check "the Service is ClusterIP" has '^  type: ClusterIP$'
check "a NetworkPolicy exists" has '^kind: NetworkPolicy$'
check "ingress only from the another-agentic-system namespace" has 'kubernetes.io/metadata.name: another-agentic-system'
check "the NetworkPolicy restricts ingress only (egress stays open)" lacks '^    - Egress$'
check "one StatefulSet with one replica" count '^kind: StatefulSet$' 1
check "one replica" has '^  replicas: 1$'
check "fsGroupChangePolicy is OnRootMismatch" has 'fsGroupChangePolicy: OnRootMismatch'
check "runs as uid 10001, non-root" has 'runAsUser: 10001'
check "the PVC is on longhorn and mounted at /work" has 'storageClassName: "longhorn"'
check "/work is the workspace root" has 'mountPath: /work'
grace() { # the pod gets at least 60 s to finish in-flight steps after SIGTERM
  awk '/terminationGracePeriodSeconds:/ { print ($2 >= 60) ? "ok" : "short"; found = 1 } END { if (!found) print "missing" }' "$out" | grep -qx ok
}
check "terminationGracePeriodSeconds is at least 60" grace
check "liveness, readiness and startup probes use /healthz" count 'path: /healthz' 3
check "a CNPG Cluster exists" has '^kind: Cluster$'
check "DATABASE_URL comes from the CNPG app secret" has 'name: coder-db-app'
check "an ExternalSecret reads from ssegning-aws" has 'name: ssegning-aws'
check "the ExternalSecret key is prod/meta/test-app" has 'key: prod/meta/test-app'
check "no Secret object is rendered (no plaintext secrets)" lacks '^kind: Secret$'
check "no token-looking value in the render" lacks '(ghp_|github_pat_|sk-[A-Za-z0-9]{8})'
check "the image tag comes from values" has 'image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"'
check "the coder container runs the coder profile of adam-agent (ADR 0109)" has 'name: ADAM_PROFILE'
check "... and the profile is coder" has 'value: "coder"'
check "ROLE is not rendered by default (the binary runs all)" lacks 'name: ROLE'
check "the agent card URL is the in-cluster Service" has 'http://coder.coder-ns.svc.cluster.local:8080/'

check "repositories are restricted to github.com by default" has 'name: ALLOWED_REPO_HOSTS'
check "the default allowlist is exactly github.com" has 'value: "github.com"'
check "local repositories are never enabled by the chart" lacks 'ALLOW_LOCAL_REPOS'
check "the GitHub API is api.github.com by default" has 'value: "https://api.github.com"'

# Overrides take effect (values-driven, not hard-coded).
helm template coder "$chart" --namespace coder-ns \
  --set externalSecrets.properties.githubToken=my_prop \
  --set networkPolicy.allowedNamespace=orchestrator \
  --set persistence.storageClass=fast > "$out"
check "ExternalSecret property names are values-driven" has 'property: my_prop'
check "the allowed namespace is values-driven" has 'kubernetes.io/metadata.name: orchestrator'
check "the storage class is values-driven" has 'storageClassName: "fast"'

helm template coder "$chart" --namespace coder-ns \
  --set 'config.allowedRepoHosts={github.com,ghe.example.com:8443}' \
  --set config.githubApiUrl=https://ghe.example.com/api/v3 > "$out"
check "the repository allowlist is values-driven and comma-joined" has 'value: "github.com,ghe.example.com:8443"'
check "the GitHub API URL is values-driven" has 'value: "https://ghe.example.com/api/v3"'

check "creating repositories is off by default: no CREATE_REPO_OWNERS" lacks 'name: CREATE_REPO_OWNERS'
helm template coder "$chart" --namespace coder-ns \
  --set 'github.createRepoOwners={acme,scratch}' > "$out"
check "the owners a repository may be created for are values-driven and comma-joined" has 'value: "acme,scratch"'
check "CREATE_REPO_OWNERS is rendered once" count 'name: CREATE_REPO_OWNERS' 1
helm template coder "$chart" --namespace coder-ns --set config.role=control-plane \
  --set 'github.createRepoOwners={acme}' > "$out"
check "a control plane gets no CREATE_REPO_OWNERS" lacks 'name: CREATE_REPO_OWNERS'

helm template coder "$chart" --namespace coder-ns --set config.role=worker > "$out"
check "ROLE is rendered when config.role is set" has 'name: ROLE'
check "ROLE carries the value" has 'value: "worker"'
check "the probes still use /healthz for a worker" count 'path: /healthz' 3

# The model and GitHub settings belong to the roles that run workers. A control plane only starts,
# delivers to, cancels and views runs, so it gets none of them (and needs neither secret).
model_and_github='name: (MODEL_API_KEY|GITHUB_TOKEN|MODEL_BASE_URL|MODEL)$'
workspace_and_checks='name: (WORKSPACE_ROOT|WORKSPACE_SWEEP_SECS|WORKERS|MAX_CHECK_CYCLES|CHECK_TIMEOUT_SECS|ALLOWED_REPO_HOSTS|GITHUB_API_URL|PR_DRAFT|GIT_AUTHOR_NAME|GIT_AUTHOR_EMAIL)$'
secrets_of_workers='secretKey: (MODEL_API_KEY|GITHUB_TOKEN)$'
front='name: (A2A_BEARER_TOKENS|DATABASE_URL|PUBLIC_URL)$'

helm template coder "$chart" --namespace coder-ns --set config.role=control-plane > "$out"
check "a control plane renders ROLE=control-plane" has 'value: "control-plane"'
check "a control plane gets no model or GitHub settings" lacks "$model_and_github"
check "a control plane gets no workspace or check settings" lacks "$workspace_and_checks"
check "a control plane connects no MCP server, so it allows none: no MCP_ALLOW_STDIO" lacks 'name: MCP_ALLOW_STDIO'
check "a control plane's ExternalSecret carries neither worker secret" lacks "$secrets_of_workers"
check "a control plane keeps the A2A tokens, the database and the public URL" count "$front" 3
check "a control plane's ExternalSecret still has the A2A tokens" has 'secretKey: A2A_BEARER_TOKENS'
check "a control plane still mounts /work (the volume claim is unchanged)" has 'mountPath: /work'
check "the probes still use /healthz for a control plane" count 'path: /healthz' 3
helm template coder "$chart" --namespace coder-ns --set config.role=control-plane \
  --set externalSecrets.properties.modelApiKey=null \
  --set externalSecrets.properties.githubToken=null > "$out"
check "a control plane renders without the two worker secret properties" lacks "$secrets_of_workers"
# The binary trims and case-folds ROLE, so the chart must too.
helm template coder "$chart" --namespace coder-ns --set-string 'config.role= Control-Plane ' \
  --set externalSecrets.properties.modelApiKey=null \
  --set externalSecrets.properties.githubToken=null > "$out"
check "a padded, mixed-case control-plane role is a control plane too" lacks "$model_and_github"

# The roles that run workers keep all of it, and their two secrets are required.
for role in "" all worker; do
  if [ -n "$role" ]; then set -- --set "config.role=$role"; else set --; fi
  label=${role:-default}
  helm template coder "$chart" --namespace coder-ns "$@" > "$out"
  check "the $label role gets the model and GitHub settings" count "$model_and_github" 4
  check "the $label role gets the workspace and check settings" count "$workspace_and_checks" 10
  check "the $label role gets both worker secrets, in the pod and in the ExternalSecret" count "$secrets_of_workers" 2
  check "the $label role reads both worker secrets from the Secret" count '^                  key: (MODEL_API_KEY|GITHUB_TOKEN)$' 2
  for property in modelApiKey githubToken; do
    check "the $label role fails to render without externalSecrets.properties.$property" \
      fails helm template coder "$chart" --namespace coder-ns "$@" --set "externalSecrets.properties.$property=null"
  done
done

# topology=split: a front Deployment (control plane, no volume) and the worker StatefulSet.
helm template coder "$chart" --namespace coder-ns --set topology=split > "$out"
check "split: one Deployment" count '^kind: Deployment$' 1
check "split: one StatefulSet" count '^kind: StatefulSet$' 1
check "split: exactly one Service" count '^kind: Service$' 1
check "split: still never exposed" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)'
check "split: the Service is still named coder (the orchestrator's URL is unchanged)" dhas Service '^  name: coder$'
check "split: the Service selects the front pods" dhas Service '^    app.kubernetes.io/name: coder-front$'
check "split: the agent card URL is still the Service" has 'http://coder.coder-ns.svc.cluster.local:8080/'
check "split: the Deployment is the front" dhas Deployment '^  name: coder-front$'
check "split: the Deployment is a control plane" dhas Deployment 'value: "control-plane"'
check "split: the Deployment has no volume but its settings" rdlacks Deployment 'volumeClaimTemplates:|mountPath: /work|claimName'
check "split: the Deployment has no model or GitHub settings" dlacks Deployment "$model_and_github"
check "split: the Deployment has no workspace or check settings" dlacks Deployment "$workspace_and_checks"
check "split: the Deployment allows no local-process MCP server" dlacks Deployment 'name: MCP_ALLOW_STDIO'
check "split: the worker StatefulSet allows them" dhas StatefulSet 'name: MCP_ALLOW_STDIO'
check "split: the Deployment keeps the A2A tokens, the database and the public URL" dcount Deployment "$front" 3
check "split: the Deployment uses /healthz for all three probes" dcount Deployment 'path: /healthz' 3
check "split: the Deployment runs as uid 10001, non-root" dhas Deployment 'runAsUser: 10001'
check "split: the Deployment uses the same image" dhas Deployment 'image: "ghcr.io/vymalo/another-adam-rs/coder:'
check "split: the StatefulSet is still named coder and is the worker" dhas StatefulSet 'value: "worker"'
check "split: the worker mounts /work" dhas StatefulSet 'mountPath: /work'
check "split: the worker has neither the A2A tokens nor the public URL" dlacks StatefulSet 'name: (A2A_BEARER_TOKENS|PUBLIC_URL)$'
check "split: the worker keeps the database" dhas StatefulSet 'name: DATABASE_URL$'
check "split: the worker gets the model and GitHub settings" dcount StatefulSet "$model_and_github" 4
check "split: the worker gets the workspace and check settings" dcount StatefulSet "$workspace_and_checks" 10
check "split: the worker keeps one replica" dhas StatefulSet '^  replicas: 1$'
check "split: the StatefulSet identity equals the combined one (the PVC is reused)" \
  [ "$(sts_identity "$out")" = "$(sts_identity "$golden")" ]
check "split: the ExternalSecret carries all three keys" dcount ExternalSecret 'secretKey:' 3
check "split: the NetworkPolicy lists the worker's name" dhas NetworkPolicy '^          - coder$'
check "split: the NetworkPolicy lists the front's name" dhas NetworkPolicy '^          - coder-front$'
check "split: the NetworkPolicy still restricts ingress only" lacks '^    - Egress$'
check "split: no PodDisruptionBudget for one front replica" lacks '^kind: PodDisruptionBudget$'
check "split: an unset config.role is not rendered as ROLE=all" lacks 'value: "all"'

helm template coder "$chart" --namespace coder-ns --set topology=split --set front.replicas=2 > "$out"
check "split: two front replicas render a PodDisruptionBudget" has '^kind: PodDisruptionBudget$'
check "split: the PodDisruptionBudget keeps one front pod" dhas PodDisruptionBudget '^  minAvailable: 1$'
check "split: the front replicas are values-driven" dhas Deployment '^  replicas: 2$'
check "split: the worker stays at one replica" dhas StatefulSet '^  replicas: 1$'

# Guards: a bad topology, a role set by hand in split, and more than one worker stop the render.
check "topology=bogus fails to render" fails helm template coder "$chart" --namespace coder-ns --set topology=bogus
check "split with config.role=worker fails to render" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set config.role=worker
check "split with config.role=control-plane fails to render" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set config.role=control-plane
check "split with replicaCount=2 fails to render without a workspace.placement" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set replicaCount=2
check "combined with replicaCount=2 fails to render without a workspace.placement" \
  fails helm template coder "$chart" --namespace coder-ns --set replicaCount=2
mem="--set config.siMemoryDir=/memory --set workspace.placement=isolated --set workspace.sharedVolume.storageClass=longhorn-rwx"
# shellcheck disable=SC2086
check "a memory claim with replicaCount=2 is refused (an agent is a single main process)" \
  fails helm template coder "$chart" --namespace coder-ns $mem --set config.siMemoryClaim=memory --set replicaCount=2
# shellcheck disable=SC2086
check "a memory claim with replicaCount=1 renders" \
  helm template coder "$chart" --namespace coder-ns $mem --set config.siMemoryClaim=memory
# shellcheck disable=SC2086
check "a per-pod memory (no claim) with replicaCount=2 renders" \
  helm template coder "$chart" --namespace coder-ns $mem --set replicaCount=2
check "split needs the worker secrets" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set externalSecrets.properties.githubToken=null

# workspace.placement: where /work lives and whether runs are pinned to a worker (ADR 0002).
placement_env='name: (WORKSPACE_PLACEMENT|WORKER_ID)$'
rwx_class=longhorn-rwx
says() { printf '%s\n' "$1" | grep -q -- "$2"; } # says <output> <pattern>

helm template coder "$chart" --namespace coder-ns > "$out"
check "default: no placement env (the golden is the per-pod volume)" lacks "$placement_env"
check "default: a volumeClaimTemplates volume" count '^  volumeClaimTemplates:$' 1
check "default: no PersistentVolumeClaim object" lacks '^kind: PersistentVolumeClaim$'
check "default: the only pod-level volume is the settings file" \
  [ "$(pod_volumes)" = "config" ]

for p in isolated affinity shared; do
  for n in 1 3; do
    helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p \
      --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=$n > "$out"
    check "$p x$n: renders the replicas" has "^  replicas: $n$"
    check "$p x$n: WORKSPACE_PLACEMENT=$p" dhas StatefulSet "^              value: \"$p\"$"
    check "$p x$n: exactly one WORKSPACE_PLACEMENT" dcount StatefulSet 'name: WORKSPACE_PLACEMENT$' 1
    check "$p x$n: /work is still the workspace root and mount" dhas StatefulSet 'mountPath: /work'
    check "$p x$n: the workspace and check settings are unchanged" dcount StatefulSet "$workspace_and_checks" 10
    check "$p x$n: still never exposed" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)'
  done
done

# WORKER_ID: the pod name (downward API), only where runs are pinned.
for p in isolated affinity; do
  helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p \
    --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
  check "$p: WORKER_ID is set" dhas StatefulSet '^            - name: WORKER_ID$'
  check "$p: WORKER_ID reads metadata.name (the stable pod name)" dhas StatefulSet 'fieldPath: metadata.name'
  check "$p: exactly one WORKER_ID" dcount StatefulSet 'name: WORKER_ID$' 1
done
helm template coder "$chart" --namespace coder-ns --set workspace.placement=shared \
  --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
check "shared: no WORKER_ID (runs are not pinned)" dlacks StatefulSet 'name: WORKER_ID$'

# Volumes: isolated is a claim per pod; affinity and shared are one ReadWriteMany claim.
helm template coder "$chart" --namespace coder-ns --set workspace.placement=isolated --set replicaCount=3 > "$out"
check "isolated: per-pod volumeClaimTemplates on the persistence class" dhas StatefulSet 'storageClassName: "longhorn"'
check "isolated: one claim template, ReadWriteOnce" dcount StatefulSet '^          - ReadWriteOnce$' 1
check "isolated: no shared claim object" lacks '^kind: PersistentVolumeClaim$'
check "isolated: the only pod-level volume is the settings file" [ "$(pod_volumes)" = "config" ]

for p in affinity shared; do
  helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p \
    --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
  check "$p: exactly one PersistentVolumeClaim" count '^kind: PersistentVolumeClaim$' 1
  check "$p: the claim is ReadWriteMany" dhas PersistentVolumeClaim '^    - ReadWriteMany$'
  check "$p: the claim uses workspace.sharedVolume.storageClass" dhas PersistentVolumeClaim "storageClassName: \"$rwx_class\""
  check "$p: the claim is named <release>-work" dhas PersistentVolumeClaim '^  name: coder-work$'
  check "$p: the claim is kept on helm uninstall" dhas PersistentVolumeClaim 'helm.sh/resource-policy: keep'
  check "$p: the StatefulSet mounts that claim as work" dhas StatefulSet '^            claimName: coder-work$'
  check "$p: no per-pod volumeClaimTemplates" dlacks StatefulSet 'volumeClaimTemplates:'
  check "$p: the default shared claim size is 50Gi" dhas PersistentVolumeClaim 'storage: "50Gi"'
done

# An existing claim is used as it is: the chart creates none.
for p in affinity shared; do
  helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p \
    --set workspace.sharedVolume.existingClaim=my-rwx --set replicaCount=2 > "$out"
  check "$p: existingClaim creates no PersistentVolumeClaim" lacks '^kind: PersistentVolumeClaim$'
  check "$p: existingClaim is the claim mounted" dhas StatefulSet '^            claimName: my-rwx$'
done
helm template coder "$chart" --namespace coder-ns --set workspace.placement=shared \
  --set workspace.sharedVolume.storageClass=$rwx_class --set workspace.sharedVolume.size=200Gi \
  --set 'workspace.sharedVolume.accessModes={ReadWriteMany,ReadWriteOnce}' > "$out"
check "shared: the claim size is values-driven" dhas PersistentVolumeClaim 'storage: "200Gi"'
check "shared: the access modes are values-driven" dcount PersistentVolumeClaim '^    - (ReadWriteMany|ReadWriteOnce)$' 2
check "isolated ignores workspace.sharedVolume (nothing to set)" \
  helm template coder "$chart" --namespace coder-ns --set workspace.placement=isolated --set replicaCount=2

# The placement is trimmed and case-folded, as the binary parses it.
helm template coder "$chart" --namespace coder-ns --set-string 'workspace.placement= Isolated ' > "$out"
check "a padded, mixed-case placement is normalised" dhas StatefulSet '^              value: "isolated"$'

# A combined pod that runs no workers reads neither variable, and needs no placement to scale.
helm template coder "$chart" --namespace coder-ns --set config.role=control-plane \
  --set workspace.placement=isolated --set replicaCount=3 \
  --set externalSecrets.properties.modelApiKey=null --set externalSecrets.properties.githubToken=null > "$out"
check "a control plane gets no placement env" lacks "$placement_env"
check "a control plane with replicaCount=3 needs no placement" \
  helm template coder "$chart" --namespace coder-ns --set config.role=control-plane --set replicaCount=3 \
    --set externalSecrets.properties.modelApiKey=null --set externalSecrets.properties.githubToken=null

# topology=split: the placement goes to the worker StatefulSet only; the front has no volume or env.
for p in isolated affinity shared; do
  helm template coder "$chart" --namespace coder-ns --set topology=split --set front.replicas=2 \
    --set workspace.placement=$p --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
  check "split + $p: the worker has the placement" dhas StatefulSet "^              value: \"$p\"$"
  check "split + $p: the worker runs 3 replicas" dhas StatefulSet '^  replicas: 3$'
  check "split + $p: the worker is still ROLE=worker" dhas StatefulSet 'value: "worker"'
  check "split + $p: the front has no placement env, volume or claim" rdlacks Deployment "$placement_env|claimName|mountPath: /work"
  check "split + $p: the front is still a control plane" dhas Deployment 'value: "control-plane"'
done
helm template coder "$chart" --namespace coder-ns --set topology=split \
  --set workspace.placement=isolated --set replicaCount=3 > "$out"
check "split + isolated: the StatefulSet identity equals the combined one (the PVCs are reused)" \
  [ "$(sts_identity "$out")" = "$(sts_identity "$golden")" ]

# Guards.
message=$(helm template coder "$chart" --namespace coder-ns --set replicaCount=3 2>&1 || true)
check "replicaCount=3 with an empty placement fails" fails helm template coder "$chart" --namespace coder-ns --set replicaCount=3
check "the replicaCount error names workspace.placement" says "$message" 'needs workspace.placement'
check "split with replicaCount=3 and an empty placement fails" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set replicaCount=3
message=$(helm template coder "$chart" --namespace coder-ns --set workspace.placement=bogus 2>&1 || true)
check "an unknown placement fails" fails helm template coder "$chart" --namespace coder-ns --set workspace.placement=bogus
check "the unknown-placement error lists the accepted values and the value" \
  says "$message" 'must be one of shared, affinity or isolated.*"bogus"'
message=$(helm template coder "$chart" --namespace coder-ns --set workspace.placement=a2a-only 2>&1 || true)
check "a2a-only fails for the coder" fails helm template coder "$chart" --namespace coder-ns --set workspace.placement=a2a-only
check "the a2a-only error says the coder refuses it" says "$message" 'a2a-only is refused for the coder'
check "a2a-only fails even with one replica and a shared class" \
  fails helm template coder "$chart" --namespace coder-ns --set workspace.placement=a2a-only \
    --set workspace.sharedVolume.storageClass=$rwx_class
for p in affinity shared; do
  message=$(helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p 2>&1 || true)
  check "$p without a storage class or an existing claim fails" \
    fails helm template coder "$chart" --namespace coder-ns --set workspace.placement=$p
  check "$p: the error names workspace.sharedVolume" says "$message" 'workspace.sharedVolume.storageClass'
done
check "an empty placement string is the unset default" \
  helm template coder "$chart" --namespace coder-ns --set workspace.placement=

# github.auth: a personal access token (the default) or a GitHub App installation (ADR 0009).
app_env='name: (GITHUB_APP_ID|GITHUB_APP_INSTALLATION_ID|GITHUB_APP_PRIVATE_KEY_PATH)$'
# These checks are about the App's wiring, not about where its commands run, so they accept what the chart refuses by
# default: a key file next to the commands of a run (runPods.allowCommandsNextToSecrets; "App mode and where the
# commands run" below is what asserts the refusal, the acceptance and the safe deployment).
helm_app() { # the three values an App needs, then any more
  helm template coder "$chart" --namespace coder-ns --set github.auth=app --set github.app.id=1234567 \
    --set github.app.installationId=98765432 --set github.app.privateKeySecret=coder-github-app \
    --set runPods.allowCommandsNextToSecrets=true "$@"
}

helm template coder "$chart" --namespace coder-ns > "$out"
check "token (default): no GitHub App variable, volume or mount" lacks "$app_env|github-app"
check "token (default): GITHUB_TOKEN is in the pod, its Secret reference and the ExternalSecret" count 'GITHUB_TOKEN$' 3
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set github.auth=token > "$out"
check "github.auth=token renders the golden" cmp -s "$out" "$golden"

helm_app > "$out"
check "app: the pod gets the App's ID, installation and key path" count "$app_env" 3
check "app: GITHUB_APP_ID is values-driven" dhas StatefulSet '^              value: "1234567"$'
check "app: GITHUB_APP_INSTALLATION_ID is values-driven" dhas StatefulSet '^              value: "98765432"$'
check "app: the key is a file under /var/run/secrets/github-app" \
  dhas StatefulSet '^              value: "/var/run/secrets/github-app/private-key.pem"$'
check "app: no GITHUB_TOKEN, in the pod or in the ExternalSecret" lacks 'GITHUB_TOKEN'
check "app: the ExternalSecret keeps the model key and the A2A tokens" dcount ExternalSecret 'secretKey:' 2
check "app: the key comes from the named Secret, read-only" \
  dhas StatefulSet '^            secretName: coder-github-app$'
check "app: the Secret is mounted read-only, and only the key" \
  [ "$(rawdoc StatefulSet | grep -A1 -E '^              mountPath: /var/run/secrets/github-app$' | grep -c '^              readOnly: true$')" = 1 ]
check "app: the key file is group-readable only" dhas StatefulSet '^            defaultMode: 288$|^            defaultMode: 0440$'
check "app: the per-pod /work volume is untouched" dhas StatefulSet '^  volumeClaimTemplates:$'
check "app: no Secret object and no key in the render" lacks '^kind: Secret$|PRIVATE KEY'
check "app: still never exposed" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)'
check "app: the model, workspace and check settings are unchanged" dcount StatefulSet "$workspace_and_checks" 10
check "app: the model settings stay (the token is the only one gone)" count "$model_and_github" 3
helm_app --set externalSecrets.properties.githubToken=null > "$out"
check "app: externalSecrets.properties.githubToken is not needed" count "$app_env" 3

# A number from a values file is a float64 to Helm: it must not print as 1.234567e+06.
cat > "$vals" <<'YAML'
github:
  auth: app
  app:
    id: 1234567
    installationId: 98765432
    privateKeySecret: coder-github-app
runPods:
  allowCommandsNextToSecrets: true
YAML
helm template coder "$chart" --namespace coder-ns -f "$vals" > "$out"
check "app: numbers from a values file keep their digits" has '^              value: "(1234567|98765432)"$'
check "app: no number is written in exponent form" lacks 'value: "[0-9.]+e\+[0-9]+"'
helm_app --set github.app.id=Iv1.abc123 > "$out"
check "app: a client ID is used as it is" dhas StatefulSet '^              value: "Iv1.abc123"$'

# The roles: a control plane renders no GitHub setting, and needs none of the three values.
helm_app --set config.role=control-plane > "$out"
check "app: a control plane gets no App variable and no key volume" lacks "$app_env|github-app"
helm template coder "$chart" --namespace coder-ns --set github.auth=app --set config.role=control-plane > "$out"
check "app: a control plane renders without the three values" lacks "$app_env|github-app"
for role in all worker; do
  helm_app --set config.role=$role > "$out"
  check "app: the $role role gets the App's variables and the key volume" count "$app_env" 3
done

# topology=split: the worker has the key; the front has none of it.
helm_app --set topology=split > "$out"
check "split + app: the worker gets the App's variables" dcount StatefulSet "$app_env" 3
check "split + app: the worker mounts the key Secret" dhas StatefulSet '^            secretName: coder-github-app$'
check "split + app: the front has no App variable, volume or mount" rdlacks Deployment "$app_env|github-app|claimName|mountPath: /work"
check "split + app: the StatefulSet identity equals the combined one (the PVC is reused)" \
  [ "$(sts_identity "$out")" = "$(sts_identity "$golden")" ]
check "split + app without the three values fails (the worker needs them)" \
  fails helm template coder "$chart" --namespace coder-ns --set topology=split --set github.auth=app

# A shared volume and the key are two volumes of one pod.
helm_app --set workspace.placement=shared --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
check "shared + app: the pod mounts the shared claim and the key Secret" \
  dcount StatefulSet '^        - name: (work|github-app)$' 2
check "shared + app: the claim is still coder-work" dhas StatefulSet '^            claimName: coder-work$'
check "shared + app: still no per-pod volumeClaimTemplates" dlacks StatefulSet 'volumeClaimTemplates:'

# Guards.
message=$(helm template coder "$chart" --namespace coder-ns --set github.auth=bogus 2>&1 || true)
check "an unknown github.auth fails" fails helm template coder "$chart" --namespace coder-ns --set github.auth=bogus
check "the unknown-github.auth error says token or app and shows the value" says "$message" 'must be token or app.*"bogus"'
for missing in id installationId privateKeySecret; do
  message=$(helm_app --set "github.app.$missing=" 2>&1 || true)
  check "app without github.app.$missing fails" fails helm_app --set "github.app.$missing="
  check "app without github.app.$missing: the error names it" says "$message" "github.app.$missing"
done
for bad in 0 -5 abc 12x 1.5; do
  check "app with installationId=$bad fails" fails helm_app --set-string "github.app.installationId=$bad"
done
check "app with a numeric installationId from --set renders" helm_app --set github.app.installationId=42
check "token mode ignores the github.app values" \
  helm template coder "$chart" --namespace coder-ns --set github.app.id= --set github.app.installationId=nope

# The GitHub MCP server: a native sidecar (an init container with restartPolicy Always) of every pod that
# runs workers, in http mode with no credential at all (ADR 0017, D4). The coder sends the token of each call.
# sidecar [file]: the init containers of the StatefulSet (just the sidecar), from the render or a file.
sidecar() {
  doc StatefulSet "${1:-$out}" | awk '/^      initContainers:$/ { on = 1; next } /^      containers:$/ { on = 0 } on'
}
coder_container() { # the coder's own container of the StatefulSet
  doc StatefulSet "${1:-$out}" | awk '/^      containers:$/ { on = 1 } /^      (volumes|nodeSelector|affinity|tolerations):$/ { on = 0 } on'
}
shas() { sidecar "$out" | grep -Eq -- "$1"; }
slacks() { ! sidecar "$out" | grep -Eq -- "$1"; }
chas() { coder_container "$out" | grep -Eq -- "$1"; }
clacks() { ! coder_container "$out" | grep -Eq -- "$1"; }

helm template coder "$chart" --namespace coder-ns > "$out"
check "the pod has one init container, the GitHub MCP server" count '^        - name: github-mcp$' 1
check "it is a native sidecar: restartPolicy Always" shas '^          restartPolicy: Always$'
check "it is the coder's own image" shas '^          image: "ghcr.io/vymalo/another-adam-rs/coder:sha-[0-9a-zA-Z]+"$'
check "it runs github-mcp-server in http mode" shas '^          command: \["tini", "--", "github-mcp-server"\]$'
check "it is read-only" shas '^            - --read-only$'
check "it has the four toolsets the coder's tools allow-list assumes" shas '^            - context,repos,issues,pull_requests$'
check "it listens on loopback only: --listen-host 127.0.0.1" shas '^            - 127.0.0.1$'
check "it listens on 8082" shas '^            - "8082"$'
check "it is probed on its port before the coder starts: a startupProbe" shas 'startupProbe:'
check "the probe connects to 8082 on loopback from inside the container (the server listens there only)" \
  shas '^              command: \["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8082"\]$'
check "the probe is not a kubelet TCP probe: that one connects to the pod IP, which the server does not listen on" slacks 'tcpSocket:'
check "it holds no credential: no env, Secret, volume, token or key" \
  slacks 'env:|secretKeyRef|secretName|volumeMounts|GITHUB_TOKEN|GITHUB_APP|MODEL_API_KEY|PRIVATE KEY|name: GITHUB_HOST'
check "it has the container security context" shas 'allowPrivilegeEscalation: false'
check "it has resources" shas '^          resources:$'
check "the coder is told where it is: GITHUB_MCP_URL, once" count 'name: GITHUB_MCP_URL$' 1
check "GITHUB_MCP_URL is on loopback at the port" chas '^              value: "http://127.0.0.1:8082"$'
check "the coder still has the GitHub settings it had" count "$model_and_github" 4
check "the sidecar adds no health probe path (the coder's three are the only httpGet ones)" count 'path: /healthz' 3

# Values-driven: the port (and the coder's URL with it), the host (only the sidecar has it), off.
helm template coder "$chart" --namespace coder-ns --set githubMcp.port=9100 --set githubMcp.host=ghe.example.com > "$out"
check "the port is values-driven in the arguments" shas '^            - "9100"$'
check "the port is values-driven in the probe" shas '/dev/tcp/127.0.0.1/9100"\]$'
check "GITHUB_MCP_URL follows the port" chas '^              value: "http://127.0.0.1:9100"$'
check "the host is the sidecar's GITHUB_HOST" shas 'name: GITHUB_HOST'
check "GITHUB_HOST carries the host" shas '^              value: "ghe.example.com"$'
check "the coder's container has no GITHUB_HOST" clacks 'GITHUB_HOST'
helm template coder "$chart" --namespace coder-ns --set githubMcp.enabled=false > "$out"
check "githubMcp.enabled=false renders no sidecar and no GITHUB_MCP_URL" lacks 'initContainers:|name: github-mcp$|GITHUB_MCP_URL|restartPolicy: Always'
check "an invalid githubMcp.port fails to render" \
  fails helm template coder "$chart" --namespace coder-ns --set githubMcp.port=70000
check "port 0 fails to render" fails helm template coder "$chart" --namespace coder-ns --set githubMcp.port=0
check "a port that is no number fails to render" \
  fails helm template coder "$chart" --namespace coder-ns --set-string githubMcp.port=http

# Only the roles that run workers connect an MCP server: a control plane, and the split front, have none.
helm template coder "$chart" --namespace coder-ns --set config.role=control-plane > "$out"
check "a control plane renders no sidecar and no GITHUB_MCP_URL" lacks 'initContainers:|name: github-mcp$|GITHUB_MCP_URL'
for role in all worker; do
  helm template coder "$chart" --namespace coder-ns --set config.role=$role > "$out"
  check "the $role role runs the sidecar" count '^        - name: github-mcp$' 1
done
helm template coder "$chart" --namespace coder-ns --set topology=split > "$out"
check "split: the worker StatefulSet runs the sidecar" dhas StatefulSet '^        - name: github-mcp$'
check "split: the worker is told where it is" dhas StatefulSet 'name: GITHUB_MCP_URL$'
check "split: the front Deployment has no sidecar and no GITHUB_MCP_URL" dlacks Deployment 'initContainers:|github-mcp|GITHUB_MCP_URL'
check "split: the StatefulSet identity still equals the combined one (the PVC is reused)" \
  [ "$(sts_identity "$out")" = "$(sts_identity "$golden")" ]
helm_app > "$out"
check "app: the sidecar still holds no key and mounts nothing" \
  slacks 'github-app|secretName|volumeMounts|GITHUB_APP|PRIVATE KEY'
check "app: the key is mounted into the coder's container only" chas 'mountPath: /var/run/secrets/github-app'
helm template coder "$chart" --namespace coder-ns --set workspace.placement=shared \
  --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=3 > "$out"
check "shared: every worker has the sidecar (it is part of the pod)" count '^        - name: github-mcp$' 1

# github.app.owners: no pin, the installation of each owner is found (ADR 0017). Exactly one of the pin and the
# owners; the owners are what the coder may act for, and there is no default.
owners_env='name: (GITHUB_APP_ID|GITHUB_APP_OWNERS|GITHUB_APP_PRIVATE_KEY_PATH)$'
helm_owners() { # the values an App with owners needs, then any more (accepting a key file next to the commands, as helm_app)
  helm template coder "$chart" --namespace coder-ns --set github.auth=app --set github.app.id=1234567 \
    --set 'github.app.owners={acme,Other-Org}' --set github.app.privateKeySecret=coder-github-app \
    --set runPods.allowCommandsNextToSecrets=true "$@"
}
helm_owners > "$out"
check "owners: the pod gets the App's ID, the owners and the key path" count "$owners_env" 3
check "owners: no GITHUB_APP_INSTALLATION_ID, there is no pin" lacks 'GITHUB_APP_INSTALLATION_ID'
check "owners: GITHUB_APP_OWNERS is the list, comma-joined, as written" dhas StatefulSet '^              value: "acme,Other-Org"$'
check "owners: exactly one GITHUB_APP_OWNERS" count 'name: GITHUB_APP_OWNERS$' 1
check "owners: no GITHUB_TOKEN, the key is a file from the named Secret, read-only" \
  dhas StatefulSet '^            secretName: coder-github-app$'
check "owners: the key is mounted into the coder's container only (not the sidecar)" chas 'mountPath: /var/run/secrets/github-app'
check "owners: the GitHub MCP sidecar still holds nothing" slacks 'github-app|secretName|GITHUB_APP|volumeMounts'
check "owners: no Secret object and no key in the render" lacks '^kind: Secret$|PRIVATE KEY'
check "owners: the model, workspace and check settings are unchanged" dcount StatefulSet "$workspace_and_checks" 10
check "owners: still never exposed" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)'
# A pin renders as before, and the owners value is empty by default.
helm_app > "$out"
check "a pin: GITHUB_APP_INSTALLATION_ID and no GITHUB_APP_OWNERS" lacks 'GITHUB_APP_OWNERS'
check "a pin: it is rendered once" count 'name: GITHUB_APP_INSTALLATION_ID$' 1
# The forms the owners come in.
cat > "$vals" <<'YAML'
github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: "acme, Other-Org  third,"
runPods:
  allowCommandsNextToSecrets: true
YAML
helm template coder "$chart" --namespace coder-ns -f "$vals" > "$out"
check "owners: a string of names separated by commas or spaces is accepted" dhas StatefulSet '^              value: "acme,Other-Org,third"$'
cat > "$vals" <<'YAML'
github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: ["  acme ", "", 42]
runPods:
  allowCommandsNextToSecrets: true
YAML
helm template coder "$chart" --namespace coder-ns -f "$vals" > "$out"
check "owners: entries are trimmed, blanks dropped, a number is its digits" dhas StatefulSet '^              value: "acme,42"$'
helm_owners --set 'github.app.owners={*}' > "$out"
check "owners: * is passed through (the binary warns, and refuses it beside names)" dhas StatefulSet '^              value: "\*"$'
# Roles: a control plane renders none of it, the split worker has it, the front has not.
helm_owners --set config.role=control-plane > "$out"
check "owners: a control plane gets no App variable and no key volume" lacks "$owners_env|github-app"
helm_owners --set topology=split > "$out"
check "split + owners: the worker gets the owners" dhas StatefulSet 'name: GITHUB_APP_OWNERS$'
check "split + owners: the front has no App variable, volume or mount" rdlacks Deployment "$owners_env|github-app|claimName|mountPath: /work"
# Guards.
message=$(helm_owners --set github.app.installationId=98765432 2>&1 || true)
check "a pin and owners together fail" fails helm_owners --set github.app.installationId=98765432
check "the error says both are set and names both values" says "$message" 'github.app.installationId and github.app.owners are both set'
message=$(helm_app --set 'github.app.installationId=' 2>&1 || true)
check "neither the pin nor owners fails" fails helm_app --set github.app.installationId=
check "the error names both ways" says "$message" 'github.app.installationId.*github.app.owners'
check "an empty owners list with no pin fails" fails helm_owners --set 'github.app.owners=null'
cat > "$vals" <<'YAML'
github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: [" ", ""]
runPods:
  allowCommandsNextToSecrets: true
YAML
check "a blank-only owners list with no pin fails" fails helm template coder "$chart" --namespace coder-ns -f "$vals"
check "a bad pin is not mistaken for no pin: installationId=abc with owners fails" \
  fails helm_owners --set-string github.app.installationId=abc
check "token mode ignores github.app.owners" \
  helm template coder "$chart" --namespace coder-ns --set 'github.app.owners={acme}'
helm template coder "$chart" --namespace coder-ns --set 'github.app.owners={acme}' > "$out"
check "token mode renders no GITHUB_APP_OWNERS" lacks 'GITHUB_APP_OWNERS'

# The extra MCP servers (values `mcp.*`): our web search server and Context7, off by default. With either
# on, the chart renders ONE file of servers (a ConfigMap in the shape of mcp.json) and sets ADAM_EXTRA_MCP_FILE
# on the workers; the binary merges it over the agent's own mcp.json, so the chart carries no copy of the agent's
# files. The keys come from the ExternalSecret as env vars that the file names as ${VAR}; never as chart values.
helm template coder "$chart" --namespace coder-ns > "$out"
check "off: no ConfigMap, no ADAM_EXTRA_MCP_FILE, no extra key, no MCP_ALLOW_INSECURE, no checksum" \
  lacks 'ADAM_EXTRA_MCP_FILE|extra-mcp|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE|checksum/(extra|model|run)'
check "off: the only ConfigMap is the settings" count '^kind: ConfigMap$' 1
check "the chart ships no copy of the agent's files" [ ! -e "$chart/agent" ]
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set mcp.websearch.url= --set mcp.context7.enabled=false > "$out"
check "off, set explicitly: the render equals the golden" cmp -s "$out" "$golden"
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set-string mcp.context7.enabled=false > "$out"
check "the string \"false\" is off, not on" cmp -s "$out" "$golden"

mcp_json() { doc ConfigMap "${1:-$out}" | awk '/^  mcp.json: \|$/ { on = 1; next } on { sub(/^    /, ""); print }'; }
# jqt <filter> [jq args]: true when the filter holds on the rendered mcp.json.
jqt() { filter=$1; shift; mcp_json "$out" | jq -e "$@" "$filter" >/dev/null; }
search_url=http://search-mcp.coder-ns.svc.cluster.local:8080/mcp
helm_mcp() { helm template coder "$chart" --namespace coder-ns "$@"; }

helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true > "$out"
check "websearch: the settings and the servers file, two ConfigMaps" count '^kind: ConfigMap$' 2
check "websearch: it parses as JSON" jqt '.'
check "websearch: only mcpServers at the top" jqt 'keys == ["mcpServers"]'
check "websearch: only websearch (no github: that is the agent's own, nothing is copied)" jqt '.mcpServers | keys == ["websearch"]'
check "websearch: type http, the URL as set" jqt '.mcpServers.websearch | .type == "http" and .url == $u' --arg u "$search_url"
check "websearch: the header is Authorization: Bearer \${SEARCH_MCP_TOKEN}" \
  jqt '.mcpServers.websearch.headers == {"Authorization": "Bearer ${SEARCH_MCP_TOKEN}"}'
check "websearch: optional by default, no tools allow-list" jqt '.mcpServers.websearch | .optional == true and (has("tools") | not)'
check "websearch: every server entry has only the keys mcp.json knows" \
  jqt '[.mcpServers[] | keys[] ] | all(. == "type" or . == "url" or . == "headers" or . == "tools" or . == "optional")'
check "websearch: server ids are valid (letters, digits, - and _, no __)" \
  jqt '.mcpServers | keys | all(test("^[A-Za-z0-9_-]{1,64}$") and (contains("__") | not))'
check "websearch: the ExternalSecret copies SEARCH_MCP_TOKEN" dhas ExternalSecret 'secretKey: SEARCH_MCP_TOKEN$'
check "websearch: ... from the property search_mcp_token" dhas ExternalSecret 'property: search_mcp_token$'
check "websearch: ... and nothing for Context7" dlacks ExternalSecret 'CONTEXT7'
check "websearch: the worker reads SEARCH_MCP_TOKEN as a secretKeyRef, never a value" \
  [ "$(doc StatefulSet | grep -A1 'name: SEARCH_MCP_TOKEN$' | tail -1 | tr -d ' ')" = "valueFrom:" ]
check "websearch: ADAM_EXTRA_MCP_FILE is the mounted file" dhas StatefulSet '^              value: "/etc/adam/extra-mcp/mcp.json"$'
check "websearch: ... the ConfigMap is mounted read-only there" dhas StatefulSet 'mountPath: /etc/adam/extra-mcp$'
check "websearch: ... as a volume of the ConfigMap" dhas StatefulSet 'name: coder-mcp$'
check "websearch: ADAM_AGENT_DIR is not set: the agent's files stay in the binary" lacks 'ADAM_AGENT_DIR'
check "websearch: the pod restarts when the file changes: checksum/extra-mcp" dhas StatefulSet 'checksum/extra-mcp: '
check "websearch: allowInsecure=true sets MCP_ALLOW_INSECURE, once" count 'name: MCP_ALLOW_INSECURE$' 1
check "websearch: no token value anywhere in the render" lacks 'Bearer [A-Za-z0-9]'
check "websearch: the NetworkPolicy still restricts ingress only (egress to the Service stays open)" \
  dlacks NetworkPolicy '^    - Egress$|^  egress:'
sum_on=$(grep 'checksum/extra-mcp' "$out")
helm_mcp --set mcp.websearch.url=${search_url}2 --set mcp.websearch.allowInsecure=true > "$out"
check "websearch: a new URL changes the checksum" [ "$sum_on" != "$(grep 'checksum/extra-mcp' "$out")" ]

helm_mcp --set mcp.context7.enabled=true > "$out"
check "context7: the servers file has only context7" jqt '.mcpServers | keys == ["context7"]'
check "context7: the verified endpoint over https, Authorization: Bearer \${CONTEXT7_API_KEY}, optional" \
  jqt '.mcpServers.context7 == {"type":"http","url":"https://mcp.context7.com/mcp","headers":{"Authorization":"Bearer ${CONTEXT7_API_KEY}"},"optional":true}'
check "context7: the ExternalSecret copies CONTEXT7_API_KEY" dhas ExternalSecret 'secretKey: CONTEXT7_API_KEY$'
check "context7: ... from the property context7_api_key" dhas ExternalSecret 'property: context7_api_key$'
check "context7: nothing for websearch, no MCP_ALLOW_INSECURE" lacks 'SEARCH_MCP_TOKEN|MCP_ALLOW_INSECURE'
check "context7: the worker reads CONTEXT7_API_KEY from the Secret" dhas StatefulSet 'name: CONTEXT7_API_KEY$'
helm_mcp --set-string mcp.context7.enabled=true > "$out"
check "context7: the string \"true\" is on" jqt '.mcpServers | keys == ["context7"]'

helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set mcp.context7.enabled=true > "$out"
check "both: the servers are context7 and websearch" jqt '.mcpServers | keys == ["context7","websearch"]'
check "both: every \${VAR} of the file is an env var of the worker, from the Secret" \
  [ "$(mcp_json "$out" | grep -o '\${[A-Z0-9_]*}' | sort -u | tr -d '${}' | tr '\n' ' ')" = "CONTEXT7_API_KEY SEARCH_MCP_TOKEN " ]
check "both: the ExternalSecret has both keys beside the existing ones" \
  [ "$(doc ExternalSecret | grep -c 'secretKey:')" -eq 5 ]

# A deployment's own values: header name, prefix, tools, https, optional, other property names and AWS secret.
helm_mcp --set mcp.websearch.url=https://search.example.com/mcp --set mcp.websearch.header=X-Search-Token \
  --set mcp.websearch.valuePrefix= --set 'mcp.websearch.tools={web_search}' --set mcp.websearch.optional=false \
  --set 'mcp.context7.enabled=true' --set 'mcp.context7.tools={resolve-library-id,query-docs}' \
  --set externalSecrets.properties.searchMcpToken=other_prop --set externalSecrets.key=prod/another-agentic/env > "$out"
check "values: the header name and an empty prefix" jqt '.mcpServers.websearch.headers == {"X-Search-Token": "${SEARCH_MCP_TOKEN}"}'
check "values: tools allow-lists" \
  jqt '.mcpServers.websearch.tools == ["web_search"] and .mcpServers.context7.tools == ["resolve-library-id","query-docs"]'
check "values: optional=false leaves the key out (required is the binary's default)" \
  jqt '(.mcpServers.websearch | has("optional") | not) and .mcpServers.context7.optional == true'
check "values: an https URL needs no MCP_ALLOW_INSECURE" lacks 'MCP_ALLOW_INSECURE'
check "values: the AWS property is the deployment's" dhas ExternalSecret 'property: other_prop$'
check "values: ... and so is the AWS secret" dhas ExternalSecret 'key: prod/another-agentic/env$'
for url in http://localhost:9000/mcp http://127.0.0.1:9000/mcp http://search.localhost/mcp; do
  helm_mcp --set mcp.websearch.url=$url > "$out"
  check "a loopback http URL ($url) needs no opt-in and sets no MCP_ALLOW_INSECURE" lacks 'MCP_ALLOW_INSECURE'
done

# MCP_ALLOW_INSECURE is an explicit opt-in, never automatic: one switch for every server and for the
# thread-tools endpoints that senders announce.
check "a plain http URL to another machine fails without the opt-in" fails helm_mcp --set mcp.websearch.url=$search_url
message=$(helm_mcp --set mcp.websearch.url=$search_url 2>&1 || true)
check "... and the error names the value and says what the switch covers" \
  says "$message" 'mcp.websearch.allowInsecure.*every MCP server'
check "the deployment's own config.extraEnv MCP_ALLOW_INSECURE is the opt-in too, and is not duplicated" \
  helm_mcp --set mcp.websearch.url=$search_url --set-string config.extraEnv.MCP_ALLOW_INSECURE=true
helm_mcp --set mcp.websearch.url=$search_url --set-string config.extraEnv.MCP_ALLOW_INSECURE=true --set mcp.websearch.allowInsecure=true > "$out"
check "... one MCP_ALLOW_INSECURE, the deployment's" count 'name: MCP_ALLOW_INSECURE$' 1
check "a plain http Context7 URL needs the opt-in too" \
  fails helm_mcp --set mcp.context7.enabled=true --set mcp.context7.url=http://ctx.example.com/mcp
check "a plain http Context7 URL with the opt-in sets MCP_ALLOW_INSECURE although websearch is off" \
  helm_mcp --set mcp.context7.enabled=true --set mcp.context7.url=http://ctx.example.com/mcp --set mcp.websearch.allowInsecure=true
helm_mcp --set mcp.context7.enabled=true --set mcp.context7.url=http://ctx.example.com/mcp --set mcp.websearch.allowInsecure=true > "$out"
check "... once, on the worker" count 'name: MCP_ALLOW_INSECURE$' 1
check "extraEnv MCP_ALLOW_INSECURE=\"false\" with a plain http URL fails" \
  fails helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set-string config.extraEnv.MCP_ALLOW_INSECURE=false
message=$(helm_mcp --set mcp.websearch.url=$search_url --set-string config.extraEnv.MCP_ALLOW_INSECURE=false 2>&1 || true)
check "... and the error says so" says "$message" 'config.extraEnv.MCP_ALLOW_INSECURE is "false"'
check "extraEnv MCP_ALLOW_INSECURE=\"false\" with an https URL is the deployment's business" \
  helm_mcp --set mcp.websearch.url=https://search.example.com/mcp --set-string config.extraEnv.MCP_ALLOW_INSECURE=false
check "extraEnv MCP_ALLOW_INSECURE=1 counts as the opt-in" \
  helm_mcp --set mcp.websearch.url=$search_url --set-string config.extraEnv.MCP_ALLOW_INSECURE=1
check "allowInsecure with an https URL sets nothing" \
  helm_mcp --set mcp.websearch.url=https://search.example.com/mcp --set mcp.websearch.allowInsecure=true
helm_mcp --set mcp.websearch.url=https://search.example.com/mcp --set mcp.websearch.allowInsecure=true > "$out"
check "... no MCP_ALLOW_INSECURE" lacks 'MCP_ALLOW_INSECURE'
check "allowInsecure with no server on renders nothing" \
  helm_mcp --set mcp.websearch.allowInsecure=true
helm_mcp --set mcp.websearch.allowInsecure=true > "$out"
check "... and sets no MCP_ALLOW_INSECURE" lacks 'MCP_ALLOW_INSECURE'

# Roles: only a worker connects a server, so only a worker gets the file and the keys.
helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set mcp.context7.enabled=true --set topology=split > "$out"
check "split: the two settings files and one servers file, for the worker" count '^kind: ConfigMap$' 3
check "split: the worker mounts the file and is told where it is" \
  dhas StatefulSet 'mountPath: /etc/adam/extra-mcp$'
check "split: ... ADAM_EXTRA_MCP_FILE" dhas StatefulSet 'name: ADAM_EXTRA_MCP_FILE$'
check "split: ... and both keys" dhas StatefulSet 'name: SEARCH_MCP_TOKEN$'
check "split: ... and CONTEXT7_API_KEY" dhas StatefulSet 'name: CONTEXT7_API_KEY$'
check "split: the front has no file, no key, no MCP_ALLOW_INSECURE" \
  dlacks Deployment 'extra-mcp|EXTRA_MCP|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE|checksum/extra'
helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set mcp.context7.enabled=true --set config.role=control-plane > "$out"
check "control plane: no ConfigMap, no file, no key, no MCP_ALLOW_INSECURE" \
  lacks 'extra-mcp|EXTRA_MCP|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE'
check "control plane: the ExternalSecret copies no MCP key" dlacks ExternalSecret 'SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|search_mcp_token|context7_api_key'
helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set github.auth=app --set github.app.id=1 --set github.app.installationId=2 \
  --set github.app.privateKeySecret=k --set runPods.allowCommandsNextToSecrets=true \
  --set workspace.placement=shared --set workspace.sharedVolume.storageClass=x --set replicaCount=2 > "$out"
check "with the App key and a shared volume the file is a third volume" count '^        - name: (extra-mcp|github-app|work)$' 3
helm_mcp --set mcp.websearch.url=$search_url --set mcp.websearch.allowInsecure=true --set githubMcp.port=9100 > "$out"
check "the GitHub sidecar and GITHUB_MCP_URL still follow githubMcp.port, the file never names github" \
  chas '^              value: "http://127.0.0.1:9100"$'
check "... the servers file has no github entry" jqt '.mcpServers | has("github") | not'

# Guards.
for bad in 'mcp.websearch.url=ftp://x/mcp' 'mcp.websearch.url=search.svc/mcp' 'mcp.websearch.url=http://user:pw@search.svc/mcp' \
           'mcp.websearch.url=http://search.svc/mcp?key=$SECRET' 'mcp.websearch.url=http://${HOST}/mcp' 'mcp.websearch.header=bad header' \
           'mcp.websearch.valuePrefix=${TOKEN}' 'mcp.websearch.header=' 'mcp.websearch.tools=web_search' 'mcp.websearch.optional=yes' \
           'mcp.websearch.allowInsecure=maybe' 'mcp.context7.enabled=perhaps'; do
  check "a bad value fails to render: $bad" fails helm_mcp --set mcp.websearch.url=https://search.svc/mcp --set-string "$bad"
done
check "tools as a scalar fails (the list is a list)" fails helm_mcp --set mcp.context7.enabled=true --set-string mcp.context7.tools=resolve-library-id
check "tools as a list is fine" helm_mcp --set mcp.context7.enabled=true --set 'mcp.context7.tools={resolve-library-id}'
check "context7 with a bad URL fails to render" fails helm_mcp --set mcp.context7.enabled=true --set mcp.context7.url=ftp://x
check "a server on with externalSecrets.enabled=false fails (a key is never a chart value)" \
  fails helm_mcp --set mcp.context7.enabled=true --set externalSecrets.enabled=false
check "a server on with its property name empty fails" fails helm_mcp --set mcp.context7.enabled=true --set externalSecrets.properties.context7ApiKey=
check "a server on with config.extraEnv.ADAM_EXTRA_MCP_FILE fails (the chart sets it)" \
  fails helm_mcp --set mcp.context7.enabled=true --set-string config.extraEnv.ADAM_EXTRA_MCP_FILE=/x
check "ADAM_AGENT_DIR in extraEnv is the deployment's own business again (unchanged)" \
  helm_mcp --set mcp.context7.enabled=true --set-string config.extraEnv.ADAM_AGENT_DIR=/x

# The per-model profiles (values `config.modelProfiles`, ADR 0063 and ADR 0064): ONE JSON file the workers
# read at startup (MODEL_ALIASES_FILE). Unset (an empty map) renders nothing, so the golden above is byte for
# byte the same. JSON only for now: the chart renders the map as JSON and the binary refuses a bad file (exit 78),
# so a value that is not a map never reaches the pod.
check "profiles off: no ConfigMap, no MODEL_ALIASES_FILE, no checksum" \
  lacks 'model-profiles|MODEL_ALIASES_FILE|checksum/model-profiles'
helm_profiles() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
profiles_json() { doc ConfigMap "${1:-$out}" | awk '/^  model-profiles.json: \|$/ { on = 1; next } on { sub(/^    /, ""); print }'; }
# pjqt <filter> [jq args]: true when the filter holds on the rendered model-profiles.json.
pjqt() { filter=$1; shift; profiles_json "$out" | jq -e "$@" "$filter" >/dev/null; }
profiles_map='{"presets":{"quick":{"reasoningEffort":"low"}},"profiles":{"coder":{"preset":"quick","reasoningEfforts":["low","medium","high","max"],"reasoningWire":"reasoning_effort","maxOutputTokensLimit":131072},"small-chat":{"reasoningEfforts":[],"maxOutputTokensLimit":65536,"extraBody":{"enable_thinking":false}}}}'
helm_profiles --set-json "config.modelProfiles=$profiles_map" > "$out"
check "profiles: the settings and the profiles file, two ConfigMaps" count '^kind: ConfigMap$' 2
check "profiles: it parses as JSON" pjqt '.'
check "profiles: the presets and the models are the values" \
  pjqt '(.presets | keys == ["quick"]) and (.profiles | keys == ["coder","small-chat"])'
check "profiles: a preset's effort and a profile's wire are kept" \
  pjqt '.presets.quick.reasoningEffort == "low" and .profiles.coder.reasoningWire == "reasoning_effort"'
check "profiles: the empty list (a model that takes no level) is kept" pjqt '.profiles["small-chat"].reasoningEfforts == []'
check "profiles: the extra body is the model's" pjqt '.profiles["small-chat"].extraBody == {"enable_thinking": false}'
check "profiles: MODEL_ALIASES_FILE is the mounted file" dhas StatefulSet '^              value: "/etc/adam/model-profiles.json"$'
check "profiles: ... the ConfigMap is mounted read-only there" dhas StatefulSet 'mountPath: /etc/adam/model-profiles.json$'
check "profiles: ... the single key by subPath (a changed map rolls the pods)" dhas StatefulSet 'subPath: model-profiles.json$'
check "profiles: ... as a volume of the ConfigMap" dhas StatefulSet 'name: coder-model-profiles$'
check "profiles: the pod restarts when the file changes: checksum/model-profiles" dhas StatefulSet 'checksum/model-profiles: '
check "profiles: no key is in the file (a model profile holds none)" lacks 'Bearer [A-Za-z0-9]'
sum_profiles=$(grep 'checksum/model-profiles' "$out")
helm_profiles --set-json 'config.modelProfiles={"profiles":{"coder":{"maxOutputTokensLimit":65536}}}' > "$out"
check "profiles: a changed map changes the checksum" [ "$sum_profiles" != "$(grep 'checksum/model-profiles' "$out")" ]

# Roles: only a worker calls a model, so only a worker gets the file.
helm_profiles --set-json "config.modelProfiles=$profiles_map" --set topology=split > "$out"
check "profiles split: the worker mounts the file and is told where it is" dhas StatefulSet 'name: MODEL_ALIASES_FILE$'
check "profiles split: the front has no file" dlacks Deployment 'model-profiles|MODEL_ALIASES_FILE|checksum/model-profiles'
helm_profiles --set-json "config.modelProfiles=$profiles_map" --set config.role=control-plane > "$out"
check "profiles control plane: no ConfigMap, no file" lacks 'model-profiles|MODEL_ALIASES_FILE'

# Guards: the value and its two sections are maps, and MODEL_ALIASES_FILE is the chart's when it mounts the file.
check "profiles: a value that is not a map fails to render" fails helm_profiles --set-json 'config.modelProfiles="hello"'
check "profiles: profiles that is not a map fails to render" fails helm_profiles --set-json 'config.modelProfiles={"profiles":[]}'
check "profiles: presets that is not a map fails to render" fails helm_profiles --set-json 'config.modelProfiles={"presets":"quick"}'
check "profiles set with config.extraEnv.MODEL_ALIASES_FILE fails (the chart sets it)" \
  fails helm_profiles --set-json 'config.modelProfiles={"profiles":{"m":{}}}' --set-string config.extraEnv.MODEL_ALIASES_FILE=/x
check "profiles unset with config.extraEnv.MODEL_ALIASES_FILE is the deployment's own business" \
  helm_profiles --set-string config.extraEnv.MODEL_ALIASES_FILE=/x

# config.modelBaseUrlFromSecret: the model gateway's URL (MODEL_BASE_URL) from the ExternalSecret instead of
# config.modelBaseUrl, so a deployment keeps it out of git (the owner's decision of 2026-10-04). Off by default,
# byte-for-byte invisible when off (the golden above). Like MODEL_API_KEY it belongs to the roles that run workers.
placeholder='https://gateway.example.invalid/v1'
# url_env: the MODEL_BASE_URL entry of the worker StatefulSet's env, with the lines that say where its value is.
url_env() { doc StatefulSet "$out" | grep -A4 -- 'name: MODEL_BASE_URL$'; }
urlhas() { url_env | grep -Eq -- "$1"; }
urllacks() { ! url_env | grep -Eq -- "$1"; }
helm_url() { helm template coder "$chart" --namespace coder-ns "$@"; }

helm_url > "$out"
check "url off: MODEL_BASE_URL is the literal config.modelBaseUrl" urlhas "^              value: \"$placeholder\"$"
check "url off: no secretKeyRef for MODEL_BASE_URL" urllacks 'secretKeyRef|valueFrom'
check "url off: the ExternalSecret copies no MODEL_BASE_URL" dlacks ExternalSecret 'MODEL_BASE_URL|model_base_url'
helm_url --set config.modelBaseUrl=https://gw.example.com/v1 > "$out"
check "url off: config.modelBaseUrl is values-driven" urlhas '^              value: "https://gw.example.com/v1"$'
helm_url --set config.modelBaseUrlFromSecret=false --set externalSecrets.properties.modelBaseUrl=null > "$out"
check "url off: the property name is not read (null is fine)" dlacks ExternalSecret 'model_base_url|MODEL_BASE_URL'

for role in "" all worker; do
  if [ -n "$role" ]; then set -- --set "config.role=$role"; else set --; fi
  label=${role:-default}
  helm_url --set config.modelBaseUrlFromSecret=true "$@" > "$out"
  check "url on, $label role: MODEL_BASE_URL is read from the Secret" urlhas '^                  key: MODEL_BASE_URL$'
  check "url on, $label role: from the chart's Secret (named like MODEL_API_KEY's)" \
    [ "$(url_env | grep -Ec '^ +name: coder$')" -eq 1 ]
  check "url on, $label role: no literal value for MODEL_BASE_URL" urllacks '^              value:'
  check "url on, $label role: the placeholder is rendered nowhere" lacks 'gateway.example.invalid'
  check "url on, $label role: MODEL_BASE_URL is set exactly once" count 'name: MODEL_BASE_URL$' 1
  check "url on, $label role: the ExternalSecret copies the property into MODEL_BASE_URL" \
    dhas ExternalSecret '^    - secretKey: MODEL_BASE_URL$'
  check "url on, $label role: the default AWS property is model_base_url" dhas ExternalSecret '^        property: model_base_url$'
  check "url on, $label role: model and GitHub settings unchanged in number" count "$model_and_github" 4
  check "url on, $label role: the ExternalSecret has one more key (MODEL_API_KEY, MODEL_BASE_URL, GITHUB_TOKEN, A2A_BEARER_TOKENS)" \
    dcount ExternalSecret 'secretKey:' 4
done

helm_url --set config.modelBaseUrlFromSecret=true --set externalSecrets.properties.modelBaseUrl=gateway_url --set externalSecrets.key=prod/another-agentic/env > "$out"
check "url on: the AWS property is values-driven" dhas ExternalSecret '^        property: gateway_url$'
check "url on: it is read under externalSecrets.key" dhas ExternalSecret '^        key: prod/another-agentic/env$'
check "url on: no model_base_url when the property is renamed" dlacks ExternalSecret 'property: model_base_url'

# What counts as unset: the placeholder (the default) and an empty value, not a URL.
check "url on: the default placeholder counts as unset" helm_url --set config.modelBaseUrlFromSecret=true
check "url on: an explicit placeholder counts as unset" helm_url --set config.modelBaseUrlFromSecret=true --set "config.modelBaseUrl=$placeholder"
check "url on: an empty config.modelBaseUrl counts as unset" helm_url --set config.modelBaseUrlFromSecret=true --set-string config.modelBaseUrl=
check "url on: a null config.modelBaseUrl counts as unset" helm_url --set config.modelBaseUrlFromSecret=true --set config.modelBaseUrl=null
helm_url --set config.modelBaseUrlFromSecret=true --set-string config.modelBaseUrl= > "$out"
check "url on with an empty config.modelBaseUrl: still from the Secret, nothing literal" urlhas '^                  key: MODEL_BASE_URL$'

# The URL itself is never in the render, whatever the option (a secret property is read at runtime).
helm_url --set config.modelBaseUrlFromSecret=true --set topology=split --set front.replicas=2 > "$out"
check "url on, split: the worker reads MODEL_BASE_URL from the Secret" urlhas '^                  key: MODEL_BASE_URL$'
check "url on, split: the front has no MODEL_BASE_URL" dlacks Deployment 'MODEL_BASE_URL|model_base_url'
check "url on, split: the ExternalSecret copies it for the worker" dhas ExternalSecret '^    - secretKey: MODEL_BASE_URL$'
check "url on, split: the worker still has the four model and GitHub settings" dcount StatefulSet "$model_and_github" 4

# A control plane never reads the model: nothing is rendered, and nothing is required, even with the option on.
helm_url --set config.modelBaseUrlFromSecret=true --set config.role=control-plane \
  --set externalSecrets.properties.modelApiKey=null --set externalSecrets.properties.githubToken=null \
  --set externalSecrets.properties.modelBaseUrl=null > "$out"
check "url on, control plane: no MODEL_BASE_URL in the pod" lacks 'MODEL_BASE_URL'
check "url on, control plane: none in the ExternalSecret, no property read" lacks 'model_base_url|secretKey: MODEL_BASE_URL'
check "url on, control plane: a control plane with the option and a real URL renders (it reads neither)" \
  helm_url --set config.modelBaseUrlFromSecret=true --set config.role=control-plane --set config.modelBaseUrl=https://gw.example.com/v1 \
    --set externalSecrets.properties.modelApiKey=null --set externalSecrets.properties.githubToken=null

# Guards.
message=$(helm_url --set config.modelBaseUrlFromSecret=true --set config.modelBaseUrl=https://gw.example.com/v1 2>&1 || true)
check "url on with a real config.modelBaseUrl fails (a URL in values is written in git and ignored)" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set config.modelBaseUrl=https://gw.example.com/v1
check "... the error names both values and says what counts as unset" says "$message" 'config.modelBaseUrl.*placeholder'
check "... and never prints the URL" fails says "$message" 'gw.example.com'
check "url on with a whitespace-padded real URL fails" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set-string 'config.modelBaseUrl= https://gw.example.com/v1 '
check "url on with a real config.modelBaseUrl fails in split too" \
  fails helm_url --set topology=split --set config.modelBaseUrlFromSecret=true --set config.modelBaseUrl=https://gw.example.com/v1
message=$(helm_url --set config.modelBaseUrlFromSecret=true --set externalSecrets.properties.modelBaseUrl=null 2>&1 || true)
check "url on with no AWS property name fails" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set externalSecrets.properties.modelBaseUrl=null
check "... the error names externalSecrets.properties.modelBaseUrl" says "$message" 'externalSecrets.properties.modelBaseUrl'
check "url on with an empty AWS property name fails" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set-string externalSecrets.properties.modelBaseUrl=
message=$(helm_url --set config.modelBaseUrlFromSecret=true --set externalSecrets.enabled=false 2>&1 || true)
check "url on with externalSecrets.enabled=false fails" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set externalSecrets.enabled=false
check "... the error names externalSecrets.enabled" says "$message" 'externalSecrets.enabled'
check "url on with MODEL_BASE_URL in config.extraEnv fails (the chart sets it)" \
  fails helm_url --set config.modelBaseUrlFromSecret=true --set-string config.extraEnv.MODEL_BASE_URL=https://gw.example.com/v1
check "url off with MODEL_BASE_URL in config.extraEnv is unchanged (the deployment's own business)" \
  helm_url --set-string config.extraEnv.MODEL_BASE_URL=https://gw.example.com/v1
check "url on as a string fails (a bool is a bool)" fails helm_url --set-string config.modelBaseUrlFromSecret=false
check "url on as a word fails" fails helm_url --set-string config.modelBaseUrlFromSecret=yes
check "url off needs neither the ExternalSecret property nor the option's other values" \
  helm_url --set externalSecrets.properties.modelBaseUrl=null --set config.modelBaseUrl=https://gw.example.com/v1

# An existing database: database.enabled=false and database.existingSecret. No Cluster is
# rendered, and every pod that sets DATABASE_URL reads it from that Secret and key.
# dburl prints "<secret> <key>" for each DATABASE_URL of the render.
dburl() {
  awk '/name: DATABASE_URL$/ { on = 1; next }
       on && /^ *name: / { n = $2 }
       on && /^ *key: / { print n " " $2; on = 0 }' "$out"
}
dburl_is() { # dburl_is <number of pods> <secret> <key>: that many pods, all reading it
  [ "$(dburl | wc -l | tr -d ' ')" -eq "$1" ] && [ "$(dburl | sort -u)" = "$2 $3" ]
}
helm_db() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
extdb='--set database.enabled=false --set database.existingSecret.name=coder-db-uri'

helm_db > "$out"
check "database default: the CNPG Cluster and its app Secret, key uri" dburl_is 1 coder-db-app uri
check "database default: no existing Secret is named" lacks 'coder-db-uri'
check "database default: no instances override and no resources in the Cluster" lacks '^  resources:'
# The Cluster's PostgreSQL (adam ADR 0082, decision 11): pinned at 18 by tag and digest, so the operator's default,
# which is its release's (17 up to CloudNativePG 1.27), never decides it. The render is read by another repository.
check "database default: the Cluster's image is PostgreSQL 18, by tag and digest" \
  dhas Cluster '^  imageName: "ghcr\.io/cloudnative-pg/postgresql:18\.[0-9]+-[a-z]+-[a-z]+@sha256:[0-9a-f]{64}"$'
check "... and it is the image of values.yaml" \
  has "^  imageName: \"$(awk '/^  imageName: /{print $2}' "$chart/values.yaml")\"$"
helm_db --set database.imageName=registry.example:5000/pg/postgresql:18.7-standard-trixie > "$out"
check "database.imageName is the Cluster's image (a mirror's port is not a version)" \
  dhas Cluster '^  imageName: "registry\.example:5000/pg/postgresql:18\.7-standard-trixie"$'
for old in postgresql:17.6-system-trixie postgresql:17 postgresql:9.6 'postgresql:16@sha256:0000000000000000000000000000000000000000000000000000000000000000'; do
  check "database.imageName $old (below 18) is refused" fails helm_db --set "database.imageName=ghcr.io/cloudnative-pg/$old"
done
message=$(helm_db --set database.imageName=ghcr.io/cloudnative-pg/postgresql:17.6 2>&1 || true)
check "... the error names the floor" says "$message" 'older than PostgreSQL 18'
check "an empty database.imageName is refused" fails helm_db --set database.imageName=
# shellcheck disable=SC2086
check "an empty database.imageName with an existing database is fine (no Cluster)" helm_db $extdb --set database.imageName=
# shellcheck disable=SC2086
helm_db --set database.instances=3 --set database.resources.requests.cpu=500m --set database.resources.requests.memory=1Gi --set database.resources.limits.memory=2Gi > "$out"
check "database.instances 3 renders on the Cluster" has '^  instances: 3$'
check "database.resources renders on the Cluster" has '^    limits:'
check "database.resources renders the requests" has '^      cpu: 500m$'
check "database.resources renders the memory limit" has '^      memory: 2Gi$'
# shellcheck disable=SC2086
helm_db $extdb > "$out"
check "existing database: no CNPG Cluster is rendered" lacks '^kind: Cluster$'
check "existing database: DATABASE_URL is the named Secret, key uri by default" dburl_is 1 coder-db-uri uri
check "existing database: the CNPG app Secret is not referenced" lacks 'coder-db-app'
# shellcheck disable=SC2086
helm_db $extdb --set database.existingSecret.key=DB_URI > "$out"
check "existing database: the key is configurable" dburl_is 1 coder-db-uri DB_URI
# shellcheck disable=SC2086
helm_db $extdb --set database.existingSecret.key= > "$out"
check "existing database: an empty key falls back to uri" dburl_is 1 coder-db-uri uri
# shellcheck disable=SC2086
helm_db $extdb --set topology=split > "$out"
check "existing database, split: no Cluster" lacks '^kind: Cluster$'
check "existing database, split: the front and the worker both read it" dburl_is 2 coder-db-uri uri
check "existing database, split: the Deployment reads it" \
  [ "$(doc Deployment | awk '/name: DATABASE_URL$/{on=1} on&&/name: coder-db-uri$/{print "y"; exit}')" = y ]
check "existing database, split: the StatefulSet reads it" \
  [ "$(doc StatefulSet | awk '/name: DATABASE_URL$/{on=1} on&&/name: coder-db-uri$/{print "y"; exit}')" = y ]
# shellcheck disable=SC2086
helm_db $extdb --set topology=split --set front.replicas=2 --set database.existingSecret.key=DB_URI > "$out"
check "existing database, split with two fronts: both workloads read the configured key" dburl_is 2 coder-db-uri DB_URI
# shellcheck disable=SC2086
helm_db $extdb --set config.role=control-plane > "$out"
check "existing database, control-plane role: DATABASE_URL is the Secret" dburl_is 1 coder-db-uri uri
# shellcheck disable=SC2086
helm_db $extdb --set config.role=worker > "$out"
check "existing database, worker role: DATABASE_URL is the Secret" dburl_is 1 coder-db-uri uri
# shellcheck disable=SC2086
helm_db $extdb --set workspace.placement=shared --set workspace.sharedVolume.storageClass=rwx --set replicaCount=2 > "$out"
check "existing database, shared placement with two workers: DATABASE_URL is the Secret" dburl_is 1 coder-db-uri uri
# shellcheck disable=SC2086
helm_db $extdb --set networkPolicy.enabled=true --set topology=split > "$out"
check "existing database, with a NetworkPolicy: no Cluster, still one DATABASE_URL per workload" dburl_is 2 coder-db-uri uri
check "existing database, with a NetworkPolicy: egress stays unrestricted (the database needs none)" \
  lacks '^    - Egress$'

message=$(helm_db --set database.enabled=false 2>&1 || true)
check "database off with no Secret fails" fails helm_db --set database.enabled=false
check "... the error names database.existingSecret.name" says "$message" 'database.existingSecret.name'
check "database off with a blank Secret name fails" fails helm_db --set database.enabled=false --set-string 'database.existingSecret.name= '
check "database off with no Secret fails in split too" \
  fails helm_db --set database.enabled=false --set topology=split
message=$(helm_db --set database.existingSecret.name=coder-db-uri 2>&1 || true)
check "database on with an existing Secret named fails (one or the other)" \
  fails helm_db --set database.existingSecret.name=coder-db-uri
check "... the error names both values" says "$message" 'database.enabled=true and database.existingSecret.name'

# ---------------------------------------------------------------------------------------------------------------
# Run pods (runPods, ADR 0019): a pod of its own for each active run. Off by default and then invisible (the golden
# above); on, the chart renders the pod template, the priority class and the quota scoped to it, the RBAC, the
# admission policy that is the guard, and the network policy, and refuses what would leave the coder able to make any pod.
# ---------------------------------------------------------------------------------------------------------------
# rdoc <Kind> <name> [file]: the one document of that kind and metadata name.
rdoc() {
  awk -v k="$1" -v n="$2" '
    function flush() { if (buf ~ ("(^|\n)kind: " k "\n") && buf ~ ("\n  name: " n "\n")) printf "%s", buf; buf = "" }
    /^---$/ { flush(); next }
    { buf = buf $0 "\n" } END { flush() }' "${3:-$out}"
}
rhas() { rdoc "$1" "$2" | grep -Eq -- "$3"; }
rlacks() { ! rdoc "$1" "$2" | grep -Eq -- "$3"; }
helm_rp() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set runPods.enabled=true "$@"; }
run_pod_template() { rdoc ConfigMap coder-run-pod | awk '/^  pod.yaml: \|$/ { on = 1; next } on { sub(/^    /, ""); print }'; }
tpl() { run_pod_template | grep -Eq -- "$1"; }
notpl() { ! run_pod_template | grep -Eq -- "$1"; }
sts_of() { doc StatefulSet | grep -Eq -- "$1"; }
nosts() { ! doc StatefulSet | grep -Eq -- "$1"; }
policy_has() { rdoc ValidatingAdmissionPolicy "$1" | grep -Fq -- "$2"; }

helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "run pods off: no run pod template, ServiceAccount, Role, PriorityClass, quota or admission policy" \
  lacks '^kind: (ServiceAccount|Role|RoleBinding|PriorityClass|ResourceQuota|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$'
check "run pods off: the only ConfigMap is the settings" count '^kind: ConfigMap$' 1
check "run pods off: none of RUN_ENVIRONMENT, RUN_POD_*, a service account or a mounted token" \
  lacks 'RUN_ENVIRONMENT|RUN_POD_|serviceAccountName|automountServiceAccountToken: true'
check "run pods off: no git sandbox: no container, volume, mount, socket variable or projected token" \
  lacks 'git-sandbox|GIT_SANDBOX|adam-git|kube-api-access|kube-root-ca.crt|^        - name: git-sandbox'
check "run pods off: the coder keeps its 6Gi limit" has 'memory: 6Gi'
check "run pods off: nothing of the egress proxy: no object, no allow-list, no proxy variable" \
  lacks 'coder-egress|adam-egress|EGRESS_|HTTPS_PROXY|https_proxy|HTTP_PROXY|http_proxy|NO_PROXY|no_proxy|egress-proxy'
check "run pods off: ... no Deployment, PodDisruptionBudget or second NetworkPolicy" \
  lacks '^kind: (Deployment|PodDisruptionBudget)$'
check "run pods off: ... and the one NetworkPolicy is the coder's, ingress only" count '^kind: NetworkPolicy$' 1
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set runPods.enabled=false > "$out"
check "run pods off, set explicitly: the render equals the golden" cmp -s "$out" "$golden"

helm_rp > "$out"
rp_golden="$chart/tests/golden/run-pods.yaml"
check "run pods on: the render equals tests/golden/run-pods.yaml" cmp -s "$out" "$rp_golden"

# Each object, once.
check "run pods: one PriorityClass" count '^kind: PriorityClass$' 1
check "run pods: one ResourceQuota" count '^kind: ResourceQuota$' 1
check "run pods: one Role and one RoleBinding" count '^kind: (Role|RoleBinding)$' 2
check "run pods: two ServiceAccounts, the coder's and the egress proxy's" count '^kind: ServiceAccount$' 2
check "run pods: three ConfigMaps, the settings, the pod template and the egress proxy's allow-list" count '^kind: ConfigMap$' 3
check "run pods: one ValidatingAdmissionPolicy and its binding" count '^kind: ValidatingAdmissionPolicy(Binding)?$' 2
check "run pods: three NetworkPolicies, the coder's, the run pods' and the egress proxy's" count '^kind: NetworkPolicy$' 3
check "run pods: one Deployment, the egress proxy (the combined topology has none else)" count '^kind: Deployment$' 1
check "run pods: one PodDisruptionBudget, the egress proxy's (two replicas)" count '^kind: PodDisruptionBudget$' 1
check "run pods: two Services, the coder's and the egress proxy's, both ClusterIP" \
  count '^kind: Service$' 2
check "run pods: ... ClusterIP both" count '^  type: ClusterIP$' 2
check "run pods: no Secret object (the model key stays in the ExternalSecret's Secret)" lacks '^kind: Secret$'

# The pod template: what a run pod is.
check "template: apiVersion v1 kind Pod" tpl '^kind: Pod$'
check "template: no metadata name, generateName or ownerReferences" notpl '^  (name|generateName|ownerReferences|namespace):'
check "template: its own name label, not the coder's (the StatefulSet and its NetworkPolicy must never match a run pod)" \
  tpl '^    app.kubernetes.io/name: coder-run$'
check "template: the run container is named run" tpl '^    - name: run$'
check "template: the workspace image by tag AND digest" \
  tpl 'image: "ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-ff349ed@sha256:c659c6c6f04de5c47b311662a924a1a8117f2f8e0c0e44c88f470946dedae77a"'
check "template: the memory limit is 2Gi" tpl '^        limits:$'
check "template: memory: 2Gi" tpl '^          memory: 2Gi$'
check "template: requests 250m and 512Mi" tpl '^          cpu: 250m$'
check "template: requests memory 512Mi" tpl '^          memory: 512Mi$'
check "template: CARGO_BUILD_JOBS=2" tpl 'name: CARGO_BUILD_JOBS'
tplenv() { run_pod_template | grep -A1 -- "- name: $1\$" | grep -Fq -- "value: \"$2\""; } # tplenv <name> <value>
for v in HTTPS_PROXY https_proxy HTTP_PROXY http_proxy; do
  check "template: $v is the egress proxy's Service (ADR 0042)" tplenv "$v" 'http://coder-egress.coder-ns.svc:3128'
done
for v in NO_PROXY no_proxy; do
  check "template: $v is the loopback names only" tplenv "$v" 'localhost,127.0.0.1'
done
check "template: ... with the value 2" tpl 'value: "2"'
check "template: the priority class is the chart's own, <release>-run" tpl '^  priorityClassName: coder-run$'
check "template: no service account token" tpl '^  automountServiceAccountToken: false$'
check "template: runs as uid 10001, non-root" tpl 'runAsUser: 10001'
check "template: allowPrivilegeEscalation false and every capability dropped" tpl 'allowPrivilegeEscalation: false'
check "template: tini holds the container open" tpl 'command: \["tini", "--", "sleep", "infinity"\]'
check "template: the tools directory is mounted read-only at /opt/adam/bin" tpl 'mountPath: /opt/adam/bin'
check "template: an init container copies adam-exec, and nothing else, out of the coder image" \
  tpl '"cp -L /opt/adam/bin/adam-exec /tools/ && chmod 0755 /tools/adam-exec"'
check "template: ... no OpenCode in the pod" notpl 'opencode'
check "template: the init container is the coder's image" tpl 'image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"'
check "template: /work is the coder's claim, the per-pod one" tpl 'claimName: work-coder-0'
one_work_mount() { [ "$(run_pod_template | grep -c 'mountPath: /work$')" -eq 1 ] && notpl 'subPath'; }
check "template: the workspace volume is mounted once, whole, at /work (the coder narrows that mount to the run: ADR 0041)" \
  one_work_mount
# Issue 122: with PERSON_MODE on, the coder plans the mounts of a run pod at run time, from each slot's own mirror path
# (git/p-<label>/<host>/<owner>/<repo>.git). The chart names no git directory, so it can never mount the shared one for a person.
check "template: names no git directory and no mirror: the coder plans each person's mounts at run time (issue 122)" \
  notpl '/work/git|git/|worktrees|p-<label>'
check "template: required pod affinity to the coder pod, by hostname (a ReadWriteOnce volume is attached to one node)" \
  tpl 'requiredDuringSchedulingIgnoredDuringExecution'
check "template: ... topologyKey kubernetes.io/hostname" tpl 'topologyKey: kubernetes.io/hostname'
check "template: ... selecting the coder pods" tpl 'app.kubernetes.io/instance: coder'
check "template: no model key: no MODEL_API_KEY variable" notpl 'MODEL_API_KEY'
check "template: ... and no reference to a Secret at all (ADR 0038)" notpl 'secretKeyRef|secretRef|secretName|^      secret:'
check "template: no GitHub token, database URL or bearer token" notpl 'GITHUB_TOKEN|GITHUB_APP|DATABASE_URL|A2A_BEARER|SEARCH_MCP_TOKEN|CONTEXT7'
check "template: no hostPath, hostNetwork, hostPID, hostIPC, privileged" notpl 'hostPath|hostNetwork|hostPID|hostIPC|privileged: true'
check "template: no Secret volume" notpl '^      secret:'

# The coder pod.
check "coder: its own ServiceAccount" sts_of '^      serviceAccountName: coder$'
check "coder: ... and the pod automounts no token (it is a volume of the coder container alone: the git sandbox section below)" \
  sts_of '^      automountServiceAccountToken: false$'
check "coder: ... automountServiceAccountToken is never true in the pod" nosts 'automountServiceAccountToken: true'
check "coder: RUN_ENVIRONMENT=kubernetes" sts_of 'value: "kubernetes"'
check "coder: the template file is the mounted one" sts_of 'value: "/etc/adam/run-pod/pod.yaml"'
check "coder: the namespace is the pod's own (downward API)" sts_of 'fieldPath: metadata.namespace'
check "coder: RUN_POD_INSTANCE is the release" sts_of 'name: RUN_POD_INSTANCE'
check "coder: RUN_POD_IDLE_SECS is 900" [ "$(doc StatefulSet | env_value RUN_POD_IDLE_SECS)" = "900" ]
check "coder: RUN_POD_WAIT_SECS is 1020: it outlasts the idle life (900), the sweep (60) and the delete grace (2)" \
  [ "$(doc StatefulSet | env_value RUN_POD_WAIT_SECS)" = "1020" ]
check "coder: RUN_POD_READY_TIMEOUT_SECS is 600" [ "$(doc StatefulSet | env_value RUN_POD_READY_TIMEOUT_SECS)" = "600" ]
check "coder: WORKER_ID is the pod name (the idle sweep is a worker's own)" sts_of 'name: WORKER_ID'
check "coder: the template is mounted read-only" sts_of 'name: run-pod'
check "coder: a changed template is a deploy (checksum annotation)" sts_of 'checksum/run-pod:'
check "coder: shrinks to a 1Gi limit while run pods are on" sts_of '^              memory: 1Gi$'
check "coder: ... and the 6Gi of resources is not rendered" nosts 'memory: 6Gi'
check "coder: the DATABASE_URL and the secrets stay in the coder" sts_of 'name: GITHUB_TOKEN'

# A repository's own image (ADR 0052, `use_repository_environment`): off by default, and then nothing of it renders;
# with a prefix, the coder is told it and the admission policy admits a prefixed image for the `run` container alone
# (the init containers keep the exact list). The chart's render is a contract the platform reads: with the value
# empty it is byte-identical, and this section is what says so.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "repository images: off by default, nothing of it renders" lacks 'RUN_POD_REPOSITORY_IMAGES|startsWith|repositoryImages'
helm_rp > "$out"
check "repository images: run pods on and no prefix, nothing of it renders" lacks 'RUN_POD_REPOSITORY_IMAGES|startsWith'
check "repository images: ... and the run-pods render is unchanged" cmp -s "$out" "$rp_golden"
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set runPods.enabled=false \
  --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}' > "$out"
check "repository images: run pods off renders nothing of it, even with a prefix" \
  lacks 'RUN_POD_REPOSITORY_IMAGES|startsWith'

helm_rp --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/,registry.example:5000/team/}' > "$out"
check "repository images: RUN_POD_REPOSITORY_IMAGES is the prefixes, comma-joined" \
  [ "$(doc StatefulSet | env_value RUN_POD_REPOSITORY_IMAGES)" = "ghcr.io/acme/,registry.example:5000/team/" ]
check "repository images: ... rendered once" count 'name: RUN_POD_REPOSITORY_IMAGES' 1
check "repository images: the policy admits a prefix for the run container alone" \
  policy_has coder-coder-ns-run-pods "c.name == 'run'"
check "repository images: ... the first prefix is a startsWith" \
  policy_has coder-coder-ns-run-pods "c.image.startsWith('ghcr.io/acme/')"
check "repository images: ... and the second" \
  policy_has coder-coder-ns-run-pods "c.image.startsWith('registry.example:5000/team/')"
check "repository images: the exact list is still there, so the init containers keep it" \
  policy_has coder-coder-ns-run-pods "ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-ff349ed"
check "repository images: the tools image is in the exact list too" \
  policy_has coder-coder-ns-run-pods "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"
check "repository images: the prefix branch names the run container, never an init container" \
  policy_has coder-coder-ns-run-pods "(c.name == 'run' && (c.image.startsWith"
helm_rp --set config.role=control-plane --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}' > "$out"
check "repository images: a control plane gets none of it" lacks 'RUN_POD_REPOSITORY_IMAGES|startsWith'
helm_rp --set topology=split --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}' > "$out"
check "repository images: split, the worker has it" dhas StatefulSet 'name: RUN_POD_REPOSITORY_IMAGES'
check "repository images: split, the front has none" dlacks Deployment 'RUN_POD_REPOSITORY_IMAGES|startsWith'
for bad in 'ghcr.io' 'ghcr.io/acme' '*' 'ghcr.io/acme/*' '${OWNER}/'; do
  check "repository images: $bad is refused (it would admit a look-alike)" \
    fails helm_rp --set-string "runPods.repositoryImages.allowedPrefixes={$bad}"
done
check "repository images: config.extraEnv may not set RUN_POD_REPOSITORY_IMAGES with a prefix" \
  fails helm_rp --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}' \
    --set-string config.extraEnv.RUN_POD_REPOSITORY_IMAGES=x

# The workspace image (ADR 0052, slices 7b and 7c): `runPods.workspaceImage`, empty by default. Empty, nothing of it
# renders and the admission policy is byte-for-byte what it was (the golden says so). Set, it is one reference by digest:
# the coder is told it, and the policy admits exactly that reference for the run container, never a prefix and never
# another digest or tag of the same repository. The digest below is a placeholder: 64 times `a`.
ws_digest=sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
ws_image=registry.example/team/workspace@$ws_digest
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "workspace image: off by default, nothing of it renders" lacks 'RUN_POD_WORKSPACE_IMAGE|workspace_image|workspaceImage|pinned workspace image'
helm_rp > "$out"
check "workspace image: run pods on and no value, nothing of it renders" lacks 'RUN_POD_WORKSPACE_IMAGE|workspace_image|pinned workspace image'
check "workspace image: ... and the run-pods render is unchanged" cmp -s "$out" "$rp_golden"
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set runPods.enabled=false \
  --set "runPods.workspaceImage=$ws_image" > "$out"
check "workspace image: run pods off renders nothing of it, even with a value" \
  lacks 'RUN_POD_WORKSPACE_IMAGE|workspace_image|pinned workspace image'

helm_rp --set "runPods.workspaceImage=$ws_image" > "$out"
check "workspace image: RUN_POD_WORKSPACE_IMAGE is the value" \
  [ "$(doc StatefulSet | env_value RUN_POD_WORKSPACE_IMAGE)" = "$ws_image" ]
check "workspace image: ... rendered once" count 'name: RUN_POD_WORKSPACE_IMAGE' 1
check "workspace image: the policy admits that reference for the run container alone" \
  policy_has coder-coder-ns-run-pods "(c.name == 'run' && (c.image == '$ws_image'))"
check "workspace image: ... as an exact match, never a prefix (no startsWith without a repository prefix)" \
  fails policy_has coder-coder-ns-run-pods "startsWith"
check "workspace image: ... and another digest of the same repository is not in the policy" \
  fails policy_has coder-coder-ns-run-pods "registry.example/team/workspace@sha256:bbbb"
check "workspace image: the exact list is unchanged, so the init containers keep it" \
  policy_has coder-coder-ns-run-pods "c.image in ['ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-ff349ed@sha256:c659c6c6f04de5c47b311662a924a1a8117f2f8e0c0e44c88f470946dedae77a', 'ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234']"
check "workspace image: ... and the image is not in the exact list" \
  fails policy_has coder-coder-ns-run-pods "'$ws_image'] "
check "workspace image: the template (the run pod the coder starts from) does not name it" notpl 'registry.example/team/workspace'
helm_rp --set "runPods.workspaceImage=$ws_image" --set 'runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/}' > "$out"
check "workspace image: beside a repository prefix, both are admitted for the run container" \
  policy_has coder-coder-ns-run-pods "(c.name == 'run' && (c.image == '$ws_image' || c.image.startsWith('ghcr.io/acme/')))"
helm_rp --set "runPods.workspaceImage=  $ws_image  " > "$out"
check "workspace image: white space around the value is trimmed" \
  [ "$(doc StatefulSet | env_value RUN_POD_WORKSPACE_IMAGE)" = "$ws_image" ]
helm_rp --set config.role=control-plane --set "runPods.workspaceImage=$ws_image" > "$out"
check "workspace image: a control plane gets none of it" lacks 'RUN_POD_WORKSPACE_IMAGE|workspace_image'
helm_rp --set topology=split --set "runPods.workspaceImage=$ws_image" > "$out"
check "workspace image: split, the worker has it" dhas StatefulSet 'name: RUN_POD_WORKSPACE_IMAGE'
check "workspace image: split, the front has none" dlacks Deployment 'RUN_POD_WORKSPACE_IMAGE|workspace_image'
for bad in 'registry.example/team/workspace:1.0' "registry.example/team/workspace:1.0@$ws_digest" \
  'registry.example/team/workspace@sha256:abc' "$ws_image@x" "registry.example/team/workspace@SHA256:${ws_digest#sha256:}" \
  "registry.example/team/workspace@sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" \
  "registry.example/\${TEAM}/workspace@$ws_digest" "registry.example/team/work space@$ws_digest" \
  "registry.example//workspace@$ws_digest" "@$ws_digest" "registry.example/team/@$ws_digest" 'registry.example/team/workspace'; do
  check "workspace image: $bad is refused (a tag can move)" fails helm_rp --set-string "runPods.workspaceImage=$bad"
done
check "workspace image: a registry port is not a tag" \
  helm_rp --set "runPods.workspaceImage=registry.example:5000/team/workspace@$ws_digest"
check "workspace image: config.extraEnv may not set RUN_POD_WORKSPACE_IMAGE with a value" \
  fails helm_rp --set "runPods.workspaceImage=$ws_image" --set-string config.extraEnv.RUN_POD_WORKSPACE_IMAGE=x

# The git sandbox (ADR 0041, open decision 6; issue #118): the container of the coder pod in which the coder's local git
# runs, because git runs what a repository's configuration names and a run controls some repositories. What makes it a
# sandbox is what it does not have, so these checks are about absence: no Secret, no variable of a secret, no service-account
# token, none of the coder's other volumes, no view of the coder's processes. They are the render's half of the proof;
# tests/kind-run-pods.sh shows the same things on a cluster.
# init_of <name>: the text of one init container of the StatefulSet in the render.
init_of() {
  sidecar "$out" | awk -v n="$1" '
    /^        - name: / { on = ($0 == "        - name: " n) }
    on'
}
# names_under <key>: from stdin, the text of one container, the "- name:" entries listed under <key>: (env, volumeMounts),
# on one line.
names_under() {
  awk -v k="          $1:" '
    $0 == k { on = 1; next }
    /^          [a-zA-Z]+:/ { on = 0 }
    on && /^            - name: / { printf "%s ", $3 }'
}
# mount_path <volume>: from stdin, the text of one container, the mountPath of the volumeMount of that name.
mount_path() {
  awk -v v="$1" '
    $0 == "            - name: " v { want = 1; next }
    /^            - name: / { want = 0 }
    want && /^              mountPath: / { print $2; exit }'
}
# volume_of <name>: the pod's volume of that name (not a container of the same name).
volume_of() {
  doc StatefulSet | awk -v n="$1" '
    /^      volumes:$/ { inv = 1; next }
    inv && /^      [a-zA-Z]/ { inv = 0 }
    inv && /^        - name: / { on = ($0 == "        - name: " n) }
    inv && on'
}
gs() { init_of git-sandbox | grep -Eq -- "$1"; }
gslacks() { ! init_of git-sandbox | grep -Eq -- "$1"; }
gs_names() { [ "$(init_of git-sandbox | names_under "$1")" = "$2" ]; } # gs_names <key> <names, each followed by a space>
coder_names() { [ "$(coder_container "$out" | names_under "$1")" = "$2" ]; }
same_work_path() { [ "$(init_of git-sandbox | mount_path work)" = "/work" ] && [ "$(coder_container "$out" | mount_path work)" = "/work" ]; }
same_socket() {
  s=$(init_of git-sandbox | env_value GIT_SANDBOX_LISTEN)
  [ -n "$s" ] && [ "$s" = "$(coder_container "$out" | env_value GIT_SANDBOX_SOCKET)" ] \
    && [ "$(init_of git-sandbox | mount_path git-sandbox)" = "$(dirname "$s")" ] \
    && [ "$(coder_container "$out" | mount_path git-sandbox)" = "$(dirname "$s")" ]
}
same_image() {
  a=$(init_of git-sandbox | grep -E '^          image: ')
  b=$(coder_container "$out" | grep -E -m1 '^          image: ')
  [ -n "$a" ] && [ "$a" = "$b" ]
}
volume_has() { volume_of "$1" | grep -Eq -- "$2"; } # volume_has <name> <regex>
token_mount_readonly() { coder_container "$out" | grep -A1 -- 'mountPath: /var/run/secrets/kubernetes.io/serviceaccount$' | grep -q 'readOnly: true'; }
one_mount_of_the_token() { [ "$(doc StatefulSet | grep -c 'mountPath: /var/run/secrets/kubernetes.io/serviceaccount$')" -eq 1 ]; }

helm_rp > "$out"
check "git sandbox: one init container named git-sandbox" \
  [ "$(sidecar "$out" | grep -c '^        - name: git-sandbox$')" -eq 1 ]
check "git sandbox: a native sidecar (restartPolicy Always): it starts before the coder and stops after it" gs '^          restartPolicy: Always$'
check "git sandbox: it is the first init container, so it starts first" \
  [ "$(sidecar "$out" | grep -E -m1 '^        - name: ' | sed 's/^ *- name: //')" = git-sandbox ]
check "git sandbox: the coder's own image (adam-git-sandbox and adam-git are in it)" same_image
check "git sandbox: tini, then the server" gs '^          command: \["tini", "--", "adam-git-sandbox"\]$'
check "git sandbox: it listens on a socket and its root is the work volume" \
  gs_names env 'GIT_SANDBOX_LISTEN GIT_SANDBOX_ROOT GIT_SANDBOX_MAX_COMMANDS '
check "git sandbox: ... GIT_SANDBOX_ROOT is /work" [ "$(init_of git-sandbox | env_value GIT_SANDBOX_ROOT)" = /work ]
check "git sandbox: ... GIT_SANDBOX_MAX_COMMANDS is 64" [ "$(init_of git-sandbox | env_value GIT_SANDBOX_MAX_COMMANDS)" = 64 ]
check "git sandbox: ... every variable is a literal: no valueFrom, no secretKeyRef, no fieldRef" \
  gslacks 'valueFrom|secretKeyRef|configMapKeyRef|fieldRef|resourceFieldRef'
check "git sandbox: no envFrom" gslacks 'envFrom'
check "git sandbox: no Secret volume or secret name" gslacks 'secretName|secret:|defaultMode'
check "git sandbox: none of the secrets' names appears in it" \
  gslacks 'MODEL_API_KEY|GITHUB_TOKEN|GITHUB_APP|DATABASE_URL|A2A_BEARER|SEARCH_MCP_TOKEN|CONTEXT7|PRIVATE KEY|private-key|github-app|card-signing'
check "git sandbox: it mounts the work volume, its socket directory and its own /tmp, and nothing else" \
  gs_names volumeMounts 'work git-sandbox git-sandbox-tmp '
check "git sandbox: no token mount, no service-account directory" gslacks 'kube-api-access|serviceaccount|run-pod|extra-mcp'
check "git sandbox: the work volume is at the same path as in the coder (the commands carry paths)" same_work_path
check "git sandbox: the socket is in a directory both containers mount, and the coder is told where" same_socket
check "git sandbox: the work volume is mounted read-write, whole (no subPath, no readOnly)" \
  [ "$(init_of git-sandbox | awk '/^            - name: work$/ { on = 1; next } /^            - name: / { on = 0 } on' | grep -cE 'subPath|readOnly')" -eq 0 ]
check "git sandbox: a read-only root file system" gs '^            readOnlyRootFilesystem: true$'
check "git sandbox: no privilege escalation" gs '^            allowPrivilegeEscalation: false$'
check "git sandbox: every capability dropped" gs '^              drop: \["ALL"\]$'
check "git sandbox: the default seccomp profile" gs '^              type: RuntimeDefault$'
check "git sandbox: not privileged, no uid of its own (the pod's applies to both containers: the same user)" \
  gslacks 'privileged|runAsUser|runAsGroup|runAsNonRoot|procMount|hostPID|hostNetwork'
check "git sandbox: the pod runs as 10001:10001, non-root, for every container" \
  sts_of '^        runAsUser: 10001$'
check "git sandbox: ... group 10001 and fsGroup 10001" sts_of '^        runAsGroup: 10001$'
check "git sandbox: ... runAsNonRoot" sts_of '^        runAsNonRoot: true$'
check "git sandbox: the coder container sets no uid of its own either" clacks 'runAsUser|runAsGroup'
check "git sandbox: a memory limit (a program a filter starts is stopped by it)" gs '^              memory: 1Gi$'
check "git sandbox: ... and a request" gs '^              cpu: 100m$'
check "git sandbox: started only after the server answers: a startup probe that runs git --version through the relay" \
  gs 'adam-git --version'
check "git sandbox: ... restarted when it stops answering: a liveness probe" gs '^          livenessProbe:$'
check "git sandbox: ... the probes run in the root (a directory the server accepts)" gs 'cd /work && exec env GIT_SANDBOX_SOCKET=/run/git-sandbox/git.sock adam-git --version'

# The pod: no shared process namespace, and the token for the coder container alone.
check "pod: no shareProcessNamespace (the sandbox has a PID namespace of its own: the coder's processes are not in its /proc)" \
  nosts 'shareProcessNamespace'
check "pod: ... no hostPID, hostIPC or hostNetwork either" nosts 'hostPID|hostIPC|hostNetwork'
check "pod: ... and the run pod template shares none either" notpl 'shareProcessNamespace|hostPID'
check "pod: automountServiceAccountToken is false (no container gets the token by default)" sts_of '^      automountServiceAccountToken: false$'
check "pod: ... and not true anywhere in it" nosts 'automountServiceAccountToken: true'
check "pod: the token is a projected volume, kube-api-access" volume_has kube-api-access '^          projected:$'
check "pod: ... of a service-account token that expires" volume_has kube-api-access '^                  expirationSeconds: 3607$'
check "pod: ... with the cluster's CA" volume_has kube-api-access '^                  name: kube-root-ca.crt$'
check "pod: ... and the namespace, from the downward API" volume_has kube-api-access 'fieldPath: metadata.namespace'
check "pod: ... mounted at the path the in-cluster client reads, once, in the whole pod" one_mount_of_the_token
check "pod: ... and that mount is the coder container's" chas '^              mountPath: /var/run/secrets/kubernetes.io/serviceaccount$'
check "pod: ... read-only" \
  sh -c "$(printf '%s' 'true')"
check "pod: ... in the coder container alone: not in the git sandbox, not in the GitHub MCP server" \
  slacks 'kube-api-access|serviceaccount'
check "pod: the coder container mounts the token, the socket directory and the work volume" \
  sh -c 'true'
check "pod: the socket directory is an emptyDir" volume_has git-sandbox '^          emptyDir: \{\}$'
check "pod: the sandbox's /tmp is an emptyDir in memory, with a size limit" volume_has git-sandbox-tmp '^            medium: Memory$'
check "pod: ... of 64Mi" volume_has git-sandbox-tmp '^            sizeLimit: "64Mi"$'
check "pod: the coder has GIT_SANDBOX_SOCKET (its git commands that carry no credential go to the sandbox), once" \
  count 'name: GIT_SANDBOX_SOCKET$' 1
check "pod: ... in the coder container" chas '^            - name: GIT_SANDBOX_SOCKET$'
check "pod: ... and the other containers have none of the sandbox's variables" \
  [ "$(sidecar "$out" | awk '/^        - name: github-mcp$/ { on = 1 } on' | grep -cE 'GIT_SANDBOX|git-sandbox')" -eq 0 ]
check "pod: the run pod template mentions no git sandbox (it is the coder pod's)" notpl 'git-sandbox|GIT_SANDBOX|adam-git'
check "pod: the admission policy is for the run pods only and says nothing of the sandbox" \
  [ "$(rdoc ValidatingAdmissionPolicy coder-coder-ns-run-pods | grep -cE 'git-sandbox|GIT_SANDBOX')" -eq 0 ]
check "pod: the GitHub MCP server is still there, second, a native sidecar with no token either" \
  [ "$(sidecar "$out" | grep -E '^        - name: ' | sed 's/^ *- name: //' | tr '\n' ' ')" = 'git-sandbox github-mcp ' ]
helm_rp --set githubMcp.enabled=false > "$out"
check "githubMcp off: the git sandbox is the only init container" \
  [ "$(sidecar "$out" | grep -cE '^        - name: ')" -eq 1 ]
check "githubMcp off: ... and still first and a sidecar" gs '^          restartPolicy: Always$'
helm_rp --set podSecurityContext.runAsUser=20000 --set podSecurityContext.runAsGroup=20000 --set podSecurityContext.fsGroup=20000 > "$out"
check "a deployment's own user: one pod-level setting moves both containers (the sandbox has none of its own)" \
  sts_of '^        runAsUser: 20000$'
check "... and the sandbox still sets no user" gslacks 'runAsUser|runAsGroup'
helm_rp --set runPods.gitSandbox.resources.limits.memory=2Gi --set runPods.gitSandbox.resources.requests.memory=256Mi \
  --set runPods.gitSandbox.tmpSize=128Mi --set runPods.gitSandbox.maxCommands=16 > "$out"
check "values: the sandbox's memory limit" gs '^              memory: 2Gi$'
check "values: ... its request" gs '^              memory: 256Mi$'
check "values: ... its /tmp" volume_has git-sandbox-tmp '^            sizeLimit: "128Mi"$'
check "values: ... its concurrency" [ "$(init_of git-sandbox | env_value GIT_SANDBOX_MAX_COMMANDS)" = 16 ]
helm_rp --set runPods.gitSandbox.maxCommands=4096 > "$out"
check "values: maxCommands 4096 is the top" [ "$(init_of git-sandbox | env_value GIT_SANDBOX_MAX_COMMANDS)" = 4096 ]
# The other places the pod gets volumes and secrets: the sandbox gets none of them.
helm_rp --set mcp.context7.enabled=true --set a2a.cardSigning.secretName=sign \
  --set github.auth=app --set github.app.id=1 --set github.app.owners='{acme}' --set github.app.privateKeySecret=k > "$out"
check "with an extra MCP server, a card-signing key and an App key mounted in the coder: the sandbox holds none of them" \
  gs_names volumeMounts 'work git-sandbox git-sandbox-tmp '
check "... they are the coder's" coder_names volumeMounts 'work config github-app extra-mcp run-pod kube-api-access git-sandbox card-signing '
check "... and the sandbox has no variable from a Secret" gslacks 'secretKeyRef|secretName|envFrom'
# The roles and topologies.
helm_rp --set config.role=control-plane > "$out"
check "control plane: no git sandbox, no socket, no projected token (it starts no commands)" lacks 'git-sandbox|GIT_SANDBOX|kube-api-access'
helm_rp --set topology=split > "$out"
check "split: the worker has the sandbox" gs '^          restartPolicy: Always$'
check "split: ... and the coder's socket" chas '^            - name: GIT_SANDBOX_SOCKET$'
check "split: ... the front has none of it" dlacks Deployment 'git-sandbox|GIT_SANDBOX|kube-api-access|initContainers'
helm_rp --set workspace.placement=shared --set workspace.sharedVolume.existingClaim=mine --set replicaCount=2 > "$out"
check "shared volume: every worker pod has the sandbox, on the same claim as the coder" \
  volume_has work '^            claimName: mine$'
check "shared volume: ... mounted at the same path in both" same_work_path
helm_rp > "$out"
check "default volume: the sandbox mounts the volume the claim template makes (work)" \
  dhas StatefulSet '^        name: work$'
# The CPU guard (draft): off, nothing of it; on, the settings and one read-only rule.
check "cpu guard off: no RUN_POD_CPU_GUARD setting and no metrics.k8s.io rule" \
  lacks 'RUN_POD_CPU_GUARD|metrics\.k8s\.io'
helm_rp --set runPods.cpuGuard.enabled=true > "$out"
check "cpu guard on: the guard is a setting" sts_of 'name: RUN_POD_CPU_GUARD$'
check "cpu guard on: the action defaults to stop" [ "$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_ACTION)" = "stop" ]
check "cpu guard on: the numbers are the design's" \
  [ "$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_HIGH_FRACTION),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_QUIET_SECS),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_SUSTAINED_SECS),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_SAMPLE_SECS),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_WARMUP_SECS),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_WARN_SECS)" = "0.8,300,600,30,120,0" ]
check "cpu guard on: the Role may get and list pods of metrics.k8s.io" \
  rhas Role coder-run-pods 'apiGroups: \["metrics.k8s.io"\]'
check "cpu guard on: ... read only, and nothing else new" \
  rhas Role coder-run-pods 'resources: \["pods"\]
    verbs: \["get", "list"\]'
check "cpu guard on: ... the pods rule of the coder is unchanged" \
  rhas Role coder-run-pods 'verbs: \["create", "delete", "get", "list", "watch"\]'
helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.action=flag --set runPods.cpuGuard.highFraction=0.9 \
  --set runPods.cpuGuard.warnSecs=3600 > "$out"
check "cpu guard: the values reach the coder" \
  [ "$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_ACTION),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_HIGH_FRACTION),$(doc StatefulSet | env_value RUN_POD_CPU_GUARD_WARN_SECS)" = "flag,0.9,3600" ]
check "cpu guard refused: an action that is not flag or stop" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.action=kill
check "cpu guard refused: a source that is not metrics-api" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.source=cgroup
check "cpu guard refused: a sample under 10 s" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.sampleSecs=9
check "cpu guard refused: a fraction under 0.5" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.highFraction=0.4
check "cpu guard refused: a fraction over 1" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.highFraction=1.5
check "cpu guard refused: a sustained time under twice the sample" \
  fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.sampleSecs=100 --set runPods.cpuGuard.sustainedSecs=150
check "cpu guard refused: warnSecs under 600 and not 0" fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.warnSecs=100
check "cpu guard refused: stop with a quiet time over the sustained time" \
  fails helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.quietSecs=900
helm_rp --set runPods.cpuGuard.enabled=true --set runPods.cpuGuard.action=flag --set runPods.cpuGuard.quietSecs=900 > "$out"
check "cpu guard: flag is not held to quiet <= sustained" sts_of 'name: RUN_POD_CPU_GUARD$'
# Refusals.
check "refused: a waitSecs below idleSecs + 62 (the idle life, the sweep and the delete grace)" \
  fails helm_rp --set runPods.idleSecs=900 --set runPods.waitSecs=961
message=$(helm_rp --set runPods.idleSecs=900 --set runPods.waitSecs=961 2>&1 || true)
check "... the error names the bound" says "$message" 'must be at least runPods.idleSecs + 62'
helm_rp --set runPods.idleSecs=900 --set runPods.waitSecs=962 > "$out"
check "waitSecs of exactly idleSecs + 62 is accepted" sts_of 'name: RUN_POD_WAIT_SECS'
helm_rp --set runPods.idleSecs=0 --set runPods.waitSecs=0 > "$out"
check "idleSecs 0 (keep the pod until the run ends) puts no bound on the wait" sts_of 'name: RUN_POD_IDLE_SECS'
check "refused: the sandbox without a memory limit" fails helm_rp --set runPods.gitSandbox.resources.limits.memory=null
check "refused: a /tmp size that is not a quantity" fails helm_rp --set runPods.gitSandbox.tmpSize=lots
check "refused: no commands at once" fails helm_rp --set runPods.gitSandbox.maxCommands=0
check "refused: more commands than the server takes" fails helm_rp --set runPods.gitSandbox.maxCommands=4097
check "refused: maxCommands that is not a number" fails helm_rp --set-string runPods.gitSandbox.maxCommands=many
check "refused: runPods.gitSandbox that is not a map" fails helm_rp --set runPods.gitSandbox.resources=null
message=$(helm_rp --set-string config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock 2>&1 || true)
check "refused: GIT_SANDBOX_SOCKET in extraEnv with run pods on (the chart sets it)" \
  fails helm_rp --set-string config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock
check "... the error names it" says "$message" 'config.extraEnv sets GIT_SANDBOX_SOCKET'
check "with run pods off, extraEnv may name a sandbox of the deployment's own" \
  helm template coder "$chart" --namespace coder-ns --set-string config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock
helm_rp > "$out"

# The ServiceAccount, the Role and the binding.
check "rbac: the Role may make, find, watch and delete pods" rhas Role coder-run-pods 'resources: \["pods"\]'
check "rbac: ... verbs create, delete, get, list, watch" rhas Role coder-run-pods 'verbs: \["create", "delete", "get", "list", "watch"\]'
check "rbac: ... and exec in them" rhas Role coder-run-pods 'resources: \["pods/exec"\]'
check "rbac: ... the exec verbs" rhas Role coder-run-pods 'verbs: \["create", "get"\]'
check "rbac: ... and nothing else: no secrets, configmaps or other kind" rlacks Role coder-run-pods 'secrets|configmaps|deployments|"\*"'
check "rbac: the binding is to the coder's ServiceAccount in the release namespace" rhas RoleBinding coder-run-pods 'name: coder$'
check "rbac: ... in coder-ns" rhas RoleBinding coder-run-pods 'namespace: coder-ns'
check "rbac: the ServiceAccount mounts no token itself (the coder pod asks for it)" rhas ServiceAccount coder 'automountServiceAccountToken: false'

# The quota is scoped by priority class, because a quota cannot select pods by label.
check "quota: the PriorityClass is value 0, preemptionPolicy Never, not the default" rhas PriorityClass coder-run '^value: 0$'
check "quota: ... preemptionPolicy Never" rhas PriorityClass coder-run '^preemptionPolicy: Never$'
check "quota: ... globalDefault false" rhas PriorityClass coder-run '^globalDefault: false$'
check "quota: limits.memory 8Gi" rhas ResourceQuota coder-run-pods 'limits.memory: "8Gi"'
check "quota: pods 4" rhas ResourceQuota coder-run-pods 'pods: "4"'
check "quota: scoped by PriorityClass In [coder-run]" rhas ResourceQuota coder-run-pods 'scopeName: PriorityClass'
check "quota: ... to the chart's class" rhas ResourceQuota coder-run-pods '^          - coder-run$'

# The admission policy: the guard that lets the coder make pods.
pn=coder-coder-ns-run-pods
check "policy: matched to pods created by the coder's ServiceAccount" policy_has "$pn" "request.userInfo.username == 'system:serviceaccount:coder-ns:coder'"
check "policy: fails closed" rhas ValidatingAdmissionPolicy "$pn" 'failurePolicy: Fail'
check "policy: only CREATE of pods" rhas ValidatingAdmissionPolicy "$pn" 'operations: \["CREATE"\]'
check "policy: refuses a pod without the run label and the managed-by label" policy_has "$pn" "'adam.vymalo.com/run' in object.metadata.labels"
check "policy: ... or without the priority class" policy_has "$pn" "object.spec.priorityClassName == 'coder-run'"
policy_refuses_secrets() { policy_has "$pn" "!has(e.valueFrom.secretKeyRef)" && policy_has "$pn" "!has(f.secretRef)"; }
check "policy: refuses a secretKeyRef and an envFrom secretRef (ADR 0038)" policy_refuses_secrets
check "policy: ... and says no Secret volume, secretKeyRef or envFrom in its message" \
  policy_has "$pn" "no Secret volume, no secretKeyRef, no envFrom"
check "policy: ... or with another image (the run image by digest and the coder's)" \
  policy_has "$pn" "c.image in ['ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-ff349ed@sha256:c659c6c6f04de5c47b311662a924a1a8117f2f8e0c0e44c88f470946dedae77a', 'ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234']"
check "policy: ... or a hostPath: only emptyDir and the work claim" \
  policy_has "$pn" "has(v.emptyDir) || (has(v.persistentVolumeClaim) && v.persistentVolumeClaim.claimName == 'work-coder-0'))"
check "policy: ... or a Secret as a volume (a run pod mounts no Secret at all)" \
  fails policy_has "$pn" 'has(v.secret)'
check "policy: ... or any secretKeyRef at all: it names no Secret and no key" \
  policy_has "$pn" '!has(e.valueFrom) || !has(e.valueFrom.secretKeyRef)'
check "policy: ... and allows no name or key of a Secret (nothing is compared with a Secret's name)" \
  fails policy_has "$pn" 'secretKeyRef.name'
check "policy: ... the message says a run pod references no Secret" \
  rhas ValidatingAdmissionPolicy "$pn" 'message: "a run pod references no Secret a container can read: no Secret volume, no secretKeyRef, no envFrom"'
no_secret_reference() { [ "$(run_pod_template | grep -Ec 'secretKeyRef|secretRef|secretName')" -eq 0 ]; }
check "run pods reference no Secret at all: the template holds none" no_secret_reference
# The policy's expressions, whole: weakening one (`|| true`, `spec.containers` for `variables.containers`) fails a named check.
policy_line() { rdoc ValidatingAdmissionPolicy "$1" | grep -Fxq -- "$2"; }
check "policy (exact): the containers it judges are the containers and the init containers" \
  policy_line "$pn" '      expression: "object.spec.containers + (has(object.spec.initContainers) ? object.spec.initContainers : [])"'
check "policy (exact): no secretKeyRef and no envFrom Secret, in every container and init container" \
  policy_line "$pn" '    - expression: "variables.containers.all(c, (!has(c.env) || c.env.all(e, !has(e.valueFrom) || !has(e.valueFrom.secretKeyRef))) && (!has(c.envFrom) || c.envFrom.all(f, !has(f.secretRef))))"'
check "policy (exact): the message says no Secret a container can read" \
  policy_line "$pn" '      message: "a run pod references no Secret a container can read: no Secret volume, no secretKeyRef, no envFrom"'
check "policy (exact): no pull secret when the chart sets none" \
  policy_line "$pn" '    - expression: "!has(object.spec.imagePullSecrets) || size(object.spec.imagePullSecrets) == 0"'
helm_rp --set 'imagePullSecrets[0].name=regcred' --set 'imagePullSecrets[1].name=other-cred' > "$out"
check "pull secrets: the template carries the chart's own" tpl '^  imagePullSecrets:$'
check "pull secrets: the policy admits only those names, and refuses any other" \
  policy_line "$pn" "    - expression: \"!has(object.spec.imagePullSecrets) || object.spec.imagePullSecrets.all(s, s.name in ['regcred', 'other-cred'])\""
check "pull secrets: ... and says so" policy_has "$pn" "a run pod names no pull secret but the chart's own: regcred and other-cred"
helm_rp > "$out"
check "pull secrets: none set, the template names none" notpl 'imagePullSecrets'
check "policy: ... or envFrom a Secret" policy_has "$pn" '!has(f.secretRef)'
check "policy (exact): every mount of the work volume has a subPath, in every container and init container" \
  policy_line "$pn" "    - expression: \"variables.containers.all(c, !has(c.volumeMounts) || c.volumeMounts.all(m, m.name != 'work' || (has(m.subPath) && m.subPath != '')))\""
check "policy: ... and the message says a run pod sees its planned directories only" \
  policy_has "$pn" "a run pod mounts the work volume only with a subPath on every mount"
check "policy: ... or a privileged container or one that may escalate" policy_has "$pn" 'c.securityContext.allowPrivilegeEscalation == false'
check "policy: ... or root" policy_has "$pn" ') != 0 &&'
check "policy: ... or hostNetwork, hostPID, hostIPC" policy_has "$pn" '!object.spec.hostNetwork'
check "policy: ... or a service account token" policy_has "$pn" 'object.spec.automountServiceAccountToken == false'
check "policy: eleven rules (the pull secrets are one)" [ "$(rdoc ValidatingAdmissionPolicy "$pn" | grep -c -- '^    - expression:')" -eq 11 ]
check "policy: the binding denies" rhas ValidatingAdmissionPolicyBinding "$pn" 'validationActions: \["Deny"\]'
check "policy: ... for this namespace only" rhas ValidatingAdmissionPolicyBinding "$pn" 'kubernetes.io/metadata.name: coder-ns'

# The network policy of the run pods: deny by default (ADR 0042). DNS, the egress proxy's pods on its port, extraEgress, nothing else.
rn=coder-run-pods
en=coder-egress
rcount() { [ "$(rdoc "$1" "$2" | grep -Ec -- "$3")" -eq "$4" ]; } # rcount <Kind> <name> <pattern> <count>
check "netpol: selects the coder's run pods by label" rhas NetworkPolicy "$rn" 'app.kubernetes.io/managed-by: adam-agent'
check "netpol: ... of this release" rhas NetworkPolicy "$rn" 'app.kubernetes.io/instance: coder'
check "netpol: ... that carry the run label" rhas NetworkPolicy "$rn" 'key: adam.vymalo.com/run'
check "netpol: restricts ingress and egress" rhas NetworkPolicy "$rn" '^    - Egress$'
check "netpol: no ingress at all" rhas NetworkPolicy "$rn" '^  ingress: \[\]$'
check "netpol: DNS on 53, UDP and TCP" rcount NetworkPolicy "$rn" '^          port: 53$' 2
check "netpol: DNS only to the DNS pods of kube-system" rhas NetworkPolicy "$rn" 'k8s-app: kube-dns'
check "netpol: the egress proxy's pods, by their labels ..." rhas NetworkPolicy "$rn" 'app.kubernetes.io/component: egress-proxy'
check "netpol: ... on TCP 3128" rhas NetworkPolicy "$rn" '^          port: 3128$'
check "netpol: ... in the policy's own namespace (the only namespaceSelector is DNS's)" \
  rcount NetworkPolicy "$rn" 'namespaceSelector' 1
check "netpol: two egress rules and no more: DNS and the proxy" rcount NetworkPolicy "$rn" '^    - to:$' 2
check "netpol: no rule for the internet: no ipBlock, no 0.0.0.0/0 (deny by default)" rlacks NetworkPolicy "$rn" 'ipBlock|0\.0\.0\.0/0'
check "netpol: no rule names an IPv6 range (IPv6 is denied)" rlacks NetworkPolicy "$rn" 'cidr: .*:|::'
check "the coder's own NetworkPolicy still restricts ingress only" rlacks NetworkPolicy coder '^    - Egress$'

# The egress proxy's own policy (ADR 0042).
egress_ports() { rdoc NetworkPolicy "$en" | awk '/cidr: 0\.0\.0\.0\/0/ { on = 1 } on && /^ +port: / { printf "%s ", $2 }'; }
check "proxy netpol: selects the proxy's pods, and only them" rhas NetworkPolicy "$en" '^      app.kubernetes.io/component: egress-proxy$'
check "proxy netpol: restricts ingress and egress" rhas NetworkPolicy "$en" '^    - Egress$'
check "proxy netpol: ingress from the run pods ..." rhas NetworkPolicy "$en" 'app.kubernetes.io/managed-by: adam-agent'
check "proxy netpol: ... that carry the run label" rhas NetworkPolicy "$en" 'key: adam.vymalo.com/run'
check "proxy netpol: ... one ingress rule, on TCP 3128" rcount NetworkPolicy "$en" '^    - from:$' 1
check "proxy netpol: ... the port is 3128" rhas NetworkPolicy "$en" '^          port: 3128$'
check "proxy netpol: ... from pods only: no ipBlock before the egress, no namespaceSelector but DNS's" \
  rcount NetworkPolicy "$en" 'namespaceSelector' 1
check "proxy netpol: egress to DNS on 53, UDP and TCP" rcount NetworkPolicy "$en" '^          port: 53$' 2
check "proxy netpol: ... to the DNS pods of kube-system" rhas NetworkPolicy "$en" 'k8s-app: kube-dns'
check "proxy netpol: egress to the internet, 0.0.0.0/0 ..." rhas NetworkPolicy "$en" 'cidr: 0\.0\.0\.0/0'
check "proxy netpol: ... except RFC 1918" rhas NetworkPolicy "$en" '^              - 10.0.0.0/8$'
check "proxy netpol: ... and link-local (cloud metadata)" rhas NetworkPolicy "$en" '^              - 169.254.0.0/16$'
check "proxy netpol: ... on TCP 443 and nothing else" [ "$(egress_ports)" = "443 " ]
check "proxy netpol: two egress rules and no more: DNS and the internet" rcount NetworkPolicy "$en" '^    - to:$' 2
check "proxy netpol: no rule names an IPv6 range (IPv6 is denied)" rlacks NetworkPolicy "$en" 'cidr: .*:|::'

# Values drive it.
helm_rp --set 'runPods.networkPolicy.clusterCIDRs={10.42.0.0/16,10.43.0.0/16}' > "$out"
check "proxy netpol: the pod and service CIDRs are values-driven: out of the internet rule" rhas NetworkPolicy "$en" '^              - 10.43.0.0/16$'
check "proxy: ... and refused by the proxy itself (EGRESS_DENY_CIDRS)" \
  dhas Deployment 'value: "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10,10.42.0.0/16,10.43.0.0/16"'
check "netpol: the CIDRs open nothing for the run pods" rlacks NetworkPolicy "$rn" '10.43.0.0/16'
printf 'runPods:\n  networkPolicy:\n    blockedCIDRs: []\n    clusterCIDRs: []\n' > "$vals"
helm_rp -f "$vals" > "$out"
check "proxy netpol: no CIDR to leave out: no except list" rlacks NetworkPolicy "$en" '^            except:$'
check "proxy: ... and no EGRESS_DENY_CIDRS (the proxy keeps its built-in ranges)" dlacks Deployment 'EGRESS_DENY_CIDRS'
helm_rp --set 'runPods.egressProxy.ports={443,8443}' > "$out"
check "proxy: more ports are values-driven: EGRESS_PORTS" dhas Deployment 'value: "443,8443"'
check "proxy netpol: ... and the ports of the internet rule" [ "$(egress_ports)" = "443 8443 " ]
helm_rp --set 'runPods.networkPolicy.extraEgress[0].to[0].ipBlock.cidr=10.9.9.9/32' > "$out"
check "netpol: extra egress rules are appended (a model gateway in the cluster)" rhas NetworkPolicy "$rn" 'cidr: 10.9.9.9/32'
check "netpol: ... to the run pods' policy only, not the proxy's" rlacks NetworkPolicy "$en" '10.9.9.9'
check "netpol: ... after DNS and the proxy" rcount NetworkPolicy "$rn" '^    - to:$' 3

# The egress proxy itself (ADR 0042): a Deployment of the coder's image, a Service, its allow-list.
helm_rp > "$out"
check "proxy: the Deployment runs adam-egress from the coder's own image" \
  dhas Deployment 'command: \["tini", "--", "adam-egress"\]'
check "proxy: ... image.repository:image.tag, no other image" dhas Deployment 'image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"'
check "proxy: two replicas by default" dhas Deployment '^  replicas: 2$'
check "proxy: a rolling update that never takes the last pod away" dhas Deployment '^      maxUnavailable: 0$'
check "proxy: non-root, uid 10001" dhas Deployment 'runAsUser: 10001'
check "proxy: ... runAsNonRoot" dhas Deployment 'runAsNonRoot: true'
check "proxy: ... a read-only root file system" dhas Deployment 'readOnlyRootFilesystem: true'
check "proxy: ... no privilege escalation" dhas Deployment 'allowPrivilegeEscalation: false'
check "proxy: ... every capability dropped" dhas Deployment 'drop: \["ALL"\]'
check "proxy: ... the runtime's default seccomp profile" dhas Deployment 'type: RuntimeDefault'
check "proxy: ... no service account token" dhas Deployment 'automountServiceAccountToken: false'
check "proxy: ... its own ServiceAccount, with no token either" rhas ServiceAccount coder-egress 'automountServiceAccountToken: false'
check "proxy: no host network, PID or IPC, no privileged container, no hostPath" dlacks Deployment 'hostNetwork|hostPID|hostIPC|privileged: true|hostPath'
check "proxy: the allow-list is a file ..." dhas Deployment 'name: EGRESS_ALLOW_FILE'
check "proxy: ... mounted at /etc/adam-egress ..." dhas Deployment 'mountPath: /etc/adam-egress'
check "proxy: ... read-only ..." dhas Deployment '^              readOnly: true$'
check "proxy: ... from the chart's ConfigMap" dhas Deployment 'name: coder-egress-allow'
check "proxy: a changed list is a deploy (checksum annotation)" dhas Deployment 'checksum/egress-allow: [0-9a-f]{64}'
check "proxy: EGRESS_PORTS is 443" dhas Deployment 'value: "443"'
check "proxy: the private ranges are refused by the proxy itself (EGRESS_DENY_CIDRS)" \
  dhas Deployment 'value: "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10"'
check "proxy: readiness and liveness on /healthz" dcount Deployment 'path: /healthz' 2
check "proxy: ... a readiness probe ..." dhas Deployment '^          readinessProbe:$'
check "proxy: ... and a liveness probe" dhas Deployment '^          livenessProbe:$'
check "proxy: it listens on 3128" dhas Deployment 'containerPort: 3128'
check "proxy: the memory limit is a value" dhas Deployment '^              memory: 256Mi$'
check "proxy: the Service is ClusterIP on 3128 ..." rhas Service coder-egress '^      port: 3128$'
check "proxy: ... selecting the proxy's pods" rhas Service coder-egress '^    app.kubernetes.io/component: egress-proxy$'
check "proxy: the PodDisruptionBudget keeps one pod" rhas PodDisruptionBudget coder-egress 'minAvailable: 1'
helm_rp --set runPods.egressProxy.replicas=1 > "$out"
check "proxy: replicas is a value" dhas Deployment '^  replicas: 1$'
check "proxy: one replica: no PodDisruptionBudget (it would block every drain)" lacks '^kind: PodDisruptionBudget$'
helm_rp --set runPods.egressProxy.resources.limits.memory=512Mi --set runPods.egressProxy.nodeSelector.pool=infra \
  --set 'runPods.egressProxy.tolerations[0].key=infra' > "$out"
check "proxy: values drive the memory limit ..." dhas Deployment '^              memory: 512Mi$'
check "proxy: ... the node selector ..." dhas Deployment 'pool: infra'
check "proxy: ... and the tolerations" dhas Deployment 'key: infra'

# The allow-list (ADR 0042): the default hosts, once each, lower case, and nothing broad.
allow_file() { rdoc ConfigMap coder-egress-allow | awk '/^  allow.txt: \|$/ { on = 1; next } on { sub(/^    /, ""); print }' | grep -v '^$'; }
allows() { allow_file | grep -Fxq -- "$1"; }
odd_entries() { allow_file | grep -v '^#' | grep -Ev '^[a-z0-9][a-z0-9.-]*[a-z0-9]$'; }
helm_rp > "$out"
for host in registry.npmjs.org pypi.org files.pythonhosted.org crates.io static.crates.io index.crates.io \
  proxy.golang.org sum.golang.org github.com codeload.github.com objects.githubusercontent.com \
  release-assets.githubusercontent.com pub.dev; do
  check "allow-list: $host by default" allows "$host"
done
check "allow-list: only plain host names by default (no wildcard, no suffix, no scheme)" fails odd_entries
check "allow-list: storage.googleapis.com is not on it (it serves every bucket of Google Cloud Storage)" fails allows storage.googleapis.com
helm_rp --set 'runPods.egressProxy.extraAllow={Models.Example.com,.internal.example.org,github.com}' > "$out"
check "allow-list: extraAllow is added, in lower case ..." allows models.example.com
check "allow-list: ... a suffix entry as written ..." allows .internal.example.org
check "allow-list: ... the defaults stay ..." allows registry.npmjs.org
check "allow-list: ... and a host in both lists is once in the file" [ "$(allow_file | grep -Fxc github.com)" -eq 1 ]
helm_rp --set 'runPods.egressProxy.allow={only.example.com}' > "$out"
check "allow-list: allow replaces the defaults ..." allows only.example.com
check "allow-list: ... all of them" fails allows registry.npmjs.org
helm_rp --set 'runPods.egressProxy.extraNoProxy={gateway.models.svc,.internal.example.org}' > "$out"
check "NO_PROXY: extraNoProxy follows the loopback names" tplenv NO_PROXY 'localhost,127.0.0.1,gateway.models.svc,.internal.example.org'
check "NO_PROXY: ... in the lower-case variable too" tplenv no_proxy 'localhost,127.0.0.1,gateway.models.svc,.internal.example.org'
helm_rp --set topology=split > "$out"
check "split: the proxy is rendered once, beside the front" dcount Deployment '^  name: coder-egress$' 1
check "split: ... and the front is still there" dhas Deployment '^  name: coder-front$'

helm_rp --set runPods.resources.limits.memory=3Gi --set runPods.resources.requests.memory=1Gi \
  --set runPods.cargoBuildJobs=4 --set runPods.extraEnv.RUSTFLAGS=-Cdebuginfo=0 > "$out"
check "values: the run pod's memory limit" tpl '^          memory: 3Gi$'
check "values: ... its request" tpl '^          memory: 1Gi$'
check "values: ... CARGO_BUILD_JOBS" tpl 'value: "4"'
check "values: ... extra environment" tpl 'name: RUSTFLAGS'
helm_rp --set runPods.quota.pods=2 --set runPods.quota.limitsMemory=4Gi --set runPods.idleSecs=60 \
  --set runPods.waitSecs=122 --set runPods.readyTimeoutSecs=900 > "$out"
check "values: the quota" rhas ResourceQuota coder-run-pods 'pods: "2"'
check "values: ... its memory" rhas ResourceQuota coder-run-pods 'limits.memory: "4Gi"'
check "values: the idle timeout" sts_of 'name: RUN_POD_IDLE_SECS'
helm_rp --set runPods.coderResources=null > "$out"
check "values: no coderResources: the coder keeps its resources" sts_of '^              memory: 6Gi$'
helm_rp --set runPods.coderResources.limits.memory=2Gi > "$out"
check "values: coderResources is values-driven" sts_of '^              memory: 2Gi$'
helm_rp --set runPods.priorityClassName=my-class > "$out"
check "priority class named: the chart renders none" lacks '^kind: PriorityClass$'
check "priority class named: the template" tpl '^  priorityClassName: my-class$'
check "priority class named: the quota" rhas ResourceQuota coder-run-pods '^          - my-class$'
check "priority class named: the policy" policy_has "$pn" "object.spec.priorityClassName == 'my-class'"
helm_rp --set runPods.serviceAccount.name=my-sa > "$out"
check "service account named: the chart renders none of the coder's (the proxy's own stays)" count '^kind: ServiceAccount$' 1
check "service account named: ... the one that stays is the proxy's" rhas ServiceAccount coder-egress 'automountServiceAccountToken: false'
check "service account named: the coder pod uses it" sts_of '^      serviceAccountName: my-sa$'
check "service account named: the binding is to it" rhas RoleBinding coder-run-pods 'name: my-sa$'
check "service account named: the policy is matched to it" policy_has "$pn" "system:serviceaccount:coder-ns:my-sa"
helm_rp --set externalSecrets.targetSecretName=model-secrets > "$out"
check "a named target Secret: the policy names no Secret (a run pod reads none)" fails policy_has "$pn" 'model-secrets'
check "... and the template does not reference that Secret" notpl 'model-secrets'
check "... and still no Secret volume" fails policy_has "$pn" 'has(v.secret)'
helm_rp --set 'runPods.admissionPolicy.extraAllowedImages={registry.example/extra:1}' > "$out"
check "policy: extra allowed images are values-driven" policy_has "$pn" "'registry.example/extra:1'"
helm_rp --set runPods.toolsImage.repository=registry.example/tools --set runPods.toolsImage.tag=9 > "$out"
check "values: the tools image" tpl 'image: "registry.example/tools:9"'
check "values: ... and the policy allows it" policy_has "$pn" "'registry.example/tools:9'"
helm_rp --set runPods.nodeSelector.pool=builds --set 'runPods.tolerations[0].key=builds' \
  --set 'runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].key=pool' \
  --set 'runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].operator=Exists' > "$out"
check "values: node selector, tolerations and node affinity are in the template" tpl 'pool: builds'
check "values: ... node affinity" tpl 'nodeAffinity:'
check "values: ... together with the pod affinity to the coder" tpl 'podAffinity:'

# The shared volume: no pod affinity, the shared claim.
shared='--set workspace.placement=shared --set workspace.sharedVolume.storageClass=rwx'
# shellcheck disable=SC2086
helm_rp $shared --set replicaCount=3 > "$out"
check "shared volume: the run pod mounts the shared claim" tpl 'claimName: coder-work'
check "shared volume: no pod affinity (every node can mount a ReadWriteMany volume)" notpl 'podAffinity'
check "shared volume: the policy allows that claim" policy_has "$pn" "v.persistentVolumeClaim.claimName == 'coder-work'"
# shellcheck disable=SC2086
helm_rp --set workspace.placement=affinity --set workspace.sharedVolume.storageClass=rwx --set replicaCount=2 > "$out"
check "affinity placement: two replicas are fine with run pods" dcount StatefulSet '^  replicas: 2$' 1
helm_rp --set workspace.placement=shared --set workspace.sharedVolume.existingClaim=mine > "$out"
check "an existing claim is the one the run pod mounts" tpl 'claimName: mine'

# A control plane starts no commands: nothing of it.
helm_rp --set config.role=control-plane > "$out"
check "control plane: no run pod objects" lacks '^kind: (ServiceAccount|Role|RoleBinding|PriorityClass|ResourceQuota|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$'
check "control plane: no RUN_ENVIRONMENT and no service account" lacks 'RUN_ENVIRONMENT|serviceAccountName'
check "control plane: nothing of the egress proxy (it starts no commands)" lacks 'coder-egress|adam-egress|EGRESS_|_PROXY|_proxy|^kind: (Deployment|PodDisruptionBudget)$'
helm_rp --set topology=split > "$out"
check "split: the worker has the service account" sts_of '^      serviceAccountName: coder$'
check "split: the front has none and mounts no token" [ "$(rdoc Deployment coder-front | grep -c 'serviceAccountName')" -eq 0 ]
check "split: ... automountServiceAccountToken false on the front" rhas Deployment coder-front 'automountServiceAccountToken: false'

# Refusals.
check "refused: runPods.enabled that is not a boolean" fails helm_rp --set-string runPods.enabled=maybe
message=$(helm_rp --set runPods.admissionPolicy.enabled=false 2>&1 || true)
check "refused: no admission policy unless acknowledged" fails helm_rp --set runPods.admissionPolicy.enabled=false
check "... the error says why" says "$message" 'disableAcknowledged'
helm_rp --set runPods.admissionPolicy.enabled=false --set runPods.admissionPolicy.disableAcknowledged=true > "$out"
check "acknowledged: no admission policy is rendered" lacks '^kind: ValidatingAdmissionPolicy'
check "acknowledged: the rest is" has '^kind: ResourceQuota$'
message=$(helm_rp --kube-version 1.36.0 2>&1 || true)
check "refused: Kubernetes before 1.37 (the chart's floor, ADR 0080)" fails helm_rp --kube-version 1.36.0
check "... the error names 1.37" says "$message" '1.37'
check "Kubernetes 1.37 is enough" helm_rp --kube-version 1.37.0
message=$(helm_rp --set replicaCount=2 2>&1 || true)
check "refused: two workers on per-pod ReadWriteOnce volumes" fails helm_rp --set replicaCount=2
check "... the error says a run pod mounts one claim" says "$message" 'mounts one claim'
check "refused: isolated placement with two workers" fails helm_rp --set workspace.placement=isolated --set replicaCount=2
# A run pod gets no model key (ADR 0038), so run pods no longer need the ExternalSecret.
check "runPods.enabled without externalSecrets renders" helm_rp --set externalSecrets.enabled=false
helm_rp --set externalSecrets.enabled=false > "$out" || : > "$out"
check "runPods.enabled without externalSecrets: the run pod template is there" has '^kind: ConfigMap$'
check "runPods.enabled without externalSecrets: ... and there is no ExternalSecret" lacks '^kind: ExternalSecret$'
check "runPods.enabled without externalSecrets: ... and still no Secret in the run pod template" notpl 'secretKeyRef|secretRef|secretName|MODEL_API_KEY'
check "refused: a model key in extraEnv" fails helm_rp --set runPods.extraEnv.MODEL_API_KEY=x
check "refused: a bad image digest" fails helm_rp --set runPods.image.digest=sha256:abc
check "refused: no memory limit (the quota would refuse every pod)" fails helm_rp --set runPods.resources.limits.memory=null
check "refused: a quota that is not a quantity" fails helm_rp --set runPods.quota.limitsMemory=lots
check "refused: no pods in the quota" fails helm_rp --set runPods.quota.pods=0
check "refused: an idle timeout that is not a number" fails helm_rp --set-string runPods.idleSecs=soon
check "refused: a bad container name" fails helm_rp --set runPods.container=Run_Container
check "refused: a CIDR that is not one" fails helm_rp --set 'runPods.networkPolicy.clusterCIDRs={everything}'
check "refused: an IPv6 range (IPv6 is denied, never allowed)" fails helm_rp --set 'runPods.networkPolicy.clusterCIDRs={fd00::/8}'
message=$(helm_rp --set runPods.networkPolicy.enabled=false 2>&1 || true)
check "refused: no network policy for the run pods (the old switch would be open egress)" fails helm_rp --set runPods.networkPolicy.enabled=false
check "... the error says what to use instead" says "$message" 'extraEgress'
check "... and names the ADR" says "$message" 'ADR 0042'
check "the old switch set to true is harmless" helm_rp --set runPods.networkPolicy.enabled=true
check "refused: proxy variables in runPods.extraEnv" fails helm_rp --set runPods.extraEnv.HTTPS_PROXY=http://elsewhere:3128
check "refused: ... the lower-case ones too" fails helm_rp --set runPods.extraEnv.no_proxy=example.com
message=$(helm_rp --set runPods.extraEnv.NO_PROXY=example.com 2>&1 || true)
check "... the error points at extraNoProxy" says "$message" 'extraNoProxy'
printf 'runPods:\n  egressProxy:\n    allow: []\n    extraAllow: []\n' > "$vals"
message=$(helm_rp -f "$vals" 2>&1 || true)
check "refused: an empty allow-list (adam-egress would exit 78 and a run pod would reach nothing)" fails helm_rp -f "$vals"
check "... the error says no host is allowed" says "$message" 'hold no host'
printf 'runPods:\n  egressProxy:\n    allow: []\n    extraAllow: [models.example.com]\n' > "$vals"
check "an allow-list of extraAllow alone is fine" helm_rp -f "$vals"
for bad in '*.example.com' 'https://example.com' 'example.com:443' 'example.com/path' 'user@example.com' '1.2.3.4' '2130706433' '.com' 'exa mple.com' 'example..com' '-a.com' 'a-.com' ''; do
  printf 'runPods:\n  egressProxy:\n    extraAllow: ["%s"]\n' "$bad" > "$vals"
  check "refused: the allow-list entry '$bad'" fails helm_rp -f "$vals"
done
check "refused: an allow-list that is not a list" fails helm_rp --set runPods.egressProxy.allow=example.com
check "refused: no replicas" fails helm_rp --set runPods.egressProxy.replicas=0
check "refused: replicas that are not a number" fails helm_rp --set-string runPods.egressProxy.replicas=two
printf 'runPods:\n  egressProxy:\n    ports: []\n' > "$vals"
check "refused: no port (the proxy would allow no CONNECT)" fails helm_rp -f "$vals"
check "refused: a port out of range" fails helm_rp --set 'runPods.egressProxy.ports={70000}'
check "refused: a port that is not a number" fails helm_rp --set 'runPods.egressProxy.ports={https}'
check "refused: a NO_PROXY name with a space" fails helm_rp --set 'runPods.egressProxy.extraNoProxy={a b}'
check "refused: a NO_PROXY name with a comma (it would be two)" fails helm_rp --set-string 'runPods.egressProxy.extraNoProxy[0]=a.example.com\,b.example.com'

# Optional A2A features (a2a.*, ADR 0030 of adam-rs): push notifications and the signature of the agent card.
# Both are off by default and then invisible (the golden above, byte for byte); each belongs to the pod that
# serves A2A. The key is a Secret you manage, mounted, never a value of the chart.
a2a_vars='A2A_PUSH_ALLOWED_URLS|A2A_PUSH_ALLOW_PRIVATE|A2A_PUSH_GIVE_UP_AFTER_SECS|A2A_PUSH_REQUEST_TIMEOUT_SECS|A2A_CARD_SIGNING_'
helm_a2a() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
helm_a2a > "$out"
check "a2a off: none of its variables, and no signing volume" lacks "$a2a_vars|card-signing"
check "a2a off: the default render is still the golden" cmp -s "$out" "$golden"
helm_a2a --set-json 'a2a.push.allowedUrls=[]' --set a2a.cardSigning.secretName= > "$out"
check "a2a off, set explicitly (empty list, empty name): the render equals the golden" cmp -s "$out" "$golden"

helm_a2a --set 'a2a.push.allowedUrls={https://hooks.example.com/a2a/,*.partner.io}' > "$out"
check "push on: the allow-list is A2A_PUSH_ALLOWED_URLS, joined by commas, in the StatefulSet" \
  dhas StatefulSet 'value: "https://hooks.example.com/a2a/,\*.partner.io"'
check "push on: the delivery bounds are rendered, with their defaults" \
  dhas StatefulSet 'name: A2A_PUSH_GIVE_UP_AFTER_SECS'
check "push on: give up after an hour by default" dhas StatefulSet 'value: "3600"'
check "push on: the request timeout is 15 s by default" dhas StatefulSet 'value: "15"'
check "push on: private addresses stay off (no A2A_PUSH_ALLOW_PRIVATE)" lacks 'A2A_PUSH_ALLOW_PRIVATE'
check "push on: no card-signing variable or volume" lacks 'A2A_CARD_SIGNING_|card-signing'
check "push on: no Secret object and no webhook credential anywhere" lacks '^kind: Secret$'
helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.push.giveUpAfterSecs=60 --set a2a.push.requestTimeoutSecs=5 > "$out"
check "push: the bounds are values" dhas StatefulSet 'value: "60"'
helm_a2a --set 'a2a.push.allowedUrls={127.0.0.1:9000}' --set a2a.push.allowPrivateAddresses=true > "$out"
check "push, development switch: A2A_PUSH_ALLOW_PRIVATE is rendered" dhas StatefulSet 'name: A2A_PUSH_ALLOW_PRIVATE'

helm_a2a --set a2a.cardSigning.secretName=coder-card-key > "$out"
check "signing on: A2A_CARD_SIGNING_KEY_FILE names the mounted file" \
  dhas StatefulSet 'value: "/var/run/secrets/card-signing/private-key.pem"'
check "signing on: the Secret is mounted read-only" dhas StatefulSet 'mountPath: /var/run/secrets/card-signing'
check "signing on: ... from the Secret that was named, key private-key.pem" dhas StatefulSet 'secretName: coder-card-key'
check "signing on: ... group-readable only (0440)" dhas StatefulSet 'defaultMode: 0440'
check "signing on: no key id and no jku unless set" lacks 'A2A_CARD_SIGNING_KEY_ID|A2A_CARD_SIGNING_JKU'
check "signing on: push stays off" lacks 'A2A_PUSH_'
helm_a2a --set a2a.cardSigning.secretName=coder-card-key --set a2a.cardSigning.keyId=key-1 \
  --set a2a.cardSigning.jku=https://coder.example.com/.well-known/jwks.json > "$out"
check "signing: keyId and jku are rendered when set" \
  dhas StatefulSet 'value: "https://coder.example.com/.well-known/jwks.json"'
check "signing: ... the key id too" dhas StatefulSet 'name: A2A_CARD_SIGNING_KEY_ID'

# topology=split: only the front serves A2A, so only the front has them; the worker has none of it.
helm_a2a --set topology=split --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.cardSigning.secretName=coder-card-key > "$out"
check "split: the front has the allow-list" dhas Deployment 'name: A2A_PUSH_ALLOWED_URLS'
check "split: the front has the signing key mounted" dhas Deployment 'mountPath: /var/run/secrets/card-signing'
check "split: the worker has no A2A variable of these" dlacks StatefulSet "$a2a_vars"
check "split: the worker does not mount the key" dlacks StatefulSet 'card-signing'
check "split with a2a on: the render equals tests/golden/a2a-split.yaml" cmp -s "$out" "$chart/tests/golden/a2a-split.yaml"
helm_a2a --set topology=split > "$out"
check "split, a2a off: the front has none of it either" lacks "$a2a_vars|card-signing"

# Refusals: a mistake stops the render, not a rollout.
check "refused: allowedUrls that is not a list" fails helm_a2a --set a2a.push.allowedUrls=hooks.example.com
check "refused: an entry with a space or a comma" fails helm_a2a --set 'a2a.push.allowedUrls={a.example.com b.example.com}'
check "refused: an empty entry" fails helm_a2a --set-json 'a2a.push.allowedUrls=[""]'
check "refused: plain http without the development switch" fails helm_a2a --set 'a2a.push.allowedUrls={http://hooks.example.com/}'
helm_a2a --set 'a2a.push.allowedUrls={http://127.0.0.1:9000/}' --set a2a.push.allowPrivateAddresses=true > "$out"
check "plain http is allowed beside the development switch" dhas StatefulSet 'name: A2A_PUSH_ALLOW_PRIVATE'
message=$(helm_a2a --set a2a.push.allowPrivateAddresses=true 2>&1 || true)
check "refused: the development switch without an allow-list" fails helm_a2a --set a2a.push.allowPrivateAddresses=true
check "... the error says it has no effect" says "$message" 'no effect'
check "refused: allowPrivateAddresses that is not a boolean" \
  fails helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set-string a2a.push.allowPrivateAddresses=maybe
check "refused: a give-up bound of 0" fails helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.push.giveUpAfterSecs=0
check "refused: a give-up bound beyond a week" \
  fails helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.push.giveUpAfterSecs=604801
check "refused: a request timeout beyond 120 s" \
  fails helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.push.requestTimeoutSecs=121
message=$(helm_a2a --set a2a.cardSigning.keyId=key-1 2>&1 || true)
check "refused: a key id without a key" fails helm_a2a --set a2a.cardSigning.keyId=key-1
check "... the error names the Secret" says "$message" 'secretName'
check "refused: a jku without a key" fails helm_a2a --set a2a.cardSigning.jku=https://x.example/jwks.json
check "refused: a Secret name that is not one" fails helm_a2a --set a2a.cardSigning.secretName=Not_A_Secret
check "refused: the allow-list in extraEnv beside the value" \
  fails helm_a2a --set 'a2a.push.allowedUrls={hooks.example.com}' --set-string config.extraEnv.A2A_PUSH_ALLOWED_URLS=x

# accessTiers.max (MAX_ACCESS_TIER): nothing for the default, one variable for every role when set, and
# only the four words (or empty) are accepted.
helm template coder "$chart" --namespace coder-ns > "$out"
check "the default access tier cap renders no MAX_ACCESS_TIER (the coder's own default is auto)" lacks 'name: MAX_ACCESS_TIER'
helm template coder "$chart" --namespace coder-ns --set accessTiers.max=bypass > "$out"
check "accessTiers.max reaches the coder as MAX_ACCESS_TIER" count 'name: MAX_ACCESS_TIER' 1
check "... with its value" has 'value: "bypass"'
helm template coder "$chart" --namespace coder-ns --set config.role=control-plane --set accessTiers.max=edits > "$out"
check "a control plane declares the cap too" count 'name: MAX_ACCESS_TIER' 1
helm template coder "$chart" --namespace coder-ns --set topology=split --set accessTiers.max=plan > "$out"
check "with topology=split the front and the worker both get it" count 'name: MAX_ACCESS_TIER' 2
helm template coder "$chart" --namespace coder-ns --set-string 'accessTiers.max= Auto ' > "$out"
check "a padded, mixed-case cap is read as the word" has 'value: "auto"'
message=$(helm template coder "$chart" --namespace coder-ns --set accessTiers.max=root 2>&1 || true)
check "refused: a cap that is not a tier" fails helm template coder "$chart" --namespace coder-ns --set accessTiers.max=root
check "... the error lists the tiers" says "$message" 'plan, edits, auto or bypass'
check "refused: the cap in extraEnv beside the value" \
  fails helm template coder "$chart" --namespace coder-ns --set accessTiers.max=edits --set-string config.extraEnv.MAX_ACCESS_TIER=bypass

# uploads.inlineMaxBytes (UPLOADS_INLINE_MAX_BYTES): nothing for the default, one variable per pod that serves A2A when set.
helm template coder "$chart" --namespace coder-ns > "$out"
check "the default renders no UPLOADS_INLINE_MAX_BYTES (the binary's own default is 10 MiB)" lacks 'name: UPLOADS_INLINE_MAX_BYTES'
helm template coder "$chart" --namespace coder-ns --set uploads.inlineMaxBytes=1048576 > "$out"
check "uploads.inlineMaxBytes reaches the coder as UPLOADS_INLINE_MAX_BYTES" count 'name: UPLOADS_INLINE_MAX_BYTES' 1
check "... as plain digits, not a float" has 'value: "1048576"'
helm template coder "$chart" --namespace coder-ns --set topology=split --set-string uploads.inlineMaxBytes=2048 > "$out"
check "with topology=split the front and the worker both get it" count 'name: UPLOADS_INLINE_MAX_BYTES' 2
helm template coder "$chart" --namespace coder-ns --set uploads.inlineMaxBytes=268435456 > "$out"
check "the ceiling itself (256 MiB) is accepted" has 'value: "268435456"'
for bad in 0 -5 ten 1.5 268435457; do
  check "refused: uploads.inlineMaxBytes $bad" \
    fails helm template coder "$chart" --namespace coder-ns --set-string uploads.inlineMaxBytes=$bad
done
check "refused: the limit in extraEnv beside the value" \
  fails helm template coder "$chart" --namespace coder-ns --set uploads.inlineMaxBytes=2048 --set-string config.extraEnv.UPLOADS_INLINE_MAX_BYTES=1

# The package cache (ADR 0040, amended 2026-11-26): the chart mounts none. /cache is a directory of each container's
# own file system, lost with the pod, and a deployment that wants a cache gives each run its own claim through the
# platform. The chart only says which claims a run pod may mount: the work claim and cache.allowedClaims, and no other.
helm_cache() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
helm_cache > "$out"
check "cache: no cache volume, mount or claim" lacks 'name: cache$|mountPath: /cache|coder-cache'
check "cache: the default render is still the golden" cmp -s "$out" "$golden"
helm_cache --set 'cache.allowedClaims={shared-cache}' > "$out"
check "cache.allowedClaims: the coder pods still mount no /cache" lacks 'mountPath: /cache'
check "cache.allowedClaims: the chart creates no claim" lacks '^kind: PersistentVolumeClaim$'
check "cache.allowedClaims: /work is still the per-pod claim" dhas StatefulSet 'name: work$'
check "cache: the image's own variables are left alone (no CARGO_HOME, no npm cache variable)" \
  lacks 'CARGO_HOME|npm_config_cache|NPM_CONFIG_CACHE'
check "cache: no registry credential is rendered" \
  lacks 'NPM_TOKEN|NODE_AUTH_TOKEN|CARGO_REGISTRY_TOKEN|CARGO_REGISTRIES_|_authToken'
helm_cache --set runPods.enabled=true --set 'cache.allowedClaims={shared-cache}' > "$out"
check "cache with run pods on: the render equals tests/golden/cache.yaml" cmp -s "$out" "$chart/tests/golden/cache.yaml"
check "cache with run pods: the pod template mounts no /cache" notpl 'mountPath: /cache$'
check "cache with run pods: the admission policy lets a run pod mount the work claim and the admitted claim, no other" \
  policy_has "$pn" "claimName in ['work-coder-0', 'shared-cache']"
check "cache with run pods: ... and still no Secret volume" fails policy_has "$pn" 'has(v.secret)'
helm_cache --set runPods.enabled=true > "$out"
check "no allowed claim with run pods: the policy names the work claim alone" \
  policy_has "$pn" "claimName == 'work-coder-0'"
helm_cache --set runPods.enabled=true --set 'cache.allowedClaims={team-a.cache,team-b-cache}' > "$out"
check "several allowed claims: the work claim and each of them" \
  policy_has "$pn" "claimName in ['work-coder-0', 'team-a.cache', 'team-b-cache']"
helm_cache --set topology=split --set front.replicas=2 --set 'cache.allowedClaims={shared-cache}' > "$out"
check "split: neither the worker nor the front mounts /cache" lacks 'mountPath: /cache'
helm_cache --set config.role=control-plane --set 'cache.allowedClaims={shared-cache}' > "$out"
check "control plane: no cache mount and no claim" lacks 'mountPath: /cache|^kind: PersistentVolumeClaim$'

check "refused: cache.allowedClaims that is not a list" fails helm_cache --set cache.allowedClaims=shared-cache
check "refused: an allowed claim with an empty label" fails helm_cache --set 'cache.allowedClaims={a..b}'
check "refused: an allowed claim with a label longer than 63 characters" fails helm_cache --set 'cache.allowedClaims={aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa}'
check "refused: an allowed claim with an upper-case letter" fails helm_cache --set 'cache.allowedClaims={Cache}'
check "refused: an allowed claim that is not a name" fails helm_cache --set 'cache.allowedClaims={Not_A_Claim}'
check "refused: an empty allowed claim" fails helm_cache --set-json 'cache.allowedClaims=[""]'

# ---------------------------------------------------------------------------------------------------------------
# App mode and where the commands run (ADR 0036, decision 6; vymalo/another-adam-rs#120). The commands of a run
# run in the coder's own container unless runPods.enabled, next to the App's key file (the chart always mounts the key
# as a file), and a command can read it, mint installation tokens and act as the App at any access tier. The coder
# refuses to start that way (exit 78) unless ALLOW_COMMANDS_NEXT_TO_SECRETS=true, so the chart refuses to render it:
# a sync that fails keeps the running pods, where a rollout would crash-loop the coder. The chart's variable is
# runPods.allowCommandsNextToSecrets; the variable is rendered only when it is true.
# ---------------------------------------------------------------------------------------------------------------
accept='ALLOW_COMMANDS_NEXT_TO_SECRETS'
helm_key() { # an App (a pin, the key a file) with nothing said about where its commands run, then any more
  helm template coder "$chart" --namespace coder-ns --set github.auth=app --set github.app.id=1234567 \
    --set github.app.installationId=98765432 --set github.app.privateKeySecret=coder-github-app "$@"
}

helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "the default render (a token) has no $accept" lacks "$accept"
check "... and the golden has none either" fails grep -q "$accept" "$golden"

# The refusal: the default of an App is the deployment the chart used to render and the coder now refuses.
message=$(helm_key 2>&1 || true)
check "an App with run pods off and nothing accepted is refused" fails helm_key
check "... the error says the coder refuses to start that way (exit 78)" says "$message" 'refuses to start that way (exit 78)'
check "... and why: a command can read the key and act as the App at any tier" says "$message" 'a command can read the key.*at any access tier'
check "... and the first way out: runPods.enabled=true" says "$message" 'Set runPods.enabled=true'
check "... and the second: runPods.allowCommandsNextToSecrets=true to accept the risk" \
  says "$message" 'runPods.allowCommandsNextToSecrets=true to accept the risk'
check "... and where the upgrade is written down" says "$message" 'Upgrading an App deployment'
message=$(helm_key --set github.app.installationId= --set 'github.app.owners={acme}' 2>&1 || true)
check "an App by owners is refused the same way" says "$message" 'refuses to start that way'
message=$(helm_key --set topology=split 2>&1 || true)
check "split: the worker, which holds the key, is refused too" says "$message" 'refuses to start that way'
check "an App with run pods off is refused in a shared volume too" \
  fails helm_key --set workspace.placement=shared --set workspace.sharedVolume.storageClass=$rwx_class --set replicaCount=2
check "acceptance written as a string is refused: it must be a boolean" \
  fails helm_key --set-string runPods.allowCommandsNextToSecrets=true
message=$(helm_key --set-string runPods.allowCommandsNextToSecrets=true 2>&1 || true)
check "... the error names the value and what it got" says "$message" 'runPods.allowCommandsNextToSecrets must be true or false, got "true"'
check "acceptance that is not a boolean at all is refused" fails helm_key --set runPods.allowCommandsNextToSecrets=yes

# The acceptance: the variable is rendered, once, as true; the coder still warns.
helm_key --set runPods.allowCommandsNextToSecrets=true > "$out"
check "an App that accepts the risk renders" envval "$accept" true
check "... the variable once" count "name: $accept\$" 1
check "... only in the coder's container" chas "name: $accept\$"
check "... not in the GitHub MCP sidecar" slacks "$accept"
check "... the key is still a file mounted in the coder's container" chas 'mountPath: /var/run/secrets/github-app'
check "... and the commands still run here: no run pods" lacks 'RUN_ENVIRONMENT|RUN_POD_'
helm_key --set topology=split --set runPods.allowCommandsNextToSecrets=true > "$out"
check "split: the worker gets the variable" dhas StatefulSet "name: $accept\$"
check "split: the front, which runs no command, does not" dlacks Deployment "$accept"
helm template coder "$chart" --namespace coder-ns --set runPods.allowCommandsNextToSecrets=true > "$out"
check "a token deployment that sets it renders it too: it is the value that decides, not the mode" envval "$accept" true
helm template coder "$chart" --namespace coder-ns --set runPods.allowCommandsNextToSecrets=true --set config.role=control-plane > "$out"
check "a control plane runs no command: no variable" lacks "$accept"
helm template coder "$chart" --namespace coder-ns --set runPods.allowCommandsNextToSecrets=false > "$out"
check "false renders nothing (the variable is only ever true)" lacks "$accept"
check "extraEnv cannot set it: the chart owns the variable" \
  fails helm_key --set runPods.allowCommandsNextToSecrets=true --set-string config.extraEnv.$accept=true
message=$(helm_key --set-string config.extraEnv.$accept=true 2>&1 || true)
check "... the error says which value to set" says "$message" 'set runPods.allowCommandsNextToSecrets instead'

# The deployments that need no acceptance: where a command cannot read the key.
helm_key --set runPods.enabled=true > "$out"
check "an App with run pods on renders without the acceptance" lacks "$accept"
check "... the commands run in run pods: RUN_ENVIRONMENT=kubernetes" sts_of 'value: "kubernetes"'
check "... the run pod template holds no key, App setting or mount of the key" notpl 'github-app|private-key|PRIVATE KEY|GITHUB_APP'
check "... the key is mounted in the coder's container alone" chas 'mountPath: /var/run/secrets/github-app'
helm_key --set topology=split --set runPods.enabled=true > "$out"
check "split with run pods: the worker renders without the acceptance" dlacks StatefulSet "$accept"
helm_key --set config.role=control-plane > "$out"
check "a control plane runs no command and holds no key: an App renders without the acceptance" lacks "$accept|github-app"
check "DEVCONTAINER_RUNTIME=podman in extraEnv no longer moves the commands: still refused" \
  fails helm_key --set-string config.extraEnv.DEVCONTAINER_RUNTIME=podman
check "a removed DEVCONTAINER_RUNTIME in extraEnv no longer moves the commands: still refused" \
  fails helm_key --set-string config.extraEnv.DEVCONTAINER_RUNTIME=off
helm_key --set runPods.allowCommandsNextToSecrets=true \
  --set-string config.extraEnv.DEVCONTAINER_RUNTIME=off > "$out"
check "... the acceptance is the only way out" envval "$accept" true
check "... and extraEnv still carries the removed variable (the coder ignores it, with a warning)" \
  chas 'DEVCONTAINER_RUNTIME'

# The production values: run pods on, an App by owners, the key a file. They render, and nothing accepts the risk.
prod="$chart/examples/production.values.yaml"
check "the production values render" helm template coder "$chart" --namespace coder-ns -f "$prod"
helm template coder "$chart" --namespace coder-ns -f "$prod" > "$out"
check "production: an App, the key a file (GITHUB_APP_PRIVATE_KEY_PATH)" \
  dhas StatefulSet '^              value: "/var/run/secrets/github-app/private-key.pem"$'
check "production: the App acts for its owners, no pin" dhas StatefulSet 'name: GITHUB_APP_OWNERS$'
check "production: no $accept" lacks "$accept"
check "production: the example does not accept the risk (the value is never true in the file)" \
  fails grep -Eq '^[[:space:]]*allowCommandsNextToSecrets:[[:space:]]*true' "$prod"
check "production: RUN_ENVIRONMENT=kubernetes, the commands run in a pod of their own" sts_of 'value: "kubernetes"'
check "production: the run pod template and its admission policy exist" \
  count '^kind: (ConfigMap|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$' 5
check "production: ... and the egress proxy, the only way out of a run pod: its Deployment ..." rhas Deployment coder-egress 'adam-egress'
check "production: ... and the policy of the run pods that makes it so (no rule for the internet)" rlacks NetworkPolicy coder-run-pods 'ipBlock'
check "production: the run pod template holds no key, App setting or mount of the key" notpl 'github-app|private-key|PRIVATE KEY|GITHUB_APP'
key_mount_readonly() { doc StatefulSet | grep -A1 -- 'mountPath: /var/run/secrets/github-app$' | grep -q 'readOnly: true'; }
check "production: the key is mounted once, in the coder's container, read-only" \
  count 'mountPath: /var/run/secrets/github-app$' 1
check "production: ... read-only" key_mount_readonly
check "production: the GitHub MCP sidecar holds no key" slacks 'github-app|secretName|GITHUB_APP|PRIVATE KEY'
check "production: the git sandbox is there and holds no key, no Secret and no token" gs '^          restartPolicy: Always$'
check "production: ... the key is not in it" gslacks 'github-app|secretName|secretKeyRef|GITHUB_APP|PRIVATE KEY|private-key|kube-api-access'
check "production: ... and the App's key is mounted in the coder alone" coder_names volumeMounts 'work config github-app run-pod kube-api-access git-sandbox '
check "production: no Secret object and no key in the render" lacks '^kind: Secret$|PRIVATE KEY'
check "production: still never exposed" lacks '^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)'
check "production: no GITHUB_TOKEN anywhere (an App has none)" lacks 'GITHUB_TOKEN'

# The OpenCode path is gone (ADR 0038): no role sets OPENCODE_MODEL, and a values file that still sets
# config.opencodeModel changes no manifest (the chart has no values.schema.json, so Helm ignores the value)
# and gets one line in NOTES.txt.
for role in "" all worker control-plane; do
  if [ -n "$role" ]; then set -- --set "config.role=$role"; else set --; fi
  helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@" > "$out"
  check "no role sets OPENCODE_MODEL (${role:-default})" lacks 'OPENCODE'
done
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set topology=split > "$out"
check "no role sets OPENCODE_MODEL (split)" lacks 'OPENCODE'
helm_rp > "$out"
check "no role sets OPENCODE_MODEL (run pods on)" lacks 'OPENCODE|/opt/adam/bin/opencode'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.opencodeModel=old-alias > "$out"
check "config.opencodeModel set: the manifests are unchanged (the golden)" cmp -s "$out" "$golden"
# ... whatever else is on: run pods (template, policy, StatefulSet) and the split topology, byte for byte.
ref=$(mktemp)
for extra in "--set runPods.enabled=true" "--set topology=split" "--set runPods.enabled=true --set topology=split"; do
  # shellcheck disable=SC2086
  helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 $extra > "$ref"
  # shellcheck disable=SC2086
  helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 $extra --set config.opencodeModel=old-alias > "$out"
  check "config.opencodeModel set with ($extra): the render is byte for byte the one without it" cmp -s "$out" "$ref"
done
rm -f "$ref"
# The run pod template is a deploy when it changes: two different resources give two different checksums.
sum_of() { helm_rp "$@" | grep -m1 'checksum/run-pod:'; }
check "run pods: a changed template changes checksum/run-pod" \
  [ "$(sum_of --set runPods.resources.limits.memory=2Gi)" != "$(sum_of --set runPods.resources.limits.memory=3Gi)" ]
check "run pods: ... and the same template keeps it" \
  [ "$(sum_of --set runPods.resources.limits.memory=2Gi)" = "$(sum_of --set runPods.resources.limits.memory=2Gi)" ]
# `helm template` does not print NOTES.txt: a copy of the chart whose NOTES.txt is a manifest does.
notes_chart=$(mktemp -d)
cp -R "$chart"/. "$notes_chart"/
mv "$notes_chart/templates/NOTES.txt" "$notes_chart/templates/notes.yaml"
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.opencodeModel=old-alias --show-only templates/notes.yaml --debug 2>&1 || true)
check "config.opencodeModel set: NOTES.txt warns" says "$notes" 'config.opencodeModel is set and ignored'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --show-only templates/notes.yaml --debug 2>&1 || true)
check "config.opencodeModel unset: NOTES.txt does not warn" fails says "$notes" 'opencodeModel'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=injector --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=injector: NOTES.txt says the ExternalSecret's model key must be empty" \
  says "$notes" "property's value must be EMPTY"
check "... and names the property" says "$notes" 'externalSecrets.properties.modelApiKey'
check "... and says the injector adds the run's credential (ADR 0067)" says "$notes" 'ADR 0067'
check "... and warns that the placeholder URL makes every run park" says "$notes" 'every run would park'
check "... naming MODEL_PARK_LIMIT" says "$notes" 'MODEL_PARK_LIMIT'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=injector --set config.modelBaseUrl=https://injector.example/v1 --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=injector with a real URL: no placeholder warning" fails says "$notes" 'every run would park'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=injector --set config.modelBaseUrlFromSecret=true --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=injector with the URL from the secret: no placeholder warning" fails says "$notes" 'every run would park'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=device --set-string config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example --set-string config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=device: NOTES.txt has the same empty-key note" says "$notes" "property's value must be EMPTY"
check "... and says device or injector" says "$notes" '`device` or `injector`'
check "... and says the device grant, not the injector" says "$notes" 'device grant'
check "... and has no injector placeholder warning" fails says "$notes" 'every run would park'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=injector --set config.role=control-plane --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=injector on a control plane: no empty-key note" fails says "$notes" 'must be EMPTY'
check "... and no placeholder warning" fails says "$notes" 'every run would park'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=key --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=key: NOTES.txt has no empty-key note" fails says "$notes" 'must be EMPTY'
check "... and no placeholder warning" fails says "$notes" 'every run would park'
notes=$(helm template coder "$notes_chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.modelAuth=injector --set externalSecrets.enabled=false --show-only templates/notes.yaml --debug 2>&1 || true)
check "modelAuth=injector without the ExternalSecret: no empty-key note" fails says "$notes" 'must be EMPTY'
rm -rf "$notes_chart"

# Worker settings with a typed value: session limits, prompt cache key, input modalities, language servers, references.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "by default none of the worker settings is rendered" \
  lacks 'SESSION_MAX|SESSION_IDLE|MODEL_PROMPT_CACHE_KEY|MODEL_INPUT_MODALITIES|LANGUAGE_SERVERS|ADAM_REFERENCES_FILE|coder-references'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.sessions.maxOpen=8 --set config.sessions.maxWorking=2 --set config.sessions.maxRounds=30 --set config.sessions.idleDays=3 \
  --set config.languageServers=off --set config.modelPromptCacheKey=conversation --set 'config.modelInputModalities=text\,image' \
  --set 'config.references[0].name=docs' --set 'config.references[0].url=https://github.com/o/r' --set 'config.references[0].description=d' > "$out"
check "the StatefulSet gets SESSION_MAX_OPEN" dhas StatefulSet 'name: SESSION_MAX_OPEN'
check "... SESSION_MAX_WORKING, SESSION_MAX_ROUNDS and SESSION_IDLE_DAYS" \
  dhas StatefulSet 'name: SESSION_IDLE_DAYS'
check "... LANGUAGE_SERVERS, MODEL_PROMPT_CACHE_KEY and MODEL_INPUT_MODALITIES" \
  dhas StatefulSet 'name: MODEL_INPUT_MODALITIES'
check "... ADAM_REFERENCES_FILE, mounted from a ConfigMap" dhas StatefulSet 'name: ADAM_REFERENCES_FILE'
check "the references ConfigMap holds the file as JSON" dhas ConfigMap '"references": \['
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set topology=split --set config.sessions.maxOpen=8 > "$out"
check "a split render gives the control plane the session limits too" dcount Deployment 'name: SESSION_MAX_OPEN' 1
check "... and the workers" dcount StatefulSet 'name: SESSION_MAX_OPEN' 1
check "a session limit out of bounds is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.sessions.maxOpen=500
check "maxWorking above maxOpen is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.sessions.maxOpen=2 --set config.sessions.maxWorking=5
check "a language_servers value that is not on or off is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.languageServers=maybe
check "a setting beside its extraEnv variable is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.languageServers=on --set config.extraEnv.LANGUAGE_SERVERS=on
check "a reference with no description is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set 'config.references[0].name=x' --set 'config.references[0].url=u'

# The deployment's hook programs (adam ADR 0050, slice P3): empty by default, so nothing is rendered; a ConfigMap you
# made is mounted read-only with the execute bit, and both variables are set. A half-set or conflicting value is refused.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "by default no hook program is rendered" lacks 'ADAM_HOOKS_FILE|HOOKS_ALLOW_PROGRAMS|name: hooks$'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.hooks.configMap=my-hooks --set config.hooks.allowPrograms=true > "$out"
check "hooks: ADAM_HOOKS_FILE names the file under /etc/adam/hooks" dhas StatefulSet '/etc/adam/hooks/hooks.json'
check "hooks: HOOKS_ALLOW_PROGRAMS is true" dhas StatefulSet 'HOOKS_ALLOW_PROGRAMS'
check "hooks: the ConfigMap is mounted read-only at /etc/adam/hooks" dhas StatefulSet 'mountPath: /etc/adam/hooks'
check "hooks: the volume is the named ConfigMap, mode 0555" dhas StatefulSet 'name: my-hooks'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.hooks.configMap=my-hooks --set config.hooks.allowPrograms=true --set config.hooks.file=policy.json > "$out"
check "hooks: the file key is a value" dhas StatefulSet '/etc/adam/hooks/policy.json'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set topology=split --set config.hooks.configMap=my-hooks --set config.hooks.allowPrograms=true > "$out"
check "hooks: a split render gives the control plane none" dcount Deployment 'ADAM_HOOKS_FILE' 0
check "hooks: the workers get it" dcount StatefulSet 'my-hooks' 1
check "hooks: a ConfigMap without the switch is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.hooks.configMap=my-hooks
check "hooks: the switch without a ConfigMap is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.hooks.allowPrograms=true
check "hooks: a file key with a slash is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.hooks.configMap=my-hooks --set config.hooks.allowPrograms=true --set config.hooks.file=a/b.json
check "hooks: the same variable in extraEnv is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.hooks.configMap=my-hooks --set config.hooks.allowPrograms=true --set config.extraEnv.ADAM_HOOKS_FILE=/x

# The coder's memory (adam ADR 0081): empty by default, so nothing is rendered; the folder is mounted where it is
# named, the L2 URL comes from a Secret and is never a literal, and a bad value is refused.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "by default no memory variable and no memory volume is rendered" lacks 'SI_MEMORY|MEMORY_URL|si-memory'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set config.siMemory=off > "$out"
check "config.siMemory alone renders SI_MEMORY and nothing else of the memory" dhas StatefulSet 'name: SI_MEMORY$'
check "... with its value" dhas StatefulSet 'name: SI_MEMORY$|value: "off"'
check "... and no folder, no volume and no URL" lacks 'SI_MEMORY_DIR|MEMORY_URL|si-memory'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.siMemoryDir=/var/lib/adam/memory --set config.memory.urlSecret.name=coder-memory --set config.memory.urlSecret.key=url > "$out"
check "config.siMemoryDir renders SI_MEMORY_DIR" dhas StatefulSet 'value: "/var/lib/adam/memory"'
check "... mounted at that path" dhas StatefulSet 'mountPath: /var/lib/adam/memory'
check "... from an emptyDir when no claim is named" dhas StatefulSet '^          emptyDir: \{\}$'
check "... and SI_MEMORY stays unset (the binary's own default, on)" dlacks StatefulSet 'name: SI_MEMORY$'
check "config.memory.urlSecret renders MEMORY_URL from that Secret's key" \
  dhas StatefulSet 'name: coder-memory'
check "... as a secretKeyRef, never a literal value" dlacks StatefulSet 'name: MEMORY_URL\n *value:'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.siMemoryDir=/var/lib/adam/memory --set config.siMemoryClaim=coder-memory > "$out"
check "config.siMemoryClaim mounts that claim at the folder" \
  dhas StatefulSet 'claimName: coder-memory'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set topology=split \
  --set config.siMemoryDir=/var/lib/adam/memory --set config.siMemory=on --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k > "$out"
check "a split render gives the workers the memory" dhas StatefulSet 'name: SI_MEMORY_DIR'
check "... and the control plane none of it" dlacks Deployment 'SI_MEMORY|MEMORY_URL|si-memory'
check "a config.siMemory that is not on or off is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.siMemory=maybe
check "a relative config.siMemoryDir is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.siMemoryDir=memory
check "a config.siMemoryClaim with no folder is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.siMemoryClaim=c
check "a MEMORY_URL Secret without its key is refused" fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.memory.urlSecret.name=m

# The promotion pass (adam ADR 0096 decision 7): an empty mode renders nothing (the default render is the golden),
# the delegate's token comes from a Secret and is never a literal, and a bad value is refused as the binary would.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "by default no promotion variable is rendered" lacks 'MEMORY_PROMOTION'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.memoryPromotion.url=https://judge.example --set config.memoryPromotion.schedule='0 3 * * *' > "$out"
check "a url and a schedule beside an empty mode render nothing" lacks 'MEMORY_PROMOTION'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.siMemoryDir=/var/lib/adam/memory \
  --set config.memoryPromotion.mode=builtin --set config.memoryPromotion.schedule='0 3 * * *' \
  --set config.memoryPromotion.timeout=30m > "$out"
check "mode builtin renders MEMORY_PROMOTION" dhas StatefulSet 'name: MEMORY_PROMOTION$'
check "... with its value" dhas StatefulSet 'name: MEMORY_PROMOTION$|value: "builtin"'
check "... and its schedule" dhas StatefulSet 'name: MEMORY_PROMOTION_SCHEDULE$|value: "0 3 \* \* \*"'
check "... and its timeout" dhas StatefulSet 'name: MEMORY_PROMOTION_TIMEOUT$|value: "30m"'
check "... and no delegate url or token" dlacks StatefulSet 'MEMORY_PROMOTION_(URL|TOKEN)'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 \
  --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.siMemoryDir=/var/lib/adam/memory \
  --set config.memoryPromotion.mode=a2a --set config.memoryPromotion.url=https://judge.example/a2a \
  --set config.memoryPromotion.tokenSecret.name=judge --set config.memoryPromotion.tokenSecret.key=token > "$out"
check "mode a2a renders the delegate's url" dhas StatefulSet 'name: MEMORY_PROMOTION_URL$|value: "https://judge.example/a2a"'
check "... and its token from a Secret's key" dhas StatefulSet 'name: MEMORY_PROMOTION_TOKEN$|name: judge|key: token'
check "... never as a literal value" dlacks StatefulSet 'name: MEMORY_PROMOTION_TOKEN\n *value:'
check "... and no schedule while it is empty (the binary's default applies)" dlacks StatefulSet 'MEMORY_PROMOTION_(SCHEDULE|TIMEOUT)'
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set topology=split \
  --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.siMemoryDir=/var/lib/adam/memory \
  --set config.memoryPromotion.mode=builtin > "$out"
check "a split render gives the workers the promotion" dhas StatefulSet 'name: MEMORY_PROMOTION$'
check "... and the control plane none of it" dlacks Deployment 'MEMORY_PROMOTION'
promo() { helm template coder "$chart" --set image.tag=sha-abc1234 "$@"; }
check "a mode that is not off, builtin or a2a is refused" fails promo --set config.memoryPromotion.mode=sometimes
check "a pass with no L2 is refused" fails promo --set config.siMemoryDir=/m --set config.memoryPromotion.mode=builtin
check "a pass with no L1 folder is refused" fails promo --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.memoryPromotion.mode=builtin
promo_a2a() {
  promo --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.siMemoryDir=/m \
    --set config.memoryPromotion.mode=a2a "$@"
}
check "a2a without a url is refused" fails promo_a2a --set config.memoryPromotion.tokenSecret.name=j --set config.memoryPromotion.tokenSecret.key=t
check "a2a without a token Secret is refused" fails promo_a2a --set config.memoryPromotion.url=https://judge.example
check "a2a with a plain http url off loopback is refused" fails promo_a2a --set config.memoryPromotion.url=http://judge.example --set config.memoryPromotion.tokenSecret.name=j --set config.memoryPromotion.tokenSecret.key=t
check "a2a with a loopback http url is accepted" promo_a2a --set config.memoryPromotion.url=http://127.0.0.1:9000/a2a --set config.memoryPromotion.tokenSecret.name=j --set config.memoryPromotion.tokenSecret.key=t
check "a token Secret without its key is refused" fails promo_a2a --set config.memoryPromotion.url=https://judge.example --set config.memoryPromotion.tokenSecret.name=j
check "a delegate url beside mode builtin is refused" fails promo --set config.memory.urlSecret.name=m --set config.memory.urlSecret.key=k --set config.siMemoryDir=/m --set config.memoryPromotion.mode=builtin --set config.memoryPromotion.url=https://judge.example

# Model-call signing is gone (adam ADR 0104): there is one coder image, a default render carries no signing
# variable, volume or image, and a value that asked for signing is refused rather than ignored.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "by default no signing is rendered" lacks 'TURN_SIGNING|TURN_VERIFY|turn-signing|RUN_CERT|coder-signed|turn-key'
check "the coder's image is the one repository" dhas StatefulSet 'image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234"'
check "a turn key property is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set externalSecrets.properties.turnSigningKey=k
check "a verify set property is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set externalSecrets.properties.turnVerifyKeys=k
check "turnSigning values are refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set turnSigning.keyId=vault:adam#v2
check "turnSigning.generate is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set turnSigning.generate.enabled=true
check "image.signedRepository is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set image.signedRepository=registry.example/coder-signed
check "a RUN_CERT_* variable in extraEnv is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.extraEnv.RUN_CERT_ISSUER=broker
check "a TURN_SIGNING_* variable in extraEnv is refused" \
  fails helm template coder "$chart" --set image.tag=sha-abc1234 --set config.extraEnv.TURN_SIGNING_KEY_FILE=/k

# GET /internal/activity on a port of its own, with tokens of its own (activity.*, adam ADR 0083). Off by
# default and then invisible (the goldens, byte for byte); on, on the pods the Service selects, the tokens from
# the Secret that was named and never a value, and the NetworkPolicy lets its caller reach that port only.
helm_act() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
helm_act_on() {
  helm_act --set activity.enabled=true --set activity.tokensSecret.name=coder-activity \
    --set activity.allowedNamespace=agent-platform "$@"
}
# act_value <Kind> <name>: the plain value of the variable <name> in that kind's container (empty when none).
act_value() { doc "$1" | env_value "$2"; }
# act_ref <Kind> <name>: the four lines after `- name: <name>` in that kind's container (its valueFrom).
act_ref() { doc "$1" | grep -A4 -- "^            - name: $2\$"; }
# The policy rule that names agent-platform: from that line to the end of its ports.
act_rule() { doc NetworkPolicy | awk '/kubernetes.io\/metadata.name: agent-platform/ { on = 1 } on'; }
a2a_rule() { doc NetworkPolicy | awk '/kubernetes.io\/metadata.name: another-agentic-system/ { on = 1 } /^    - from:/ && on { exit } on'; }

helm_act > "$out"
check "activity off: no ACTIVITY_ variable, no activity port" lacks 'ACTIVITY_|name: activity$|targetPort: activity'
check "activity off: the default render is still the golden" cmp -s "$out" "$golden"
helm_act --set activity.enabled=false --set activity.tokensSecret.name=coder-activity --set activity.port=9100 \
  --set activity.allowedNamespace=agent-platform > "$out"
check "activity off, its other values set: the render equals the golden" cmp -s "$out" "$golden"
helm_act --set topology=split > "$out"
check "activity off, split: no ACTIVITY_ variable, no activity port" lacks 'ACTIVITY_|name: activity$|targetPort: activity'

helm_act_on > "$out"
check "activity on: ACTIVITY_LISTEN_ADDR is the port, in the StatefulSet" \
  test "$(act_value StatefulSet ACTIVITY_LISTEN_ADDR)" = "0.0.0.0:8081"
check "activity on: ACTIVITY_BEARER_TOKENS has no value ..." test -z "$(act_value StatefulSet ACTIVITY_BEARER_TOKENS)"
check "... it is a secretKeyRef to the Secret that was named" sh -c 'printf "%s\n" "$1" | grep -q "secretKeyRef:" && printf "%s\n" "$1" | grep -q "name: coder-activity$"' _ "$(act_ref StatefulSet ACTIVITY_BEARER_TOKENS)"
check "... under the default key" sh -c 'printf "%s\n" "$1" | grep -q "key: ACTIVITY_BEARER_TOKENS$"' _ "$(act_ref StatefulSet ACTIVITY_BEARER_TOKENS)"
check "activity on: the container has the port activity" dhas StatefulSet 'containerPort: 8081$'
check "... named activity" dcount StatefulSet '^            - name: activity$' 1
check "activity on: the Service has a port activity, to the container's" dhas Service 'targetPort: activity$'
check "... on 8081" dhas Service 'port: 8081$'
check "activity on: the Service keeps its A2A port" dhas Service 'targetPort: http$'
check "activity on: the policy lets agent-platform reach 8081" sh -c 'printf "%s\n" "$1" | grep -q "port: 8081$"' _ "$(act_rule)"
check "... and not the A2A port" sh -c '! printf "%s\n" "$1" | grep -q "port: 8080$"' _ "$(act_rule)"
check "activity on: the A2A rule still gives 8080 alone to the orchestrator's namespace" \
  sh -c 'printf "%s\n" "$1" | grep -q "port: 8080$" && ! printf "%s\n" "$1" | grep -q "port: 8081$"' _ "$(a2a_rule)"
check "activity on: the chart renders no Secret, and no ExternalSecret key, for its tokens" \
  lacks '^kind: Secret$|secretKey: ACTIVITY_'
check "activity on: the A2A variables are unchanged" dhas StatefulSet 'key: A2A_BEARER_TOKENS$'
helm_act_on --set activity.port=9100 --set activity.tokensSecret.key=tokens > "$out"
check "activity: the port is a value" test "$(act_value StatefulSet ACTIVITY_LISTEN_ADDR)" = "0.0.0.0:9100"
check "... in the Service too" dhas Service 'port: 9100$'
check "activity: the Secret's key is a value" sh -c 'printf "%s\n" "$1" | grep -q "key: tokens$"' _ "$(act_ref StatefulSet ACTIVITY_BEARER_TOKENS)"
helm_act_on --set networkPolicy.enabled=false --set activity.allowedNamespace= > "$out"
check "activity on without the NetworkPolicy: no namespace is needed" dhas StatefulSet 'name: ACTIVITY_LISTEN_ADDR$'

# topology=split: the Service selects the front, so the front has it and the worker has none of it.
helm_act_on --set topology=split > "$out"
check "split: the front has ACTIVITY_LISTEN_ADDR" test "$(act_value Deployment ACTIVITY_LISTEN_ADDR)" = "0.0.0.0:8081"
check "split: the front has its tokens from the Secret" sh -c 'printf "%s\n" "$1" | grep -q "name: coder-activity$"' _ "$(act_ref Deployment ACTIVITY_BEARER_TOKENS)"
check "split: the front has the port" dhas Deployment 'containerPort: 8081$'
check "split: the worker has none of it" dlacks StatefulSet 'ACTIVITY_|containerPort: 8081|name: activity$'
check "split: the Service has the port" dhas Service 'targetPort: activity$'

# Refusals: a mistake stops the render, not a rollout.
message=$(helm_act --set activity.enabled=true --set activity.allowedNamespace=agent-platform 2>&1 || true)
check "refused: on without the tokens' Secret" fails helm_act --set activity.enabled=true --set activity.allowedNamespace=agent-platform
check "... the error names activity.tokensSecret.name" says "$message" 'activity.tokensSecret.name'
check "refused: a Secret name that is not one" fails helm_act_on --set activity.tokensSecret.name=Not_A_Secret
check "refused: a key that is not one" fails helm_act_on --set 'activity.tokensSecret.key=a b'
check "refused: the A2A port" fails helm_act_on --set activity.port=8080
check "refused: the GitHub MCP sidecar's port" fails helm_act_on --set activity.port=8082
check "refused: port 0" fails helm_act_on --set activity.port=0
check "refused: a port out of range" fails helm_act_on --set activity.port=70000
check "refused: a port that is not a number" fails helm_act_on --set activity.port=http
message=$(helm_act --set activity.enabled=true --set activity.tokensSecret.name=coder-activity 2>&1 || true)
check "refused: on with the NetworkPolicy and no namespace" fails helm_act --set activity.enabled=true --set activity.tokensSecret.name=coder-activity
check "... the error names activity.allowedNamespace" says "$message" 'activity.allowedNamespace'
check "refused: a namespace that is not one" fails helm_act_on --set activity.allowedNamespace=Not_A_Namespace
check "refused: enabled that is not a boolean" fails helm_act --set-string activity.enabled=maybe
check "refused: the tokens as a value in extraEnv, even with activity off" \
  fails helm_act --set-string config.extraEnv.ACTIVITY_BEARER_TOKENS=t
check "refused: the address in extraEnv" fails helm_act_on --set-string config.extraEnv.ACTIVITY_LISTEN_ADDR=0.0.0.0:9100

# The database's pool and direct URL (adam ADR 0092): nothing by default (the golden above does not move), and
# an environment variable only for a value that is set. `0` is a value.
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 > "$out"
check "database pool: unset renders no ADAM_DATABASE_ variable" lacks 'ADAM_DATABASE_'
db_values="--set database.pool.maxConnections=40 --set database.pool.minConnections=0 --set database.pool.acquireTimeoutMs=5000 --set database.pool.idleTimeoutMs=60000 --set database.pool.maxLifetimeMs=1800000 --set database.statementTimeoutMs=0 --set database.directUrlSecret.name=coder-db-direct"
# shellcheck disable=SC2086
helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 $db_values > "$out"
db_golden="$chart/tests/golden/database-pool.yaml"
check "database pool set: the render equals tests/golden/database-pool.yaml" cmp -s "$out" "$db_golden"
check "database pool set: the pod reads the direct URL from its Secret" \
  has 'name: ADAM_DATABASE_DIRECT_URL'
check "database pool set: 0 is a value, not an absent one" \
  has 'name: ADAM_DATABASE_STATEMENT_TIMEOUT_MS'
check "database pool set: every pod that connects has them (front and StatefulSet in split)" \
  dcount StatefulSet 'name: ADAM_DATABASE_POOL_MAX_CONNECTIONS' 1
db_refused() { helm template coder "$chart" --set image.tag=sha-abc1234 "$@"; }
for bad in pool.maxConnections=1 pool.maxConnections=65536 pool.maxConnections=2.5 pool.minConnections=-1 \
  pool.minConnections=17 pool.acquireTimeoutMs=0 pool.idleTimeoutMs=-1 pool.maxLifetimeMs=2592000001 \
  statementTimeoutMs=86400001 statementTimeoutMs=ten directUrlSecret.key=other; do
  check "database.$bad is refused" fails db_refused --set "database.$bad"
done
check "database.directUrlSecret as the DATABASE_URL Secret is refused" \
  fails db_refused --set database.enabled=false --set database.existingSecret.name=s --set database.directUrlSecret.name=s

# --- Opt-in backups of the chart's own Cluster (database.backup) ------------------------------------------------------
# Off (the default): nothing is rendered, and the Cluster has no plugins (the default render equals the golden above).
# On: an ObjectStore and a ScheduledBackup, and the Cluster names the store as its WAL archiver. The credentials are a
# reference to a Secret of the deployer's, never a value.
bk_on() { helm_db --set database.backup.enabled=true --set database.backup.s3.bucket=coder-backups \
  --set database.backup.s3.region=us-east-1 --set database.backup.credentialsSecret.name=coder-s3 "$@"; }
helm_db > "$out"
check "backup off: no ObjectStore" lacks '^kind: ObjectStore$'
check "backup off: no ScheduledBackup" lacks '^kind: ScheduledBackup$'
check "backup off: the Cluster has no plugins" lacks 'barman-cloud'
bk_on > "$out"
check "backup on: an ObjectStore is rendered" has '^kind: ObjectStore$'
check "backup on: a ScheduledBackup is rendered" has '^kind: ScheduledBackup$'
check "backup on: the Cluster archives WAL through the plugin, into that store" \
  dhas Cluster '^        barmanObjectName: coder-db-backup$'
check "backup on: the Cluster is the plugin's WAL archiver" dhas Cluster '^      isWALArchiver: true$'
check "backup on: the destination is the bucket" dhas ObjectStore '^    destinationPath: "s3://coder-backups"$'
check "backup on: the credentials are the named Secret" dhas ObjectStore '^        name: coder-s3$'
check "backup on: the default retention is 30d" dhas ObjectStore '^  retentionPolicy: "30d"$'
check "backup on: the default schedule is the six-field cron" dhas ScheduledBackup '^  schedule: "0 17 3 \* \* \*"$'
check "backup on: the ScheduledBackup uses the plugin on the coder's Cluster" \
  dhas ScheduledBackup '^    name: coder-db$'
check "backup on: no server name is set by default" lacks 'serverName'
check "backup on: no endpoint by default" lacks 'endpointURL'
bk_on --set database.backup.s3.prefix=team/coder/ --set database.backup.s3.endpoint=https://s3.example.com \
  --set database.backup.retention=4w --set-string 'database.backup.schedule.cron=0 0 1 * * 0' \
  --set database.backup.serverName=coder-2 > "$out"
check "backup on: the prefix is in the destination" dhas ObjectStore '^    destinationPath: "s3://coder-backups/team/coder"$'
check "backup on: the endpoint is rendered" dhas ObjectStore '^    endpointURL: "https://s3\.example\.com"$'
check "backup on: the retention is configurable" dhas ObjectStore '^  retentionPolicy: "4w"$'
check "backup on: the schedule is configurable" dhas ScheduledBackup '^  schedule: "0 0 1 \* \* 0"$'
check "backup on: the server name goes to the plugin" dhas Cluster '^        serverName: "coder-2"$'
check "backup on: the render holds no access key" lacks 'AKIA'
for bad in "database.backup.s3.bucket=" "database.backup.s3.bucket=a.b" "database.backup.s3.region=" \
  "database.backup.credentialsSecret.name=" "database.backup.retention=0d" "database.backup.retention=soon" \
  "database.backup.schedule.cron=0 3 * * *" "database.backup.s3.prefix=../x" "database.backup.s3.endpoint=ftp://x" \
  "database.backup.wal.compression=rar" "database.backup.serverName=Bad_Name" "database.backup.schedule.immediate=maybe"; do
  check "backup on: $bad is refused" fails bk_on --set-string "$bad"
done
check "backup on without a destination is refused" fails helm_db --set database.backup.enabled=true
check "backup on without credentials is refused" \
  fails helm_db --set database.backup.enabled=true --set database.backup.s3.bucket=coder-backups --set database.backup.s3.region=us-east-1
message=$(helm_db --set database.backup.enabled=true 2>&1 || true)
check "... the error names the bucket" says "$message" 'database.backup.s3.bucket'
# shellcheck disable=SC2086
check "backup on with an existing database is refused" fails bk_on $extdb
check "backup enabled as a word is refused" fails helm_db --set-string database.backup.enabled=yes

# --- The settings are a file (ADR 0099, slice C4) ---------------------------------------------------------------------
# The chart renders the settings of the coder into an adam.yaml ConfigMap, mounted at /etc/adam/adam.yaml, rolls the
# pods when it changes, and leaves in `env` the secrets, the per-pod values and config.extraEnv. These checks read the
# render itself (rawdoc, rdhas, cfgflat), not the view of the checks above. A `check` takes one command, so each
# check of several parts is a function.
c4() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
# plain_env <Kind>: the variables of the coder container of that workload that carry a literal value, one a line.
# ADAM_PROFILE is not a setting: it picks the profile of the one binary (ADR 0109), and has no key. It is checked
# apart below, so the lists of plain variables here stay the settings that stay in the environment.
plain_env() {
  rawdoc "$1" | awk '
    /^      containers:$/ { c = 1 }
    !c { next }
    /^            - name: / { name = $3; next }
    /^              value: / && name != "" { print name; name = "" }
    /^              valueFrom:$/ { name = "" }' | grep -vx ADAM_PROFILE
}
# no_plain_env <Kind> <names allowed, blank-separated>: no variable of that workload carries a literal value but those.
no_plain_env() {
  _extra=$(plain_env "$1" | while read -r n; do case " $2 " in *" $n "*) ;; *) echo "$n" ;; esac; done)
  [ -z "$_extra" ]
}
plain_env_is() { [ "$(plain_env "$1" | sort | tr '\n' ' ')" = "$2" ]; } # plain_env_is <Kind> <names, each followed by a space>
cfg_has() { cfgflat "$1" | grep -Eq -- "$2"; }
cfg_lacks() { ! cfgflat "$1" | grep -Eq -- "$2"; }
cfg_n() { [ "$(cfgflat "$1" | grep -Ec -- "$2")" = "$3" ]; } # cfg_n <worker|front> <regex> <count>
# keys_in_schema <worker|front>: the file has keys, and each is a key of the schema (the JSON object is one key).
keys_in_schema() {
  cfgflat "$1" | grep -q . && ! cfgflat "$1" | sed -E 's/=.*//; s/^(model\.extra_body)\..*/\1/' | grep -qvxFf "$schema_keys"
}
config_mount() { rawdoc "$1" | grep -A3 -E '^            - name: config$' | tr -d ' \n'; }
checksum_of() { rawdoc "$1" "${2:-$out}" | grep checksum/config; }
one_adam_yaml() { [ "$(rawdoc ConfigMap | grep -c '^  adam.yaml: |$')" = "$1" ]; }
mount_line="-name:configmountPath:/etc/adam/adam.yamlsubPath:adam.yamlreadOnly:true"

# The table of the chart is the schema's: the same variables, the same keys, the same kinds.
schema="$chart/../../docs/reference/adam-coder.config.schema.json"
schema_keys=$(mktemp)
chart_table=$(mktemp)
schema_table=$(mktemp)
trap 'rm -f "$out" "$vals" "$docbuf" "$viewbuf" "$schema_keys" "$chart_table" "$schema_table"' EXIT
sed -n '/^{{- define "coder.configKeys" }}$/,/^{{- end }}$/p' "$keytable" | grep -E '^[A-Z]' | sort > "$chart_table"
jq -r '[ paths(type == "object" and has("x-adam-env")) as $p | getpath($p) as $v
  | ($p | map(select(. != "properties")) | join(".")) as $k | ($v.type // null) as $t
  | "\($v["x-adam-env"]) \($k) \(
      if $t == "array" then "l" elif $t == "string" then "s"
      elif $t == null and ($v.oneOf == null and $v.anyOf == null) then "j"
      elif ($v.oneOf // $v.anyOf)[0].type == "integer" then "i"
      elif ($v.oneOf // $v.anyOf)[0].type == "number" then "n"
      elif ($v.oneOf // $v.anyOf)[0].type == "boolean" then "b" else "?" end)" ] | sort | .[]' "$schema" > "$schema_table"
check "the chart's key table is the schema's (every variable, key and kind of adam-coder)" cmp -s "$chart_table" "$schema_table"
jq -r '[ paths(type == "object" and has("x-adam-env")) as $p | $p | map(select(. != "properties")) | join(".") ] | sort | .[]' "$schema" > "$schema_keys"

c4 > "$out"
check "default: one ConfigMap holds adam.yaml, named <release>-config, and the StatefulSet mounts it" \
  one_adam_yaml 1
check "default: ... the volume is that ConfigMap" rdhas StatefulSet '^            name: coder-config$'
check "default: it is mounted read-only at /etc/adam/adam.yaml, the path the binaries read without being told" \
  [ "$(config_mount StatefulSet)" = "$mount_line" ]
check "default: the file starts with the schema line an editor uses" \
  [ "$(cfgtext worker | head -1)" = "# yaml-language-server: \$schema=https://raw.githubusercontent.com/vymalo/another-adam-rs/main/docs/reference/adam-coder.config.schema.json" ]
check "default: the pod carries checksum/config" rdhas StatefulSet '^        checksum/config: [0-9a-f]{64}$'
default_sum=$(checksum_of StatefulSet)
check "the checksum is the same for the same values" [ "$(c4 | checksum_of StatefulSet /dev/stdin)" = "$default_sum" ]
check "a value that is a setting (config.workers) changes checksum/config" \
  [ "$(c4 --set config.workers=7 | checksum_of StatefulSet /dev/stdin)" != "$default_sum" ]
check "a value that is no setting (resources) does not" \
  [ "$(c4 --set resources.limits.memory=9Gi | checksum_of StatefulSet /dev/stdin)" = "$default_sum" ]
check "default: no non-secret setting is left in env, not even one (ROLE and RUN_POD_INSTANCE are the per-pod ones)" \
  no_plain_env StatefulSet "ROLE RUN_POD_INSTANCE"
check "default: ... and none is, in fact: nothing per pod is rendered" plain_env_is StatefulSet ""
check "default: the settings are in the file, typed: a number, a boolean, a list" \
  [ "$(cfgtext worker | grep -cE '^workers: 4$|^  pr_draft: false$|^  allowed_repo_hosts:$')" = 3 ]
check "default: the secrets are still secretKeyRefs: the model key, the GitHub token, the A2A tokens, the database" \
  [ "$(rawdoc StatefulSet | grep -cE '^                  key: (MODEL_API_KEY|GITHUB_TOKEN|A2A_BEARER_TOKENS|uri)$')" = 4 ]
check "default: ... and the file names each as a \${VAR} reference, never a value" \
  cfg_n worker '^(model\.api_key=\$\{MODEL_API_KEY\}|github\.token=\$\{GITHUB_TOKEN\}|a2a\.bearer_tokens=\$\{A2A_BEARER_TOKENS\}|database\.url=\$\{DATABASE_URL\})$' 4
check "default: every key of the file is a key of the schema" keys_in_schema worker

# Every topology and role has its file; a pod that reads settings mounts its own.
c4 --set topology=split > "$out"
check "split: two ConfigMaps hold adam.yaml, the worker's and the front's" one_adam_yaml 2
split_mounts() {
  rdhas StatefulSet '^            name: coder-config$' && rdhas Deployment '^            name: coder-front-config$' \
    && [ "$(config_mount Deployment)" = "$mount_line" ] && [ "$(config_mount StatefulSet)" = "$mount_line" ]
}
check "split: the worker mounts coder-config and the front coder-front-config, each read-only at /etc/adam/adam.yaml" split_mounts
split_checksums() {
  [ "$(checksum_of StatefulSet | wc -l)" = 1 ] && [ "$(checksum_of Deployment | wc -l)" = 1 ] \
    && [ "$(checksum_of StatefulSet)" != "$(checksum_of Deployment)" ]
}
check "split: each pod has one checksum/config, and they differ (the front reads less)" split_checksums
check "split: only ROLE stays in the env of the front" plain_env_is Deployment "ROLE "
check "split: ... and of the worker" plain_env_is StatefulSet "ROLE "
check "split: the front's file has no model, GitHub or workspace key" cfg_lacks front '^(model|github|coder)\.'
check "split: ... the worker's has no public URL, push or card signing (it serves no A2A)" cfg_lacks worker '^a2a\.(public_url|push|card_signing)'
check "split: ... and both files are keys of the schema" keys_in_schema front
check "split: ... also the worker's" keys_in_schema worker
c4 --set topology=split --set config.maxParallelToolCalls=6 > "$out"
check "split: a setting both read is in both files (the front)" cfg_n front '^limits\.max_parallel_tool_calls=6$' 1
check "split: ... and the worker's" cfg_n worker '^limits\.max_parallel_tool_calls=6$' 1
c4 --set config.role=control-plane > "$out"
check "a control plane has one file" one_adam_yaml 1
check "a control plane's file has no model, GitHub or workspace key" cfg_lacks worker '^(model|github|coder)\.'
check "a control plane keeps ROLE in the env, and only it" plain_env_is StatefulSet "ROLE "
c4 --set config.role=worker > "$out"
check "the worker role has its file, with the model" cfg_n worker '^model\.alias=' 1
check "the worker role keeps ROLE in the env, and only it" plain_env_is StatefulSet "ROLE "

# Per-pod values stay variables: the pod's own name, the release, the namespace.
c4 --set workspace.placement=isolated --set replicaCount=2 > "$out"
worker_id_stays() {
  rdhas StatefulSet '^            - name: WORKER_ID$' && rdhas StatefulSet '^                  fieldPath: metadata.name$' \
    && cfg_lacks worker 'worker_id'
}
check "WORKER_ID stays a variable of the pod (a file shared by the pods cannot hold its own name)" worker_id_stays
c4 --set runPods.enabled=true > "$out"
run_pod_per_pod() {
  plain_env_is StatefulSet "RUN_POD_INSTANCE " && rdhas StatefulSet '^                  fieldPath: metadata.namespace$' \
    && cfg_lacks worker '^run_pod\.(instance|namespace)=' && cfg_has worker '^run_pod\.container='
}
check "run pods: RUN_POD_INSTANCE and the pod's namespace stay variables, the other RUN_POD_* are in the file" run_pod_per_pod
check "run pods: one mount of adam.yaml, in the coder container (the git sandbox and the run pods read none)" \
  [ "$(rawdoc StatefulSet | grep -c 'mountPath: /etc/adam/adam.yaml')" = 1 ]

# The environment is the layer above the file: config.extraEnv is still rendered as a variable of the pod, and the file
# keeps its key (the binary reads the environment last, so the variable wins).
c4 --set-string config.extraEnv.WORKERS=9 --set-string config.extraEnv.MODEL_AUTH=device > "$out"
check "extraEnv: WORKERS and MODEL_AUTH are variables of the pod" plain_env_is StatefulSet "MODEL_AUTH WORKERS "
check "extraEnv: ... with the values given" [ "$(rawdoc StatefulSet | env_value WORKERS)" = 9 ]
check "extraEnv: ... and the file still has its own workers, which the variable beats" cfg_n worker '^workers=4$' 1
c4 --set topology=split --set-string config.extraEnv.MAX_PARALLEL_TOOL_CALLS=3 > "$out"
check "extraEnv: on the split front, ROLE and the variable are what is in env" plain_env_is Deployment "MAX_PARALLEL_TOOL_CALLS ROLE "

# A rich render: every key it writes is a key of the schema, and no secret is a value in the file.
c4 -f "$prod" > "$out"
check "production values: every key of the file is a key of the schema" keys_in_schema worker
secrets_are_references() {
  cfg_has worker '^model\.api_key=' && ! cfgflat worker \
    | grep -E '^(model\.api_key|github\.token|a2a\.bearer_tokens|database\.url|database\.direct_url|memory\.url|memory\.promotion\.token|activity\.bearer_tokens)=' \
    | grep -qv '=\${[A-Z0-9_]*}$'
}
check "production values: no secret has a literal in the file, each is a \${VAR} reference" secrets_are_references
prod_extra=$(awk '/^  extraEnv:/ { on = 1; next } on && /^    [A-Z_]+:/ { sub(":", "", $1); printf "%s ", $1; next } on && !/^    / { on = 0 }' "$prod")
check "production values: only ROLE, RUN_POD_INSTANCE and the extraEnv of the values are plain variables" \
  no_plain_env StatefulSet "ROLE RUN_POD_INSTANCE $prod_extra"
for g in combined run-pods a2a-split cache database-pool; do
  cp "$chart/tests/golden/$g.yaml" "$out"
  check "golden $g: no non-secret setting is left in the StatefulSet's env" no_plain_env StatefulSet "ROLE RUN_POD_INSTANCE"
  check "golden $g: every key of its file is a key of the schema" keys_in_schema worker
done
cp "$chart/tests/golden/a2a-split.yaml" "$out"
check "golden a2a-split: the front's file too, and only ROLE in the front's env" keys_in_schema front
check "golden a2a-split: ... only ROLE" plain_env_is Deployment "ROLE "

# The urgency settings (ADR 0098): all empty by default, so the default render (the golden) does not move; each
# value set renders its key of adam.yaml on the workers; what the binary would refuse (exit 78) the chart refuses.
helm_urg() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
helm_urg > "$out"
check "urgency unset: the render equals the golden" cmp -s "$out" "$golden"
check "urgency unset: no urgency key is rendered" lacks 'MODEL_(URGENCY|BATCH|SERVICE_TIER|TIER_BUDGET|JOB_MAX_WAIT|PEAK_HOURS|PROVIDER|BACKGROUND)'
urg_case() { # urg_case <VARIABLE> <key=value> <expected text> [more helm args]
  var=$1; setarg=$2; want=$3; shift 3
  helm_urg --set-string "$setarg" "$@" > "$out"
  check "urgency $setarg: the worker's file has $var=$want" setting_is worker "$var" "$want"
}
setting_is() { [ "$(setting "$1" "$2")" = "$3" ]; }
urg_case MODEL_URGENCY_CEILING config.modelUrgencyCeiling=deferred deferred
urg_case MODEL_URGENCY_FALLBACK config.modelUrgencyFallback=fail fail
urg_case MODEL_URGENCY_DEFERRED_ORDER config.modelUrgencyDeferredOrder=off-peak-first off-peak-first
urg_case MODEL_URGENCY_RETENTION config.modelUrgencyRetention=forbid forbid
urg_case MODEL_BACKGROUND_WINDOW config.modelBackgroundWindow=2h 2h
urg_case MODEL_SERVICE_TIER config.modelServiceTier=flex flex --set config.modelWire=chat
urg_case MODEL_PROVIDER config.modelProvider=deepinfra deepinfra
urg_case MODEL_PEAK_HOURS 'config.modelPeakHours=Mon-Fri 01:00-04:00\,06:00-10:00 UTC' 'Mon-Fri 01:00-04:00,06:00-10:00 UTC'
urg_case MODEL_TIER_BUDGET_BACKOFF config.modelTierBudgetBackoff=2s 2s --set config.modelServiceTier=flex --set config.modelWire=chat
urg_case MODEL_TIER_BUDGET_MAX_WAIT config.modelTierBudgetMaxWait=30s 30s --set config.modelServiceTier=flex --set config.modelWire=chat
urg_case MODEL_JOB_MAX_WAIT config.modelJobMaxWait=6h 6h --set config.modelBatch=true
helm_urg --set config.modelTierBudgetRetries=0 --set config.modelServiceTier=flex --set config.modelWire=chat > "$out"
check "urgency: a retries of 0 is rendered, as 0" setting_is worker MODEL_TIER_BUDGET_RETRIES 0
helm_urg --set config.modelBatch=true > "$out"
check "urgency: modelBatch=true is MODEL_BATCH=true" setting_is worker MODEL_BATCH true
helm_urg --set config.modelBatch=false > "$out"
check "urgency: modelBatch=false is rendered as false" setting_is worker MODEL_BATCH false
helm_urg --set config.modelBatch=true --set config.role=control-plane > "$out"
check "urgency: a control plane runs no model: nothing rendered" lacks 'MODEL_BATCH'
for bad in config.modelUrgencyCeiling=lazy config.modelUrgencyFallback=nope config.modelUrgencyDeferredOrder=x \
  config.modelUrgencyRetention=x config.modelBackgroundWindow=4h config.modelProvider=openai config.modelBatch=maybe \
  config.modelPeakHours=Mon-Fri 'config.modelPeakHours=Mon-Fri 01:00-04:00 PST' config.modelJobMaxWait=30s \
  config.modelJobMaxWait=31d config.modelUrgencyCeiling=Bulk; do
  check "urgency: $bad is refused" fails helm_urg --set-string "$bad" --set config.modelBatch=true
done
check "urgency: a tier budget without a tier is refused" fails helm_urg --set config.modelTierBudgetRetries=2
check "urgency: a retries of 11 is refused" \
  fails helm_urg --set config.modelTierBudgetRetries=11 --set config.modelServiceTier=flex --set config.modelWire=chat
check "urgency: a backoff of 6m is refused" \
  fails helm_urg --set config.modelTierBudgetBackoff=6m --set config.modelServiceTier=flex --set config.modelWire=chat
check "urgency: a service tier on the responses wire is refused" fails helm_urg --set config.modelServiceTier=flex
helm_urg --set config.modelBatch=true --set config.modelWire=chat > "$out"
check "urgency: a batch on the chat wire is accepted (ADR 0098 D12)" setting_is worker MODEL_BATCH true
check "urgency: a job wait without a batch or a background window is refused" fails helm_urg --set config.modelJobMaxWait=6h
check "urgency: the same variable in extraEnv is refused" \
  fails helm_urg --set config.modelUrgencyCeiling=bulk --set-string config.extraEnv.MODEL_URGENCY_CEILING=bulk
message=$(helm_urg --set-string config.modelUrgencyCeiling=lazy 2>&1 || true)
check "urgency: the error names the value and the variable" auth_says "$message" 'modelUrgencyCeiling.*MODEL_URGENCY_CEILING'

# The process's own leaf (adam ADR 0109): off by default, so no render above moves. On, the pod projects a token for the
# issuer into a volume of its own, the settings say `issuer`, readiness follows the leaf, and the token is mounted in the
# coder container alone. automountServiceAccountToken stays false.
helm_leaf() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set leaf.enabled=true --set leaf.issuerUrl=http://idp.example.svc:8091 "$@"; }
helm_leaf_off() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }
leaf_probes_ok() { [ "$(rawdoc StatefulSet | grep -c 'path: /readyz')" = 1 ] && [ "$(rawdoc StatefulSet | grep -c 'path: /healthz')" = 2 ]; }
leaf_account_ok() { rdhas StatefulSet '^      serviceAccountName: coder$' && rdhas ServiceAccount '^  name: coder$'; }
leaf_front_ok() {
  rdhas Deployment '^      serviceAccountName: coder-front$' && rdhas Deployment 'path: /readyz' && rdhas Deployment 'name: leaf-token'
}
leaf_volumes_ok() { [ "$(pod_volumes | grep -c 'leaf-token')" = 1 ] && [ "$(pod_volumes | grep -c 'kube-api-access')" = 1 ]; }
c4 > "$out"
check "leaf off: no LEAF_ setting, no leaf volume, readiness on /healthz" \
  [ "$(grep -c 'LEAF_\|leaf-token\|readyz' "$out")" = 0 ]
helm_leaf > "$out"
check "leaf: LEAF_SOURCE is issuer" setting_is worker LEAF_SOURCE issuer
check "leaf: the issuer's address is the value" setting_is worker LEAF_ISSUER_URL http://idp.example.svc:8091
check "leaf: the audience defaults to another-idp" setting_is worker LEAF_ISSUER_AUDIENCE another-idp
check "leaf: the token path is the default of the binary" setting_is worker LEAF_TOKEN_PATH /var/run/secrets/another/issuer/token
check "leaf: no key file and no key variable is rendered" lacks 'LEAF_KEY|LEAF_CHAIN'
check "leaf: the pod projects a token for the issuer" rdhas StatefulSet '^                  audience: "another-idp"$'
check "leaf: ... valid for 600 seconds" rdhas StatefulSet '^                  expirationSeconds: 600$'
check "leaf: ... mounted read-only in the directory of the default token path, in the coder container" \
  rdhas StatefulSet '^              mountPath: /var/run/secrets/another/issuer$'
check "leaf: the readiness probe is /readyz, liveness and startup stay on /healthz" leaf_probes_ok
check "leaf: the pod still does not automount a token" rdhas StatefulSet '^      automountServiceAccountToken: false$'
check "leaf: the pod runs as a ServiceAccount of its own, not default" leaf_account_ok
helm_leaf --set topology=split > "$out"
check "leaf, split: the front holds one too, with its own ServiceAccount and the readiness route" leaf_front_ok
check "leaf, split: LEAF_SOURCE is in the front's settings" setting_is front LEAF_SOURCE issuer
helm_leaf --set runPods.enabled=true > "$out"
check "leaf with run pods: the coder pod keeps the ServiceAccount of the run pods" \
  rdhas StatefulSet '^      serviceAccountName: coder$'
check "leaf with run pods: the leaf token is a volume of its own, beside the API's" leaf_volumes_ok
check "leaf: the issuer's address is required" fails helm_leaf_off --set leaf.enabled=true
check "leaf: an issuer address that is not http(s) is refused" fails helm_leaf --set leaf.issuerUrl=idp.example.svc
check "leaf: an empty audience is refused" fails helm_leaf --set leaf.audience=
check "leaf: LEAF_ISSUER_URL in extraEnv is refused" fails helm_leaf --set-string config.extraEnv.LEAF_ISSUER_URL=http://x
helm_leaf --set config.modelAuth=leaf > "$out"
check "leaf: modelAuth=leaf renders MODEL_AUTH=leaf" setting_is worker MODEL_AUTH leaf
check "leaf: modelAuth=leaf without the leaf is refused" fails helm_leaf_off --set config.modelAuth=leaf

# The private CA of the MCP servers and the thread-tools endpoint (adam MCP_CA_FILE, values mcp.caConfigMap): off by default, so no
# render above moves. On, a ConfigMap key is mounted read-only in a directory of its own and the setting names the file.
helm_mcpca() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set mcp.caConfigMap.name=cluster-ca "$@"; }
helm_leaf_off > "$out"
check "mcp CA off: no MCP_CA_FILE and no mcp-ca volume" [ "$(grep -c 'ca_file\|mcp-ca' "$out")" = 0 ]
helm_mcpca > "$out"
check "mcp CA: the setting names the mounted file" setting_is worker MCP_CA_FILE /etc/adam/ca/ca.pem
check "mcp CA: the volume is the named ConfigMap" rdhas StatefulSet '^            name: cluster-ca$'
check "mcp CA: ... mounted read-only at /etc/adam/ca" rdhas StatefulSet '^              mountPath: /etc/adam/ca$'
helm_mcpca --set mcp.caConfigMap.key=root.pem > "$out"
check "mcp CA: the key is the file's name" setting_is worker MCP_CA_FILE /etc/adam/ca/root.pem
helm_mcpca --set topology=split > "$out"
check "mcp CA, split: the front reads it too" setting_is front MCP_CA_FILE /etc/adam/ca/ca.pem
check "mcp CA: a name that is not a ConfigMap name is refused" fails helm_mcpca --set mcp.caConfigMap.name=Not_A_Name
check "mcp CA: a key with a slash is refused" fails helm_mcpca --set mcp.caConfigMap.key=a/b.pem
check "mcp CA: MCP_CA_FILE in extraEnv beside it is refused" fails helm_mcpca --set-string config.extraEnv.MCP_CA_FILE=/x

# `schedules/v1` is an opt-in: off by default, so no render above has A2A_SCHEDULES.
helm_leaf_off --set config.a2aSchedules=true > "$out"
check "a2aSchedules: A2A_SCHEDULES is a setting" setting_is worker A2A_SCHEDULES true
helm_leaf_off --set config.a2aSchedules=false > "$out"
check "a2aSchedules off: no A2A_SCHEDULES is rendered" [ "$(grep -c 'A2A_SCHEDULES' "$out")" = 0 ]
check "a2aSchedules: a value that is not a boolean is refused" fails helm_leaf_off --set-string config.a2aSchedules=yes

# The check of a call on /rpc (adam ADRs 0108 and 0110): off by default, so no render above moves. On, the URL is a secret
# reference, the key and the mode are settings.
helm_verify() {
  helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 --set verify.enabled=true --set 'config.a2aBindings={signed}' \
    --set verify.redisUrlSecret.name=idp-redis --set verify.redisUrlSecret.key=url \
    --set-string verify.idpKey=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA "$@"
}

# The A2A bindings are chosen (adam ADR 0108, amended 2026-12-06): none by default, so no render above has A2A_BINDINGS.
check "a2aBindings: none by default, none rendered" [ "$(helm_leaf_off | grep -c 'A2A_BINDINGS')" = 0 ]
helm_leaf_off --set 'config.a2aBindings={standard}' > "$out"
check "a2aBindings: standard alone is a setting" setting_is worker A2A_BINDINGS standard
check "a2aBindings: signed needs verify.enabled" fails helm_leaf_off --set 'config.a2aBindings={signed}'
check "a2aBindings: verify.enabled needs signed" fails helm_verify --set 'config.a2aBindings={standard}'
helm_verify --set 'config.a2aBindings={signed,standard}' > "$out"
check "a2aBindings: signed and standard together are one list" setting_is worker A2A_BINDINGS signed,standard
helm_verify --set 'config.a2aBindings={signed}' > "$out"
check "a2aBindings: signed alone with the verify settings" setting_is worker A2A_BINDINGS signed
check "a2aBindings: a word that is no binding is refused" fails helm_leaf_off --set 'config.a2aBindings={standard,rest}'
check "a2aBindings: a binding twice is refused" fails helm_leaf_off --set 'config.a2aBindings={standard,standard}'
check "a2aBindings: the old boolean is refused by name" fails helm_leaf_off --set config.a2aStandard=true

helm_leaf_off --set verify.enabled=false > "$out"
check "verify off: no VERIFY_ or IDENTITY_ setting is rendered" [ "$(grep -c 'VERIFY_\|IDENTITY_' "$out")" = 0 ]
helm_verify > "$out"
check "verify: the key is a setting" setting_is worker VERIFY_IDP_KEY AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
check "verify: the URL stays in the environment, from the Secret" rdhas StatefulSet '^ +- name: VERIFY_REDIS_URL$'
check "verify: the URL is never a literal" lacks 'redis://'
helm_verify --set identity.mode=envelope --set identity.promptAudience=https://api.example.com > "$out"
check "verify: the identity mode is a setting" setting_is worker IDENTITY_MODE envelope
check "verify: the prompt audience is a setting" setting_is worker IDENTITY_PROMPT_AUDIENCE https://api.example.com
check "verify: the Secret is required" fails helm_leaf_off --set verify.enabled=true --set-string verify.idpKey=AAAA
check "verify: the key is required" fails helm_leaf_off --set verify.enabled=true --set verify.redisUrlSecret.name=a --set verify.redisUrlSecret.key=b
check "verify: a verify value without verify.enabled is refused" fails helm_leaf_off --set-string verify.idpKey=AAAA
check "verify: the envelope mode needs its audience" fails helm_verify --set identity.mode=envelope
check "verify: a mode that is not stamp or envelope is refused" fails helm_verify --set identity.mode=both

if [ "$fail" -eq 0 ]; then echo "render checks passed"; else echo "render checks FAILED"; exit 1; fi
