#!/bin/sh
# A live probe of adam's model wires against real models: does each wire still work end to end?
#
#   # Against the compose mocks first: green offline, nothing to pay for.
#   docker compose up -d --wait mock-openai
#   PROBE_ANTHROPIC_URL=http://127.0.0.1:8081 PROBE_ANTHROPIC_KEY=mock PROBE_ANTHROPIC_MODEL=mock-probe \
#   PROBE_OPENAI_URL=http://127.0.0.1:8081/v1 PROBE_OPENAI_WIRE=chat,responses \
#   PROBE_OPENAI_MODEL=mock-probe PROBE_OPENAI_VISION_MODEL=mock-probe dev/live-probe.sh
#
#   # The real run. The keys come from the environment and are never printed, never written to a file
#   # and never in a command line another process can read (the agent child gets them in its own
#   # environment, and `adam-agent` is non-dumpable, so its /proc/<pid>/environ is closed to others).
#   PROBE_ANTHROPIC_KEY=... PROBE_OPENAI_URL=https://host:8080/v1 PROBE_OPENAI_MODEL=... \
#   PROBE_OPENAI_VISION_MODEL=... dev/live-probe.sh
#
# For each configured target it starts `adam-agent` on the folder dev/agents/probe/agent, speaking that
# target's wire to that target's model, and asks it over A2A (the same path a client takes) for:
#   text    one plain turn that completes with a non-empty answer;
#   tool    one turn in which the model calls the `plan_work` tool, adam runs it, and the model answers
#           with the result in the history (two model calls, a tool step between them);
#   image   one turn with a small PNG attached (only for a target that can see: Anthropic, and the
#           llama.cpp vision model when PROBE_OPENAI_VISION_MODEL is set);
# and for every turn that adam's usage report (`usage/v1`) is present with non-zero tokens.
#
# The probe asserts the FORMAT and never a model's cleverness: an answer must be non-empty, a tool turn
# must contain a tool call and its result, an image turn must complete. Whether the model named the
# colour is printed as a note, not a failure. Anthropic's endpoint is only a request format, so another
# model behind an Anthropic-format proxy is a target like any other.
#
# Targets (a target with its URL or key unset is skipped, with a line saying so):
#   PROBE_ANTHROPIC_KEY            the key; unset skips the target
#   PROBE_ANTHROPIC_URL            https://api.anthropic.com   (`/v1` is added when missing)
#   PROBE_ANTHROPIC_MODEL          claude-haiku-5-5            (it also takes the image turn)
#   PROBE_OPENAI_URL               the OpenAI-compatible base, e.g. https://host:8080/v1; unset skips
#   PROBE_OPENAI_KEY               optional (llama.cpp --api-key)
#   PROBE_OPENAI_MODEL             the text and tool model; unset skips the target
#   PROBE_OPENAI_VISION_MODEL      the model for the image turn; unset skips that turn
#   PROBE_OPENAI_WIRE              chat   a comma list of `chat` and `responses`: each is its own run
# Other:
#   ADAM_AGENT_BIN                 adam-agent on PATH, else target/{release,debug}/adam-agent
#   PROBE_PORT                     18480   the first local port; each agent takes the next
#   PROBE_REQUIRE                  unset   1 = a run with no configured target fails instead of skipping
#   TIMEOUT                        180     seconds to wait for one turn
#   GITHUB_STEP_SUMMARY            when set, a summary table is appended to it (no secrets in it)
#
# Cost: four model calls a target with all three turns (text 1, tool 2, image 1; three without the image turn), each with a few hundred input tokens and well under a
# hundred of output (the agent's cap is 1024). Needs curl, jq and base64.
set -eu

cd "$(dirname "$0")/.."

folder=dev/agents/probe/agent
timeout=${TIMEOUT:-180}
port=${PROBE_PORT:-18480}
require=${PROBE_REQUIRE:-}
token=probe-$$-token # the local A2A bearer: a throwaway for the one process, not a secret of anyone's
usage_uri=https://agents.vymalo.com/a2a/extensions/usage/v1

# A solid red 48x48 PNG (111 bytes).
red_png='iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAAANklEQVR42u3OQQ0AAAgAoetfWls4H2wEoKlXEhISEhISEhISEhISEhISEhISEhISEhISEhK6s98T93mKDkyKAAAAAElFTkSuQmCC'

for tool in curl jq base64; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "dev/live-probe.sh needs $tool" >&2
    exit 69
  }
done

bin=${ADAM_AGENT_BIN:-}
if [ -z "$bin" ]; then
  if command -v adam-agent >/dev/null 2>&1; then
    bin=$(command -v adam-agent)
  elif [ -x target/release/adam-agent ]; then
    bin=target/release/adam-agent
  elif [ -x target/debug/adam-agent ]; then
    bin=target/debug/adam-agent
  fi
fi
[ -n "$bin" ] && [ -x "$bin" ] || {
  echo "no adam-agent binary: set ADAM_AGENT_BIN or run: cargo build -p adam-agent" >&2
  exit 69
}
[ -f "$folder/instructions.md" ] || {
  echo "$folder/instructions.md is missing" >&2
  exit 69
}
bin=$(cd "$(dirname "$bin")" && pwd)/$(basename "$bin")

tmp=$(mktemp -d)
agent_pid=
stop_agent() {
  if [ -n "$agent_pid" ]; then
    kill "$agent_pid" 2>/dev/null || true
    wait "$agent_pid" 2>/dev/null || true
    agent_pid=
  fi
}
cleanup() {
  stop_agent
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

failures=0
passed=0
skipped=0
rows=$tmp/rows.md
: >"$rows"

ok() { echo "  ok    $1"; }
bad() {
  echo "  FAIL  $1"
  failures=$((failures + 1))
}
note() { echo "  note  $1"; }

# start_agent <label> <wire> <base-url> <key> <model> <modalities>
# Starts adam-agent on the probe folder and waits for its card. The key goes into the child's
# environment only; every PROBE_* variable is removed from it.
start_agent() {
  label=$1 wire=$2 base=$3 key=$4 model=$5 modalities=$6
  port=$((port + 1))
  agent_url=http://127.0.0.1:$port
  log=$tmp/agent-$port.log
  (
    for v in $(env | sed -n 's/^\(PROBE_[A-Za-z0-9_]*\)=.*/\1/p'); do unset "$v"; done
    export ADAM_AGENT_DIR="$folder"
    export DATABASE_URL="sqlite://$tmp/agent-$port.db"
    export LISTEN_ADDR="127.0.0.1:$port"
    export PUBLIC_URL="$agent_url/"
    export A2A_BEARER_TOKENS="$token"
    export A2A_BINDINGS=standard # the probe calls the standard JSON-RPC binding with the bearer token (ADR 0108)
    export MODEL_WIRE="$wire"
    export MODEL_BASE_URL="$base"
    export MODEL_API_KEY="$key"
    export MODEL="$model"
    export MODEL_INPUT_MODALITIES="$modalities"
    exec "$bin"
  ) >"$log" 2>&1 &
  agent_pid=$!
  tries=0
  until curl -sf --max-time 3 --noproxy '*' "$agent_url/.well-known/agent-card.json" >/dev/null 2>&1; do
    tries=$((tries + 1))
    if ! kill -0 "$agent_pid" 2>/dev/null || [ "$tries" -gt 60 ]; then
      bad "$label: adam-agent did not come up; its log ends:"
      tail -n 8 "$log" | sed 's/^/        /'
      agent_pid=
      return 1
    fi
    sleep 1
  done
}

# ask <name> <jq-parts-array>: one SendStreamingMessage; the events land in $tmp/events.jsonl.
ask() {
  rpc=$(jq -cn --arg id "probe-$$-$1" --argjson parts "$2" \
    '{jsonrpc: "2.0", id: "1", method: "SendStreamingMessage",
      params: {message: {messageId: $id, role: "ROLE_USER", parts: $parts}}}')
  : >"$tmp/stream.sse"
  rc=0
  code=$(curl -sN --noproxy '*' --max-time "$timeout" -o "$tmp/stream.sse" -w '%{http_code}' \
    -X POST "$agent_url/" \
    -H "Authorization: Bearer $token" \
    -H 'Content-Type: application/json' \
    -H "A2A-Extensions: $usage_uri" \
    -d "$rpc") || rc=$?
  sed -n 's/^data: //p' "$tmp/stream.sse" | jq -c '.' >"$tmp/events.jsonl" 2>/dev/null || : >"$tmp/events.jsonl"
  if [ "$rc" = 28 ]; then
    bad "$1: the task did not end within ${timeout}s"
    return 1
  elif [ "$rc" != 0 ]; then
    bad "$1: curl exit $rc"
    return 1
  elif [ "$code" != 200 ]; then
    bad "$1: the agent answered HTTP $code: $(head -c 300 "$tmp/stream.sse")"
    return 1
  fi
  err=$(jq -r 'select(.error) | .error | "\(.code): \(.message)"' "$tmp/events.jsonl" | head -n 1)
  if [ -n "$err" ]; then
    bad "$1: JSON-RPC error $err"
    return 1
  fi
}

# check_turn <name> <min-calls>: the task completed with words, and adam's usage report is there.
# Sets turn_in / turn_out / turn_calls for the summary.
check_turn() {
  name=$1 min=$2
  state=$(jq -r '(.result.statusUpdate.status.state // .result.task.status.state) // empty' "$tmp/events.jsonl" | tail -n 1)
  if [ "$state" != TASK_STATE_COMPLETED ]; then
    bad "$name: the task ended ${state:-with no state}: $(jq -r '[.. | .text? // empty] | join(" ")' "$tmp/events.jsonl" | tail -c 300)"
    return 1
  fi
  answer=$(jq -r 'select((.result.statusUpdate.status.state // .result.task.status.state) == "TASK_STATE_COMPLETED") | [.. | .text? // empty] | join(" ")' "$tmp/events.jsonl" | tail -n 1)
  if [ -z "$(printf '%s' "$answer" | tr -d '[:space:]')" ]; then
    bad "$name: the task completed with an empty answer"
    return 1
  fi
  jq -c --arg u "$usage_uri" '
    (.result.statusUpdate // empty) as $s
    | select($s.metadata[$u] != null and ($s.metadata[$u].call != null))
    | $s.metadata[$u]' "$tmp/events.jsonl" >"$tmp/calls.jsonl" 2>/dev/null || true
  turn_calls=$(wc -l <"$tmp/calls.jsonl" | tr -d ' ')
  turn_in=$(jq -s '[.[].inputTokens // 0] | add // 0 | round' "$tmp/calls.jsonl")
  turn_out=$(jq -s '[.[].outputTokens // 0] | add // 0 | round' "$tmp/calls.jsonl")
  if [ "$turn_calls" -lt "$min" ]; then
    bad "$name: adam reported $turn_calls model call(s) in usage/v1, expected at least $min"
    return 1
  fi
  if [ "$turn_in" -le 0 ] || [ "$turn_out" -le 0 ]; then
    bad "$name: adam's usage report has zero tokens (in $turn_in, out $turn_out)"
    return 1
  fi
  shown=$(printf '%s' "$answer" | tr '\n' ' ' | cut -c 1-80)
  ok "$name: completed, $turn_calls call(s), usage in $turn_in out $turn_out; \"$shown\""
}

# run_turns <target> <wire> <base> <key> <model> <modalities> <turns>   (turns: any of text tool image)
run_turns() {
  target=$1 wire=$2 base=$3 key=$4 model=$5 modalities=$6 turns=$7
  echo "$target: model $model, wire $wire, turns:$turns"
  start_agent "$target" "$wire" "$base" "$key" "$model" "$modalities" || {
    stop_agent
    return 0
  }
  for turn in $turns; do
    case $turn in
      text)
        parts='[{"text":"Reply with one short sentence about what a durable agent is."}]'
        min=1
        ;;
      tool)
        parts='[{"text":"Call the plan_work tool once with the single item \"probe\", then reply with one short sentence."}]'
        min=2
        ;;
      image)
        parts=$(jq -cn --arg d "$red_png" \
          '[{"text":"What colour fills this image? Answer in one word."},{"raw":$d,"mediaType":"image/png","filename":"red.png"}]')
        min=1
        ;;
    esac
    before=$failures
    if ask "$target-$turn" "$parts" && check_turn "$target $turn" "$min"; then
      case $turn in
        tool)
          # The tool step: adam says "<what the tool does>" when it starts and "<it>: done" when it
          # returns (`plan_work` is "Write the plan"), between the model's two answers.
          if grep -q 'Write the plan: done' "$tmp/stream.sse"; then
            ok "$target tool: the model called plan_work and its result went back"
          else
            bad "$target tool: no finished plan_work step in the stream (the model did not call it, or it failed)"
          fi
          ;;
        image)
          if jq -r '[.. | .text? // empty] | join(" ")' "$tmp/events.jsonl" | grep -qi 'red'; then
            ok "$target image: the answer names the colour"
          else
            note "$target image: the answer does not say red (a model's call, not the wire's)"
          fi
          ;;
      esac
    fi
    verdict=pass
    [ "$failures" = "$before" ] || verdict=FAIL
    [ "$verdict" = pass ] && passed=$((passed + 1))
    printf '| %s | %s | %s | %s | %s | %s | %s |\n' "$target" "$model" "$turn" "$verdict" \
      "${turn_calls:-0}" "${turn_in:-0}" "${turn_out:-0}" >>"$rows"
    turn_calls=0 turn_in=0 turn_out=0
  done
  stop_agent
}

skip() {
  echo "skipped $1: $2"
  skipped=$((skipped + 1))
  printf '| %s | | | skipped | | | %s |\n' "$1" "$2" >>"$rows"
}

configured=0

# ---- Anthropic (the Messages wire)
if [ -z "${PROBE_ANTHROPIC_KEY:-}" ]; then
  skip anthropic "PROBE_ANTHROPIC_KEY is not set"
else
  configured=$((configured + 1))
  a_url=${PROBE_ANTHROPIC_URL:-https://api.anthropic.com}
  a_url=${a_url%/}
  case $a_url in */v1) ;; *) a_url=$a_url/v1 ;; esac
  run_turns anthropic anthropic "$a_url" "$PROBE_ANTHROPIC_KEY" "${PROBE_ANTHROPIC_MODEL:-claude-haiku-5-5}" \
    text,image "text tool image"
fi

# ---- An OpenAI-compatible server (llama.cpp): Chat Completions and/or Responses
if [ -z "${PROBE_OPENAI_URL:-}" ] || [ -z "${PROBE_OPENAI_MODEL:-}" ]; then
  skip openai "PROBE_OPENAI_URL or PROBE_OPENAI_MODEL is not set"
else
  o_url=${PROBE_OPENAI_URL%/}
  for wire in $(printf '%s' "${PROBE_OPENAI_WIRE:-chat}" | tr ',' ' '); do
    case $wire in
      chat | responses) ;;
      *)
        bad "PROBE_OPENAI_WIRE has $wire: use chat and/or responses"
        continue
        ;;
    esac
    configured=$((configured + 1))
    vision=${PROBE_OPENAI_VISION_MODEL:-}
    if [ -z "$vision" ]; then
      run_turns "openai-$wire" "$wire" "$o_url" "${PROBE_OPENAI_KEY:-}" "$PROBE_OPENAI_MODEL" text "text tool"
      skip "openai-$wire image" "PROBE_OPENAI_VISION_MODEL is not set"
    elif [ "$vision" = "$PROBE_OPENAI_MODEL" ]; then
      run_turns "openai-$wire" "$wire" "$o_url" "${PROBE_OPENAI_KEY:-}" "$PROBE_OPENAI_MODEL" text,image "text tool image"
    else
      run_turns "openai-$wire" "$wire" "$o_url" "${PROBE_OPENAI_KEY:-}" "$PROBE_OPENAI_MODEL" text "text tool"
      run_turns "openai-$wire" "$wire" "$o_url" "${PROBE_OPENAI_KEY:-}" "$vision" text,image "image"
    fi
  done
fi

echo
echo "probe: $passed turn(s) passed, $failures failed, $skipped skipped"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Live model probe"
    echo
    echo "| target | model | turn | result | calls | in | out / note |"
    echo "|---|---|---|---|---|---|---|"
    cat "$rows"
    echo
    echo "$passed passed, $failures failed, $skipped skipped."
  } >>"$GITHUB_STEP_SUMMARY"
fi

if [ "$failures" -gt 0 ]; then
  exit 1
fi
if [ "$configured" = 0 ]; then
  echo "no target is configured: set PROBE_ANTHROPIC_KEY and/or PROBE_OPENAI_URL and PROBE_OPENAI_MODEL"
  [ -z "$require" ] || exit 1
fi
