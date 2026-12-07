#!/bin/sh
# End-to-end test of the coder asking a question set (`questions/v1`), against the compose mocks: a task that
# carries `[mock:choices]` makes the coder ask three questions at once as one set (a data part of
# `application/vnd.vymalo.questions+json` beside the question's lines); the person answers with a data part
# of `application/vnd.vymalo.questions-answer+json`; the coder reads the answers and goes on (its next words
# say what was chosen).
#
#   dev/coder-choices-e2e.sh
#
# Start the stack first (the model `mock-coder` is dev/wiremock/mock-openai/mappings/coder-script.json and
# coder-choices.json; no repository or GitHub is needed for this scenario):
#
#   docker compose --profile app up -d --build --wait postgres mock-openai mock-github git-server coder
#
# Steps:
#   1. The card lists the extensions that make this work: questions/v1, A2UI v1.0 (taking the catalog inline),
#      ui-catalog/v2 and thread-tools/v1.
#   2. SendStreamingMessage "[mock:choices] set up the project" with the catalog in the message's metadata
#      (what the orchestrator sends): the task ends TASK_STATE_INPUT_REQUIRED, the status message is the
#      questions as numbered lines and an `application/vnd.vymalo.questions+json` data part with the three
#      questions (db, auth, deploy).
#   3. A follow-up on the same task with the answer data part (db=pg, auth=keycloak, deploy=compose): the
#      coder's next words are "Going with Postgres, Keycloak and Compose." (the mock answers that only when the
#      tool result it was given holds `chose pg`, which is how the answers read to the model).
#   4. The same task in another conversation, where the message names a catalog this coder has never seen
#      and carries no way to read it: the set needs no catalog, so the question is the same.
# It prints one "ok" or "FAIL" line per check and exits 1 if any failed.
#
# Environment (defaults match compose.yaml on one machine):
#   CODER_URL     http://127.0.0.1:${CODER_PORT:-8080}
#   CODER_TOKEN   dev-token
#   CATALOG_FILE  crates/adam-ui/tests/fixtures/catalog-v9.json        the screen's catalog (a `ui-catalog/v2` document)
#   CATALOG_LOCK  crates/adam-ui/tests/fixtures/catalog-v9.lock.json   its {version, digest}
#   TIMEOUT       120   seconds to wait for a task to stop
#
# Needs curl and jq. Run from anywhere: the script moves to the repository root.
set -eu

cd "$(dirname "$0")/.."

coder=${CODER_URL:-http://127.0.0.1:${CODER_PORT:-8080}}
coder=${coder%/}
token=${CODER_TOKEN:-dev-token}
timeout=${TIMEOUT:-120}
catalog_file=${CATALOG_FILE:-crates/adam-ui/tests/fixtures/catalog-v9.json}
catalog_lock=${CATALOG_LOCK:-crates/adam-ui/tests/fixtures/catalog-v9.lock.json}

for f in "$catalog_file" "$catalog_lock"; do
  if [ ! -f "$f" ]; then
    echo "FAIL $f does not exist"
    exit 1
  fi
done

fail=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

ui_uri=https://agents.vymalo.com/a2a/extensions/ui-catalog/v2
tools_uri=https://agents.vymalo.com/a2a/extensions/thread-tools/v1
a2ui_uri=https://a2ui.org/a2a-extension/a2ui/v1.0
questions_uri=https://agents.vymalo.com/a2a/extensions/questions/v1
catalog_id=$(jq -r '.catalogId' "$catalog_file")
version=$(jq -r '.version' "$catalog_lock")
digest=$(jq -r '.digest' "$catalog_lock")

n=0
# send <rpc body> -> $tmp/events.jsonl, one JSON-RPC response per event.
send() {
  n=$((n + 1))
  stream=$tmp/stream.sse
  : > "$stream"
  curl_rc=0
  code=$(curl -sN --max-time "$timeout" -o "$stream" -w '%{http_code}' \
    -X POST "$coder/" \
    -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    -d "$1") || curl_rc=$?
  if [ "$curl_rc" = 28 ]; then
    bad "the task did not stop within ${timeout}s"
  elif [ "$curl_rc" != 0 ]; then
    bad "SendStreamingMessage: curl exit $curl_rc"
  elif [ "$code" != 200 ]; then
    bad "SendStreamingMessage: HTTP $code: $(head -c 300 "$stream")"
  fi
  sed -n 's/^data: //p' "$stream" | jq -c '.' > "$tmp/events.jsonl" 2>/dev/null || : > "$tmp/events.jsonl"
  rpc_error=$(jq -r 'select(.error) | .error | "\(.code): \(.message)"' "$tmp/events.jsonl" | head -n 1)
  if [ -n "$rpc_error" ]; then bad "the server answered with a JSON-RPC error: $rpc_error"; fi
}

# The message the orchestrator sends for a first turn: the text, and what the screen tells the agent.
# first_message <text> <inline: true|false> <digest the message names>
first_message() {
  jq -n --arg id "choices-e2e-$(date +%s)-$$-$n" --arg ctx "choices-ctx-$(date +%s)-$$-$n" \
    --arg text "$1" --argjson inline "$2" \
    --arg ui "$ui_uri" --arg tools "$tools_uri" --arg a2ui "$a2ui_uri" \
    --arg catalogId "$catalog_id" --argjson version "$version" --arg digest "$3" \
    --slurpfile catalog "$catalog_file" '{
      jsonrpc: "2.0", id: "1", method: "SendStreamingMessage",
      params: {message: {
        messageId: $id, contextId: $ctx, role: "ROLE_USER", parts: [{text: $text}],
        extensions: [$a2ui, $ui],
        metadata: ({
          ($ui): {catalogId: $catalogId, version: $version, digest: $digest, inline: $inline},
          a2uiRendererCapabilities: {"1.0": ({supportedCatalogIds: [$catalogId]}
            + (if $inline then {inlineCatalogs: [$catalog[0]]} else {} end))}})}}}'
}

# last_input_required -> the status of the last update that reached INPUT_REQUIRED.
last_input_required() {
  jq -c 'select((.result.statusUpdate.status.state // .result.task.status.state) == "TASK_STATE_INPUT_REQUIRED")
         | (.result.statusUpdate.status // .result.task.status)' "$tmp/events.jsonl" | tail -n 1
}
task_id() {
  jq -r '(.result.task.id // .result.statusUpdate.taskId) // empty' "$tmp/events.jsonl" | head -n 1
}
context_id() {
  jq -r '(.result.task.contextId // .result.statusUpdate.contextId) // empty' "$tmp/events.jsonl" | head -n 1
}

# --- 1. The card lists the extensions -----------------------------------------------------------
echo "step 1: the card"
code=$(curl -s -o "$tmp/card.json" -w '%{http_code}' --max-time 30 "$coder/.well-known/agent-card.json" || true)
if [ "$code" != 200 ]; then bad "agent card: HTTP $code"; fi
for uri in "$questions_uri" "$ui_uri" "$tools_uri" "$a2ui_uri"; do
  if jq -e --arg u "$uri" '.capabilities.extensions[]? | select(.uri == $u)' "$tmp/card.json" >/dev/null 2>&1; then
    ok "the card lists $uri"
  else
    bad "the card does not list $uri"
  fi
done
if jq -e --arg u "$a2ui_uri" '.capabilities.extensions[] | select(.uri == $u) | .params.acceptsInlineCatalogs == true' "$tmp/card.json" >/dev/null 2>&1; then
  ok "the A2UI entry accepts inline catalogs"
else
  bad "the A2UI entry does not say acceptsInlineCatalogs: true"
fi

# --- 2. Three questions at once, as one form ----------------------------------------------------
echo "step 2: [mock:choices] with the catalog inline"
send "$(first_message '[mock:choices] set up the project' true "$digest")"
status=$(last_input_required)
task=$(task_id)
context=$(context_id)
if [ -n "$status" ]; then ok "the task ended TASK_STATE_INPUT_REQUIRED"; else bad "the task did not end INPUT_REQUIRED"; fi
text=$(printf '%s' "${status:-null}" | jq -r '[.message.parts[]? | .text? // empty] | join(" ")')
case "$text" in
  "Before I start"*"1. Which database?"*"2. Which login?"*"3. Where does it run?"*) ok "the text part is the questions as numbered lines" ;;
  *) bad "the text part is '$text'" ;;
esac
set=$(printf '%s' "${status:-null}" | jq -c '[.message.parts[]? | select(.mediaType == "application/vnd.vymalo.questions+json") | .data] | first // empty')
if [ -n "$set" ]; then ok "the status carries an application/vnd.vymalo.questions+json data part"; else bad "no questions part in the status"; fi
if printf '%s' "${set:-null}" | jq -e '.v == 1 and (.questions | map(.id)) == ["db", "auth", "deploy"] and (.askId | startswith("ask-"))' >/dev/null 2>&1; then
  ok "one set of three questions (db, auth, deploy)"
else
  bad "the set is not one of db, auth, deploy: $set"
fi
ask_id=$(printf '%s' "${set:-null}" | jq -r '.askId // empty')

# --- 3. The person answers, and the coder goes on ---------------------------------------------
echo "step 3: the answers (db=pg, auth=keycloak, deploy=compose) as one answer data part"
if [ -n "$task" ] && [ -n "$ask_id" ]; then
  answer=$(jq -n --arg id "choices-e2e-answer-$(date +%s)-$$" --arg task "$task" --arg ctx "$context" \
    --arg ask "$ask_id" '{
      jsonrpc: "2.0", id: "2", method: "SendStreamingMessage",
      params: {message: {
        messageId: $id, taskId: $task, contextId: $ctx, role: "ROLE_USER",
        parts: [
          {text: "Postgres, Keycloak and Compose"},
          {data: {askId: $ask, answers: [
              {id: "db", choices: ["pg"]}, {id: "auth", choices: ["keycloak"]}, {id: "deploy", choices: ["compose"]}]},
           mediaType: "application/vnd.vymalo.questions-answer+json"}]}}}')
  send "$answer"
  # The coder's next words end the turn: they ask nothing, so the task completes with them (a reply
  # that asked would end INPUT_REQUIRED with the same text).
  said=$(jq -r 'select((.result.statusUpdate.status.state // .result.task.status.state) | IN("TASK_STATE_COMPLETED", "TASK_STATE_INPUT_REQUIRED")) | (.result.statusUpdate.status // .result.task.status) | [.message.parts[]? | .text? // empty] | join(" ")' "$tmp/events.jsonl" | tail -n 1)
  case "$said" in
    *"Going with Postgres, Keycloak and Compose."*) ok "the coder's next words quote the answers: Postgres, Keycloak and Compose" ;;
    *) bad "the coder's next words are '$said', not the ones the answers should bring" ;;
  esac
else
  bad "no task or no set from step 2: the answer cannot be sent"
fi

# --- 4. A screen the coder cannot read: the set is the same ------------------------------------
echo "step 4: [mock:choices] naming a catalog the coder does not hold (no inline catalog, no grant)"
unknown=sha256:$(printf '0%.0s' $(seq 1 64))
send "$(first_message '[mock:choices] set up the project' false "$unknown")"
status=$(last_input_required)
if [ -n "$status" ]; then ok "the task ended TASK_STATE_INPUT_REQUIRED"; else bad "the task did not end INPUT_REQUIRED"; fi
parts=$(printf '%s' "${status:-null}" | jq -r '[.message.parts[]?] | length')
if [ "$parts" = 2 ]; then ok "the question is text and a set: no catalog is needed"; else bad "the status has $parts parts, want 2"; fi
text=$(printf '%s' "${status:-null}" | jq -r '[.message.parts[]? | .text? // empty] | join(" ")')
case "$text" in
  *"1. Which database?"*"Postgres"*"SQLite"*) ok "the options are in the text" ;;
  *) bad "the text does not list the options: $text" ;;
esac

if [ "$fail" -eq 0 ]; then echo "coder choices e2e passed"; else echo "coder choices e2e FAILED"; exit 1; fi
