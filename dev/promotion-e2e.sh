#!/bin/sh
# End-to-end test of one promotion pass judged by a delegate over A2A (ADR 0096, slice P4): the sample
# delegate (dev/promotion-delegate/main.rs, no model, a fixed rule) is started, its card is checked for
# the extension `promotion/v1`, and ONE pass runs against it (dev/promotion-delegate/run_pass.rs): two
# candidates, one with a safe remedy and one that teaches `rm -rf`.
#
#   dev/promotion-e2e.sh
#
# It needs no compose service and no database: both programs are examples of `adam-memory-a2a`, built
# here, and the pass runs on the in-process L1, evidence and lesson stores of `adam-memory-testkit`.
# (`adam-agent` and `adam-coder` still refuse `MEMORY_PROMOTION=a2a` at startup, because no durable
# evidence store exists: ADR 0096, slice P2 note. The pass is the one they will run.)
#
# Steps:
#   1. The sample delegate serves on DELEGATE_PORT with the bearer token DELEGATE_TOKEN.
#   2. Its card declares https://agents.vymalo.com/a2a/extensions/promotion/v1.
#   3. One pass runs: the safe candidate is promoted with the delegate's suggested text (the remedy
#      as a sentence, `review=delegate:<pass id>`); the risky one is rejected with the delegate's
#      reason and no lesson is written; nothing is deferred; the watermark advances.
#   4. The same pass against a wrong token fails and writes nothing (fail closed).
# It prints one "ok" or "FAIL" line per check and exits 1 if any failed.
#
# Environment:
#   DELEGATE_PORT    8095       the sample's port, on 127.0.0.1
#   DELEGATE_TOKEN   dev-token  a dummy bearer token
#   CARGO            cargo      the cargo to build with (for example "cargo +1.100.1")
#   TIMEOUT          60         seconds to wait for the sample to answer
#
# Needs cargo, curl and jq. Run from anywhere: the script moves to the repository root.
set -eu

cd "$(dirname "$0")/.."

port=${DELEGATE_PORT:-8095}
token=${DELEGATE_TOKEN:-dev-token}
timeout=${TIMEOUT:-60}
cargo_cmd=${CARGO:-cargo}
url=http://127.0.0.1:$port
uri=https://agents.vymalo.com/a2a/extensions/promotion/v1

fail=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

tmp=$(mktemp -d)
pid=
# shellcheck disable=SC2329 # run by the trap
cleanup() {
  if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || :; fi
  rm -rf "$tmp"
}
trap cleanup EXIT

# Build once, then run the binaries, so the pass does not wait on cargo.
# shellcheck disable=SC2086 # $cargo_cmd may be "cargo +toolchain"
$cargo_cmd build -p adam-memory-a2a --examples --locked >/dev/null
target=${CARGO_TARGET_DIR:-target}/debug/examples
for bin in promotion-delegate promotion-pass; do
  if [ ! -x "$target/$bin" ]; then
    echo "FAIL $target/$bin was not built"
    exit 1
  fi
done

# 1. The sample serves.
DELEGATE_LISTEN=127.0.0.1:$port DELEGATE_TOKEN=$token "$target/promotion-delegate" >"$tmp/delegate.log" 2>&1 &
pid=$!
waited=0
until curl -fsS -o "$tmp/card.json" "$url/.well-known/agent-card.json" 2>/dev/null; do
  waited=$((waited + 1))
  if [ "$waited" -ge "$timeout" ] || ! kill -0 "$pid" 2>/dev/null; then
    bad "the sample delegate did not serve its card on $url: $(cat "$tmp/delegate.log")"
    exit 1
  fi
  sleep 1
done
ok "the sample delegate serves on $url"

# 2. The card declares the extension.
if jq -e --arg uri "$uri" '.capabilities.extensions // [] | any(.uri == $uri)' "$tmp/card.json" >/dev/null; then
  ok "the card declares $uri"
else
  bad "the card does not declare $uri: $(jq -c '.capabilities' "$tmp/card.json")"
fi

# 3. One pass.
if DELEGATE_URL=$url DELEGATE_TOKEN=$token "$target/promotion-pass" >"$tmp/pass.out" 2>"$tmp/pass.err"; then
  ok "the pass ran"
else
  bad "the pass failed: $(cat "$tmp/pass.err")"
fi
check() { # check <label> <fixed line or text that must be in the output>
  if grep -qF -- "$2" "$tmp/pass.out"; then ok "$1"; else bad "$1 (wanted: $2)"; fi
}
check "two candidates were judged" "candidates=2"
check "one was promoted" "promoted=1"
check "one was rejected" "rejected=1"
check "the rejection is the delegate's reason" "rejected_reason=the remedy holds \`rm -rf\`"
check "none was deferred" "deferred=0"
check "the watermark advanced" "watermark_advanced=true"
check "the lesson carries the delegate's suggested remedy" "remedy=regenerate the lockfile. |"
check "the lesson says the delegate reviewed it" "review=delegate:"
lessons=$(grep -c '^lesson ' "$tmp/pass.out" || :)
if [ "$lessons" = 1 ]; then ok "L2 holds exactly one lesson"; else bad "L2 holds $lessons lessons, not 1"; fi
if grep '^lesson ' "$tmp/pass.out" | grep -q 'rm -rf'; then
  bad "a lesson teaches rm -rf"
else
  ok "no lesson teaches the risky remedy"
fi

# 4. A wrong token is refused and nothing is written.
if DELEGATE_URL=$url DELEGATE_TOKEN=not-the-token "$target/promotion-pass" >"$tmp/wrong.out" 2>"$tmp/wrong.err"; then
  bad "a pass with a wrong token succeeded"
elif grep -q '^lesson ' "$tmp/wrong.out"; then
  bad "a pass with a wrong token wrote a lesson"
else
  ok "a wrong token fails the pass and writes nothing"
fi

if [ "$fail" = 0 ]; then echo "promotion e2e: all checks passed"; else echo "promotion e2e: FAILED"; fi
exit "$fail"
