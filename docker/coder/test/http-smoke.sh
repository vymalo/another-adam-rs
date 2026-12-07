#!/bin/sh
# HTTP-level smoke test of a running adam-agent (either profile): liveness, the public agent
# card and fail-closed authentication, in one of two modes (ADR 0108):
#   EXPECT_STANDARD=false (the default, what the image serves with no opt-in): the card lists no interface, and none of
#     the standard bindings, Swagger UI, the OpenAPI document or the aliases of earlier drafts is served, with a token
#     or without; a bearer token is no credential on /rpc.
#   EXPECT_STANDARD=true (the agent started with A2A_BINDINGS=standard and A2A_DOCS=true): the card lists JSONRPC then
#     HTTP+JSON at one URL, Swagger UI and the OpenAPI document are public (ADR 0031), both bindings fail closed, the
#     aliases are 404, and one task whose model answers in text completes.
# Works against the container (container-smoke.sh, agent-smoke.sh, docker/agent/test/smoke.sh start it in each mode)
# or a locally started binary.
#
#   http-smoke.sh <base-url> <bearer-token>
#
# The model behind the agent must be docker/coder/test/fake-model.py, which
# answers "Nothing to do." without calling a tool. That reply asks nothing and the coder has no
# repository work to deliver, so the task completes with that text (a reply that asks, or work left
# undelivered in a repository, would wait for the person: input-required). A general agent
# (adam-agent) answers the same way.
#
# What the agent is says what is expected (the defaults are the coder's):
#   EXPECT_STANDARD  false                     true when the agent was started with A2A_BINDINGS=standard and A2A_DOCS=true
#   EXPECT_NAME   Adam                         the name on the agent card
#   EXPECT_SKILL  coding-task                  a skill id the card lists
#   EXPECT_STATE  TASK_STATE_COMPLETED         the state the task reaches
#   EXPECT_REVISION  (unset)                   the commit the image was built from (its build argument
#                                              ADAM_BUILD_REVISION): the card's version must end with
#                                              +<its first 7 characters> and `build/v1` must say it whole.
#                                              Unset, the version only has to carry build metadata (+...).
# Needs curl and jq.
set -eu

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <base-url> <bearer-token>" >&2
  exit 2
fi
base=${1%/}
token=$2
expect_name=${EXPECT_NAME:-Adam}
expect_skill=${EXPECT_SKILL:-coding-task}
expect_state=${EXPECT_STATE:-TASK_STATE_COMPLETED}
standard=${EXPECT_STANDARD:-false}
case "$standard" in true|false) ;; *) echo "EXPECT_STANDARD is true or false, got '$standard'" >&2; exit 2 ;; esac
fail=0
body=$(mktemp)
trap 'rm -f "$body"' EXIT

ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

status() { # status <curl args...> -> HTTP status code (body in $body)
  curl -s -o "$body" -w '%{http_code}' --max-time 30 "$@" || true
}

# Liveness: 200 within 60 s of start.
deadline=$(( $(date +%s) + 60 ))
code=000
while [ "$(date +%s)" -lt "$deadline" ]; do
  code=$(status "$base/healthz")
  [ "$code" = 200 ] && break
  sleep 1
done
if [ "$code" = 200 ]; then ok "GET /healthz is 200"; else bad "GET /healthz is $code, want 200 within 60 s"; fi

# The agent card is public (no token) and names the agent and its skill.
code=$(status "$base/.well-known/agent-card.json")
if [ "$code" = 200 ] && [ "$(jq -r '.name' "$body")" = "$expect_name" ]; then
  ok "the agent card is public and names the agent $expect_name"
else
  bad "agent card: status $code, name $(jq -r '.name' "$body" 2>/dev/null || echo '?'), want $expect_name"
fi
if jq -e --arg skill "$expect_skill" '.skills[] | select(.id == $skill)' "$body" >/dev/null 2>&1; then
  ok "the agent card lists the $expect_skill skill"
else
  bad "the agent card lacks the $expect_skill skill"
fi
if jq -e '(.securitySchemes // .security_schemes // {}) | length > 0' "$body" >/dev/null 2>&1; then
  ok "the agent card declares a security scheme"
else
  bad "the agent card declares no security scheme"
fi

# The card says which build answers (the version's build metadata) and which agent files it runs
# (`build/v1`, ADR 0028): a thread export can then tell which build produced an answer.
version=$(jq -r '.version // empty' "$body" 2>/dev/null || true)
if [ -n "${EXPECT_REVISION:-}" ]; then
  short=$(printf '%s' "$EXPECT_REVISION" | cut -c1-7)
  case "$version" in
    *+"$short") ok "the card's version $version ends with the build's revision +$short" ;;
    *) bad "the card's version is '$version', want build metadata +$short" ;;
  esac
  got=$(jq -r '.capabilities.extensions[]? | select(.uri == "https://agents.vymalo.com/a2a/extensions/build/v1") | .params.revision' "$body" 2>/dev/null || true)
  if [ "$got" = "$EXPECT_REVISION" ]; then ok "build/v1 says the revision $got"; else bad "build/v1 says revision '$got', want $EXPECT_REVISION"; fi
else
  case "$version" in
    *+?*) ok "the card's version $version carries build metadata" ;;
    *) bad "the card's version is '$version', want semver build metadata (+<revision> or +unknown)" ;;
  esac
fi
if jq -e '.capabilities.extensions[]? | select(.uri == "https://agents.vymalo.com/a2a/extensions/build/v1") | .params.folderDigest | startswith("sha256:")' "$body" >/dev/null 2>&1; then
  ok "build/v1 says the digest of the agent files"
else
  bad "build/v1 does not say a sha256 folderDigest"
fi

# The standard bindings are an opt-in (ADR 0108): two interfaces at the same URL, JSON-RPC first (clients that take the
# first are unchanged), or none.
if [ "$standard" = true ]; then
  if [ "$(jq -r '[.supportedInterfaces[].protocolBinding] | join(",")' "$body" 2>/dev/null)" = "JSONRPC,HTTP+JSON" ] \
    && [ "$(jq -r '[.supportedInterfaces[].url] | unique | length' "$body" 2>/dev/null)" = 1 ]; then
    ok "the card lists JSONRPC then HTTP+JSON, at one URL"
  else
    bad "the card's interfaces are $(jq -c '.supportedInterfaces' "$body" 2>/dev/null || echo '?'), want JSONRPC then HTTP+JSON at one URL"
  fi
else
  if [ "$(jq -c '(.supportedInterfaces // [])' "$body" 2>/dev/null)" = "[]" ]; then
    ok "the card lists no standard interface (A2A_STANDARD is off)"
  else
    bad "the card's interfaces are $(jq -c '.supportedInterfaces' "$body" 2>/dev/null || echo '?'), want none without A2A_STANDARD"
  fi
fi

if [ "$standard" = true ]; then
  # Swagger UI and the OpenAPI document are public (no token) and the page loads nothing from elsewhere.
  headers=$(mktemp)
  code=$(status -D "$headers" "$base/docs/")
  if [ "$code" = 200 ] && grep -qi '^content-security-policy: default-src .none.' "$headers" && grep -q 'swagger-ui-bundle.js' "$body"; then
    ok "GET /docs/ is public Swagger UI under a self-only CSP"
  else
    bad "GET /docs/: status $code, headers: $(tr '\r\n' '  ' < "$headers" | head -c 400)"
  fi
  rm -f "$headers"
  code=$(status "$base/docs/swagger-ui-bundle.js")
  if [ "$code" = 200 ]; then ok "Swagger UI's script is served from the image"; else bad "GET /docs/swagger-ui-bundle.js is $code"; fi
  code=$(status "$base/openapi.json")
  if [ "$code" = 200 ] && [ "$(jq -r '.openapi' "$body" 2>/dev/null)" = 3.1.0 ] \
    && jq -e '.paths["/message:send"].post and .paths["/"].post and .components.securitySchemes.bearer' "$body" >/dev/null 2>&1; then
    ok "GET /openapi.json is public and documents both bindings and the bearer scheme"
  else
    bad "GET /openapi.json: status $code, body: $(head -c 300 "$body")"
  fi
else
  # Off: nothing documents or serves the standard bindings; the routes are not there (404 with a token, 401 without,
  # the auth layer answering first), never 200.
  for path in /docs/ /docs/swagger-ui-bundle.js /openapi.json; do
    code=$(status "$base$path")
    if [ "$code" = 401 ] || [ "$code" = 404 ]; then ok "GET $path is not served without A2A_STANDARD ($code)"; else bad "GET $path is $code without A2A_STANDARD, want 401 or 404"; fi
    code=$(status -H "Authorization: Bearer $token" "$base$path")
    if [ "$code" = 404 ]; then ok "GET $path with the token is 404"; else bad "GET $path with the token is $code, want 404"; fi
  done
fi

rpc='{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{"message":{"messageId":"smoke-1","role":"ROLE_USER","parts":[{"text":"Say nothing."}]}}}'

if [ "$standard" = true ]; then
  # Fail closed: no token, a wrong token, a token that is a prefix of the real one.
  code=$(status -X POST -H 'Content-Type: application/json' -d "$rpc" "$base/")
  if [ "$code" = 401 ]; then ok "POST / without a token is 401"; else bad "POST / without a token is $code, want 401"; fi
  code=$(status -X POST -H 'Content-Type: application/json' -H 'Authorization: Bearer wrong-token' -d "$rpc" "$base/")
  if [ "$code" = 401 ]; then ok "POST / with a wrong token is 401"; else bad "POST / with a wrong token is $code, want 401"; fi
  code=$(status -X POST -H 'Content-Type: application/json' -H "Authorization: Bearer $(printf '%s' "$token" | cut -c1-1)" -d "$rpc" "$base/")
  if [ "$code" = 401 ]; then ok "POST / with a token prefix is 401"; else bad "POST / with a token prefix is $code, want 401"; fi
  code=$(status "$base/tasks")
  if [ "$code" = 401 ]; then ok "GET /tasks (HTTP+JSON) without a token is 401"; else bad "GET /tasks without a token is $code, want 401"; fi
  code=$(status -H "Authorization: Bearer $token" "$base/tasks")
  if [ "$code" = 200 ]; then ok "GET /tasks (HTTP+JSON) with the token is 200"; else bad "GET /tasks with the token is $code, want 200"; fi
  code=$(status "$base/some/other/path")
  if [ "$code" = 401 ] || [ "$code" = 404 ]; then ok "an unknown route is not served ($code)"; else bad "an unknown route is $code"; fi
  # The aliases of earlier drafts are gone, with the token too.
  code=$(status -X POST -H 'Content-Type: application/json' -H "Authorization: Bearer $token" -d '{}' "$base/message/send")
  if [ "$code" = 404 ]; then ok "the alias /message/send is 404"; else bad "the alias /message/send is $code, want 404"; fi
else
  # Off: no JSON-RPC at POST /, no HTTP+JSON, with the token or without. The bearer is no credential on /rpc, and without
  # VERIFY_REDIS_URL there is no /rpc: no answer of 2xx in any case.
  code=$(status -X POST -H 'Content-Type: application/json' -d "$rpc" "$base/")
  if [ "$code" = 401 ]; then ok "POST / without a token is 401"; else bad "POST / without a token is $code, want 401"; fi
  for target in "/" "/message:send" "/rpc/procedure.sendMessage"; do
    code=$(status -X POST -H 'Content-Type: application/json' -H "Authorization: Bearer $token" -d "$rpc" "$base$target")
    case "$code" in
      2??) bad "POST $target with the token is $code: the standard bindings are served without A2A_STANDARD" ;;
      *) ok "POST $target with the token is not served ($code)" ;;
    esac
  done
  code=$(status "$base/tasks")
  if [ "$code" = 401 ]; then ok "GET /tasks without a token is 401"; else bad "GET /tasks without a token is $code, want 401"; fi
  code=$(status -H "Authorization: Bearer $token" "$base/tasks")
  if [ "$code" = 404 ]; then ok "GET /tasks with the token is 404 (no HTTP+JSON binding)"; else bad "GET /tasks with the token is $code, want 404"; fi
  code=$(status "$base/some/other/path")
  if [ "$code" = 401 ] || [ "$code" = 404 ]; then ok "an unknown route is not served ($code)"; else bad "an unknown route is $code"; fi
fi

if [ "$standard" = true ]; then
  # A task with the token: the text-only model answers, asks nothing and leaves no work behind, so the
  # task is done (the coder's and a general agent's alike).
  code=$(status -X POST -H 'Content-Type: application/json' -H "Authorization: Bearer $token" -d "$rpc" "$base/")
  state=$(jq -r '.result.task.status.state // .result.status.state // empty' "$body" 2>/dev/null || true)
  text=$(jq -r '[.. | .text? // empty] | join(" ")' "$body" 2>/dev/null || true)
  if [ "$code" = 200 ] && [ "$state" = "$expect_state" ]; then
    ok "SendMessage leaves the task in $expect_state"
  else
    bad "SendMessage: status $code, state '$state', want $expect_state, body: $(head -c 400 "$body")"
  fi
  case "$text" in
    *"Nothing to do."*) ok "the task carries the model's text" ;;
    *) bad "the task does not carry the model's text: '$text'" ;;
  esac
fi

if [ "$fail" -eq 0 ]; then echo "http smoke passed"; else echo "http smoke FAILED"; exit 1; fi
