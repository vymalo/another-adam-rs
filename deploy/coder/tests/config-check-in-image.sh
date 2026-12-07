#!/bin/sh
# The adam.yaml the chart renders is a file the binary accepts (ADR 0099, slice C4).
#
# Renders the chart in the shapes below, takes the adam.yaml of each workload's ConfigMap and runs
# `adam-agent config check (profile coder)` on it in the built image, with the file where the pod mounts it
# (/etc/adam/adam.yaml, found without --config), the per-pod variables the pod has, and a dummy value
# for each `${VAR}` the file names. `config check` is the binary's own start-up validation without
# serving: exit 0, or 78 with every problem.
#
#   deploy/coder/tests/config-check-in-image.sh <image>       (from the repository root; needs helm, docker)
#
# ADAM_CHECK_BIN=<path to adam-agent> checks with a local binary instead of an image: it reads the file
# through --config, so a path that must exist is made under a scratch directory and named by a variable.
# The dummy values are fake and say so; nothing here is a credential.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
chart=$here/..
image=${1:-}
if [ -z "$image" ] && [ -z "${ADAM_CHECK_BIN:-}" ]; then
  echo "usage: $0 <image>" >&2
  exit 2
fi

work=$(mktemp -d)
n=0
trap 'rm -rf "$work"' EXIT
fail=0

# Throwaway keys for the key files the settings name: the binary reads their shape (an App's key is RSA, a signing
# key is ECDSA P-256 or Ed25519). Made here, used here, never a credential.
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$work/ec.pem" 2> /dev/null
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$work/rsa.pem" 2> /dev/null

render() { # render <name> <helm args...>: the render in $work/<name>.yaml
  name=$1
  shift
  helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@" > "$work/$name.yaml"
}

# extract <render> <worker|front> <out>: the adam.yaml of that workload's ConfigMap, as the pod reads it.
extract() {
  awk -v want="$2" '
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
    END { flush() }' "$1" > "$3"
  [ -s "$3" ]
}

# dummy <VAR>: a fake value of the shape the setting needs.
dummy() {
  case $1 in
    MODEL_BASE_URL) echo "https://gateway.invalid/v1" ;;
    DATABASE_URL) echo "postgres://fake-user:fake-password@127.0.0.1:5432/fake" ;;
    ADAM_DATABASE_DIRECT_URL) echo "postgres://fake-user:fake-password@127.0.0.1:5432/fake-direct" ;;
    MEMORY_URL) echo "postgres://fake-user:fake-password@127.0.0.1:5432/fake" ;;
    *) echo "fake-$1-not-a-secret" ;;
  esac
}

# check_file <label> <file> <role>: run `config check` on the file.
check_file() {
  label=$1
  file=$2
  role=$3
  # shellcheck disable=SC2016
  refs=$(grep -oE '\$\{[A-Z0-9_]+\}' "$file" | sed 's/^\${//; s/}$//' | sort -u)
  # Files the settings name must exist, as they do in the pod (a Secret, the run pod template, ...).
  paths=$(grep -oE '/(var/run/secrets|etc/adam)[A-Za-z0-9_./-]*' "$file" | sort -u | grep -vx '/etc/adam/adam.yaml' || true)
  if [ -n "${ADAM_CHECK_BIN:-}" ]; then
    set -- env -i PATH="$PATH" ADAM_PROFILE=coder ROLE="$role" WORKER_ID=coder-0 RUN_POD_NAMESPACE=coder-ns RUN_POD_INSTANCE=coder
    for v in $refs; do set -- "$@" "$v=$(dummy "$v")"; done
    out=$("$@" "$ADAM_CHECK_BIN" config check --config "$file" 2>&1) && rc=0 || rc=$?
  else
    set -- docker run --rm -e ADAM_PROFILE=coder -e ROLE="$role" -e WORKER_ID=coder-0 -e RUN_POD_NAMESPACE=coder-ns -e RUN_POD_INSTANCE=coder
    for v in $refs; do set -- "$@" -e "$v=$(dummy "$v")"; done
    for p in $paths; do
      # One counter for the whole script: each file is made once, read-only (0444, below), and never written again.
      n=$((n + 1))
      case $p in
        *.json) printf '{}' > "$work/path$n" ;;
        */github-app/*.pem) cp "$work/rsa.pem" "$work/path$n" ;;
        *.pem) cp "$work/ec.pem" "$work/path$n" ;;
        *) printf 'fake\n' > "$work/path$n" ;;
      esac
      chmod 0444 "$work/path$n"
      set -- "$@" -v "$work/path$n:$p:ro"
    done
    out=$("$@" -v "$file:/etc/adam/adam.yaml:ro" "$image" config check 2>&1) && rc=0 || rc=$?
  fi
  if [ "$rc" -eq 0 ]; then
    echo "ok   $label: adam-agent config check (profile coder) exits 0 ($(grep -c . "$file") lines, $(printf '%s' "$refs" | grep -c .) references)"
  else
    echo "FAIL $label: adam-agent config check (profile coder) exits $rc"
    printf '%s\n' "$out" | sed 's/^/     /'
    fail=1
  fi
}

# one <name> <helm args...>: render, then check the worker's file (and the front's, with topology=split).
one() {
  name=$1
  shift
  render "$name" "$@"
  extract "$work/$name.yaml" worker "$work/$name.worker.yaml"
  case " $* " in
    *" topology=split "*)
      check_file "$name (the worker)" "$work/$name.worker.yaml" worker
      extract "$work/$name.yaml" front "$work/$name.front.yaml"
      check_file "$name (the front)" "$work/$name.front.yaml" control-plane
      ;;
    *" config.role=control-plane "*) check_file "$name" "$work/$name.worker.yaml" control-plane ;;
    *) check_file "$name" "$work/$name.worker.yaml" all ;;
  esac
}

one default
one split --set topology=split --set 'a2a.push.allowedUrls={hooks.example.com}' --set a2a.cardSigning.secretName=coder-card-key
one control-plane --set config.role=control-plane
one run-pods --set runPods.enabled=true --set 'cache.allowedClaims={shared-cache}'
one database-pool --set database.pool.maxConnections=40 --set database.pool.minConnections=0 \
  --set database.pool.acquireTimeoutMs=5000 --set database.statementTimeoutMs=0 --set database.directUrlSecret.name=coder-db-direct
one reasoning --set-json 'config.modelExtraBody={"reasoning_effort":"medium"}' --set config.modelWire=chat \
  --set config.modelEchoReasoning=reasoning_content --set config.maxProcesses=8 --set config.commandMemoryMax=2GB
one production -f "$chart/examples/production.values.yaml"

if [ "$fail" -eq 0 ]; then
  echo "config check: every rendered adam.yaml passes"
else
  echo "config check: a rendered adam.yaml fails"
  exit 1
fi
