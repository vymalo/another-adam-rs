#!/bin/sh
# Container smoke test of the slim agent image (docker/agent/Dockerfile). The image has no shell, so nothing is
# run inside it with `docker exec`: the checks read `docker inspect` and the host's /proc.
#
#   smoke.sh <image>
#
# It checks that the image refuses to start without an agent folder (exit 78), that with the example folder mounted
# it starts as uid 10001 under tini and serves that folder's card with fail-closed auth: by default no standard A2A
# binding and no docs, and with A2A_BINDINGS=standard and A2A_DOCS=true (ADR 0108) both bindings, the docs and a task
# completed against a stub model (two starts, docker/coder/test/http-smoke.sh), runs `adam-agent` as the child of tini, and exits 0 on SIGTERM
# within 15 s. It also checks that the image holds no shell and no toolchain, and that its binaries are static.
#
# Needs docker, python3, curl and jq, and a Postgres reachable from the host at $DATABASE_URL (default
# postgres://postgres:postgres@127.0.0.1:5432/postgres; CI provides a service container). The container shares the
# host network. MODEL_PORT (18080) and AGENT_PORT (8080) move the ports; AGENT_FOLDER names the folder to mount
# (default dev/agents/assistant/agent); it must be readable by uid 10001.
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <image>" >&2
  exit 2
fi
image=$1
here=$(cd "$(dirname "$0")" && pwd)
coder_tests="$here/../../coder/test"
folder=${AGENT_FOLDER:-$(cd "$here/../../.." && pwd)/dev/agents/assistant/agent}
name=agent-image-smoke
model_port=${MODEL_PORT:-18080}
agent_port=${AGENT_PORT:-8080}
token=smoke-token
database_url=${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/postgres}
fail=0
model_pid=""
work=$(mktemp -d)

cleanup() {
  status=$?
  if [ "$status" -ne 0 ] || [ "$fail" -ne 0 ]; then
    echo "--- container logs ---"
    docker logs "$name" 2>&1 | tail -n 80 || true
  fi
  docker rm -f "$name" >/dev/null 2>&1 || true
  if [ -n "$model_pid" ]; then kill "$model_pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

if [ ! -f "$folder/instructions.md" ]; then
  echo "FAIL $folder/instructions.md does not exist (AGENT_FOLDER is the agent/ folder)"
  exit 1
fi

# No folder, no agent: the binary has no embedded default and says what to set.
code=0
out=$(docker run --rm "$image" 2>&1) || code=$?
if [ "$code" = 78 ]; then ok "the image without ADAM_AGENT_DIR exits 78"; else bad "the image without ADAM_AGENT_DIR exits $code, want 78"; fi
case "$out" in
  *"ADAM_AGENT_DIR is required"*) ok "it names the variable it needs" ;;
  *) bad "its failure does not say that ADAM_AGENT_DIR is required: $out" ;;
esac

# What the image does not carry: no shell, no git, no toolchain. The binaries are static.
for tool in sh bash git cargo node; do
  if docker run --rm --entrypoint "/usr/bin/$tool" "$image" >/dev/null 2>&1 \
     || docker run --rm --entrypoint "/bin/$tool" "$image" >/dev/null 2>&1; then
    bad "the image carries $tool"
  else
    ok "the image has no $tool"
  fi
done
container=$(docker create "$image")
for binary in adam-agent tini; do
  docker cp "$container:/usr/local/bin/$binary" "$work/$binary" >/dev/null
done
docker rm -f "$container" >/dev/null
for binary in adam-agent tini; do
  if file "$work/$binary" | grep -Eq 'statically linked|static-pie linked'; then ok "$binary is static"; else bad "$binary is not static"; fi
done

python3 "$coder_tests/fake-model.py" "$model_port" &
model_pid=$!

# The image's defaults first, then the same image with the standard bindings and the docs opted in (ADR 0108).
start() { # start [extra docker run args...]
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker run -d --name "$name" --network host \
    -v "$folder:/etc/adam/agent:ro" \
    -e ADAM_AGENT_DIR=/etc/adam/agent \
    -e DATABASE_URL="$database_url" \
    -e MODEL_BASE_URL="http://127.0.0.1:$model_port/v1" \
    -e MODEL_API_KEY=smoke-key \
    -e MODEL=fake-model \
    -e MODEL_WIRE="${MODEL_WIRE:-responses}" \
    -e A2A_BEARER_TOKENS="$token" \
    -e PUBLIC_URL="http://127.0.0.1:$agent_port/" \
    -e LISTEN_ADDR="127.0.0.1:$agent_port" \
    "$@" \
    "$image" >/dev/null
}

# The defaults: the liveness, the card of the folder with no standard interface, no standard binding and no docs.
start
EXPECT_STANDARD=false EXPECT_NAME=Assistant EXPECT_SKILL=conversation \
  sh "$coder_tests/http-smoke.sh" "http://127.0.0.1:$agent_port" "$token" || fail=1

# Opted in (A2A_STANDARD, A2A_DOCS): both bindings, the docs, fail-closed auth, and a task the agent answers.
start -e A2A_BINDINGS=standard -e A2A_DOCS=true
EXPECT_STANDARD=true EXPECT_NAME=Assistant EXPECT_SKILL=conversation EXPECT_STATE=TASK_STATE_COMPLETED \
  sh "$coder_tests/http-smoke.sh" "http://127.0.0.1:$agent_port" "$token" || fail=1

# The runtime user, from the image's config and from the process; tini as PID 1 with adam-agent as its child.
user=$(docker inspect --format '{{.Config.User}}' "$image")
if [ "$user" = 10001:10001 ]; then ok "the image runs as 10001:10001"; else bad "the image's user is '$user', want 10001:10001"; fi
pid=$(docker inspect --format '{{.State.Pid}}' "$name")
uid=$(awk '/^Uid:/ {print $2}' "/proc/$pid/status")
if [ "$uid" = 10001 ]; then ok "the process runs as uid 10001"; else bad "the process runs as uid $uid, want 10001"; fi
if [ "$(cat "/proc/$pid/comm")" = tini ]; then ok "tini is PID 1"; else bad "PID 1 is $(cat "/proc/$pid/comm"), want tini"; fi
child=$(cat "/proc/$pid/task/$pid/children" 2>/dev/null | awk '{print $1}')
if [ -n "$child" ] && [ "$(cat "/proc/$child/comm" 2>/dev/null)" = adam-agent ]; then
  ok "adam-agent is the child of tini"
else
  bad "adam-agent is not the child of tini"
fi
if docker logs "$name" 2>&1 | grep -q '"message":"agent files"'; then
  ok "it logged which agent files it runs"
else
  bad "no \`agent files\` line in the logs"
fi

# SIGTERM through tini: a graceful exit, code 0, within 15 s.
started=$(date +%s)
docker stop --timeout 30 "$name" >/dev/null
elapsed=$(( $(date +%s) - started ))
code=$(docker inspect --format '{{.State.ExitCode}}' "$name")
if [ "$code" = 0 ]; then ok "SIGTERM exits 0"; else bad "exit code $code after SIGTERM, want 0"; fi
if [ "$elapsed" -le 15 ]; then ok "SIGTERM shutdown took ${elapsed}s (<= 15 s)"; else bad "SIGTERM shutdown took ${elapsed}s, want <= 15 s"; fi
if docker logs "$name" 2>&1 | grep -qi 'panicked'; then bad "the logs contain a panic"; else ok "no panic in the logs"; fi

if [ "$fail" -eq 0 ]; then echo "agent image smoke passed"; else echo "agent image smoke FAILED"; exit 1; fi
