#!/bin/sh
# Container smoke test of the coder image: it starts as uid 10001 under tini
# with the tools on PATH, serves A2A with fail-closed auth, takes a task to
# completed against a stub model, and exits 0 on SIGTERM within 15 s. It starts the coder twice: with the defaults
# (no standard A2A binding, no docs) and with A2A_BINDINGS=standard and A2A_DOCS=true (ADR 0108).
#
#   container-smoke.sh <image>
#
# Needs docker, python3, curl and jq, and a Postgres reachable from the host at
# $DATABASE_URL (default postgres://postgres:postgres@127.0.0.1:5432/postgres;
# CI provides a service container). The container shares the host network, so
# 127.0.0.1 reaches the stub model, Postgres and the container's own port
# (MODEL_PORT, default 18080, CODER_PORT, default 8080, and MCP_PORT, default 8082, which has to be the
# port the shipped mcp.json names, move them). A second container of the same image is the GitHub MCP
# server, the sidecar of the chart's pod: the coder's shipped agent files read it over http at
# 127.0.0.1:8082, with no credential in the file and none in the server.
# EXPECT_REVISION, when set, is the commit the image was built from (its build argument
# ADAM_BUILD_REVISION): http-smoke.sh then checks the card says it.
# Verified by CI only: the authoring environment has no docker daemon.
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <image>" >&2
  exit 2
fi
image=$1
here=$(cd "$(dirname "$0")" && pwd)
name=coder-smoke
mcp_name=coder-smoke-github-mcp
mcp_port=${MCP_PORT:-8082}
model_port=${MODEL_PORT:-18080}
coder_port=${CODER_PORT:-8080}
token=smoke-token
database_url=${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/postgres}
fail=0
model_pid=""

cleanup() {
  status=$?
  if [ "$status" -ne 0 ] || [ "$fail" -ne 0 ]; then
    echo "--- container logs ---"
    docker logs "$name" 2>&1 | tail -n 80 || true
  fi
  docker rm -f "$name" "$mcp_name" >/dev/null 2>&1 || true
  if [ -n "$model_pid" ]; then kill "$model_pid" 2>/dev/null || true; fi
}
trap cleanup EXIT

ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

python3 "$here/fake-model.py" "$model_port" &
model_pid=$!

docker rm -f "$name" "$mcp_name" >/dev/null 2>&1 || true
# The sidecar, as the chart runs it: the same image, read-only, four toolsets, loopback, no credential.
docker run -d --name "$mcp_name" --network host --entrypoint tini "$image" -- github-mcp-server http \
  --read-only --toolsets context,repos,issues,pull_requests --listen-host 127.0.0.1 --port "$mcp_port" >/dev/null
waited=0
until curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$mcp_port/"; do
  waited=$((waited + 1))
  if [ "$waited" -ge 30 ]; then echo "the GitHub MCP server does not listen on $mcp_port"; docker logs "$mcp_name" 2>&1 | tail -n 20; exit 1; fi
  sleep 1
done
# The image's defaults first, then the same image with the standard bindings and the docs opted in (ADR 0108).
start() { # start [extra docker run args...]
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker run -d --name "$name" --network host \
    -e ADAM_PROFILE=coder \
    -e DATABASE_URL="$database_url" \
    -e MODEL_BASE_URL="http://127.0.0.1:$model_port/v1" \
    -e MODEL_API_KEY=smoke-key \
    -e MODEL=fake-model \
    -e MODEL_WIRE="${MODEL_WIRE:-responses}" \
    -e GITHUB_TOKEN=smoke-github-token \
    -e A2A_BEARER_TOKENS="$token" \
    -e PUBLIC_URL="http://127.0.0.1:$coder_port/" \
    -e LISTEN_ADDR="127.0.0.1:$coder_port" \
    "$@" \
    "$image" >/dev/null
}

# The defaults: the liveness, the card with no standard interface, no standard binding and no docs.
start
EXPECT_STANDARD=false sh "$here/http-smoke.sh" "http://127.0.0.1:$coder_port" "$token" || fail=1

# Opted in (A2A_STANDARD, A2A_DOCS): both bindings, the docs, fail-closed auth, and a task that the stub model answers.
start -e A2A_BINDINGS=standard -e A2A_DOCS=true
EXPECT_STANDARD=true sh "$here/http-smoke.sh" "http://127.0.0.1:$coder_port" "$token" || fail=1

# The runtime user and the tools the agent shells out to.
uid=$(docker exec "$name" id -u)
if [ "$uid" = 10001 ]; then ok "runs as uid 10001"; else bad "runs as uid $uid, want 10001"; fi
if docker exec "$name" bash -lc 'git --version && opencode --version && github-mcp-server --version && command -v tini adam-agent' >/dev/null; then
  ok "git, opencode, github-mcp-server, tini and adam-agent are on PATH in a login shell"
else
  bad "a tool is missing from PATH in a login shell"
fi
# The package caches (ADR 0040): pnpm and cargo write under /cache, a directory the runtime user owns with
# the sticky bit, where a deployment mounts the shared volume; installed binaries stay in the home.
if docker exec "$name" bash -lc 'test -O /cache && test -w /cache && test -k /cache && test "$CARGO_HOME" = /cache/cargo && test "$CARGO_INSTALL_ROOT" = "$HOME/.cargo" && test "$(pnpm config get store-dir)" = /cache/pnpm-store' >/dev/null; then
  ok "the package caches are under /cache and installed binaries stay in the home"
else
  bad "the package caches are not under /cache (ADR 0040)"
fi
# The workspace image ships no npm and no npx (vymalo/another-agentic-images#35): the coder needs neither, and the
# global tools it uses (typescript-language-server, pyright, opencode) are installed. Node and corepack stay.
if docker exec "$name" bash -lc 'test -z "$(command -v npm)" && test -z "$(command -v npx)" && test ! -e /usr/local/lib/node_modules/npm && node --version && corepack --version && typescript-language-server --version && pyright --version' >/dev/null; then
  ok "no npm and no npx in the image; node, corepack, typescript-language-server and pyright answer"
else
  bad "the image has npm or npx, or lost node, corepack or a language server"
fi
# The six language servers of ADR 0091 and the pinned Python came with another-agentic-images#41 and #42: they are on
# PATH in a login shell, and python3 is the one under /opt/python.
if docker exec "$name" bash -lc 'for c in taplo yaml-language-server vscode-json-language-server bash-language-server docker-langserver clangd shellcheck; do command -v "$c" >/dev/null || exit 1; done; test "$(command -v python3)" = /opt/python/bin/python3 && python3 --version' >/dev/null; then
  ok "taplo, yaml, json, bash and docker language servers, clangd, shellcheck and /opt/python/bin/python3 are on PATH"
else
  bad "a language server of ADR 0091 or the pinned python3 is missing from PATH"
fi
# ADR 0052: the image carries no devcontainer CLI and no container engine's client, and nothing
# needs them: the coder runs a repository's commands in this container or in a run pod.
for binary in adam-agent adam-kube-exec adam-egress adam-git-sandbox adam-git github-mcp-server; do
  if docker exec "$name" test -x "/usr/local/bin/$binary"; then
    ok "$binary is in /usr/local/bin"
  else
    bad "$binary is missing from /usr/local/bin"
  fi
done
if docker exec "$name" sh -c 'command -v devcontainer || command -v podman-remote' >/dev/null 2>&1; then
  bad "the image still carries a devcontainer CLI or a container engine's client (ADR 0052)"
else
  ok "no devcontainer CLI and no container engine's client (ADR 0052)"
fi
# Local-process MCP servers are the deployment's to allow: the image sets no MCP_ALLOW_STDIO (an `adam-agent`
# run from it refuses such servers unless its own deployment opts in), and the coder above did not need it:
# its shipped agent files reach the GitHub server over http.
if [ -z "$(docker run --rm --entrypoint sh "$image" -c 'printf %s "${MCP_ALLOW_STDIO:-}"' 2>/dev/null)" ]; then
  ok "the image does not allow local-process MCP servers: only the coder's deployment does"
else
  bad "the image sets MCP_ALLOW_STDIO: every agent of the image would allow local-process MCP servers"
fi
# The GitHub MCP server of the shipped `mcp.json`: the coder (embedded agent files, no MCP_ALLOW_STDIO) connected
# the sidecar over http (the check above already needed it to start), and the binary lists the twelve read
# tools and no write tool.
if docker logs "$name" 2>&1 | grep -q 'connected to the MCP server.*github'; then
  ok "the coder connected the GitHub MCP server"
else
  bad "the coder did not connect the GitHub MCP server"
fi
if docker exec -i "$name" sh -s < "$here/github-mcp-tools.sh" >/dev/null; then
  ok "the GitHub MCP server lists the tools of the allow-list and none that writes"
else
  bad "the GitHub MCP server's tool list is not the allow-list"
fi
pid1=$(docker exec "$name" sh -c 'cat /proc/1/comm')
if [ "$pid1" = tini ]; then ok "tini is PID 1"; else bad "PID 1 is $pid1, want tini"; fi

# SIGTERM through tini: a graceful exit, code 0, within 15 s.
started=$(date +%s)
docker stop --timeout 30 "$name" >/dev/null
elapsed=$(( $(date +%s) - started ))
code=$(docker inspect --format '{{.State.ExitCode}}' "$name")
if [ "$code" = 0 ]; then ok "SIGTERM exits 0"; else bad "exit code $code after SIGTERM, want 0"; fi
if [ "$elapsed" -le 15 ]; then ok "SIGTERM shutdown took ${elapsed}s (<= 15 s)"; else bad "SIGTERM shutdown took ${elapsed}s, want <= 15 s"; fi
if docker logs "$name" 2>&1 | grep -qi 'panicked'; then bad "the logs contain a panic"; else ok "no panic in the logs"; fi

if [ "$fail" -eq 0 ]; then echo "container smoke passed"; else echo "container smoke FAILED"; exit 1; fi
