#!/bin/sh
# ADR 0095, T5: run the stronger tests (property and race suites, behind the `stronger` cargo feature) of every
# store crate that has them, against the databases named by the ADAM_TEST_* variables.
#
#   sh tools/stronger-tests.sh [--quick | --full] [--only memory|sqlite|postgres|mongodb]...
#
#   --quick   (default) 256 sequences of up to 20 operations, 20 race rounds: the local run before a pull request
#   --full    the counts `main` runs: 4096 sequences of up to 80 operations, 200 race rounds
#   --only    run one adapter (repeatable); the default is all four
#
# Needs: cargo and cargo-nextest, and the databases of docs/how-to/testing.md (`docker compose up -d --wait`):
#   ADAM_TEST_POSTGRES_URL  ADAM_TEST_MONGODB_URI   (sqlite and the memory store need nothing)
# A selected adapter whose variable is unset FAILS (ADAM_TEST_REQUIRE_DB=1 is set here, as in CI): a run that skipped
# is not a run. Unselect it with --only.
#
# Environment (all optional, each overrides the mode):
#   ADAM_TEST_SEED       the seed of the run. Unset: this script picks one and prints it. A failure is replayed with
#                        `ADAM_TEST_SEED=<seed> sh tools/stronger-tests.sh` (and the case's own line, printed by the test).
#   ADAM_TEST_CASES      sequences per property        ADAM_TEST_MAX_OPS     operations per sequence
#   ADAM_TEST_RACE_ROUNDS, ADAM_TEST_RACE_WORKERS   the race load (the suite's defaults: 20 rounds, 32 workers)
#   CARGO_TOOLCHAIN      a `+toolchain` for cargo, e.g. CARGO_TOOLCHAIN=+1.100.1 (default: the repository's rustup choice)
#
# Exit status: that of nextest (non-zero when any case failed), 2 for a bad argument.
set -eu

mode=quick
only=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --quick) mode=quick ;;
    --full) mode=full ;;
    --only)
      [ "$#" -ge 2 ] || { echo "stronger-tests: --only needs an adapter" >&2; exit 2; }
      case "$2" in
        memory|sqlite|postgres|mongodb) only="$only $2" ;;
        *) echo "stronger-tests: unknown adapter '$2' (memory, sqlite, postgres, mongodb)" >&2; exit 2 ;;
      esac
      shift
      ;;
    -h|--help) sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "stronger-tests: unknown argument '$1'" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$only" ] || only="memory sqlite postgres mongodb"

case "$mode" in
  quick) cases=256; max_ops=20; rounds=20 ;;
  full) cases=4096; max_ops=80; rounds=200 ;;
esac
ADAM_TEST_CASES="${ADAM_TEST_CASES:-$cases}"
ADAM_TEST_MAX_OPS="${ADAM_TEST_MAX_OPS:-$max_ops}"
ADAM_TEST_RACE_ROUNDS="${ADAM_TEST_RACE_ROUNDS:-$rounds}"

# One seed for every adapter, printed first, so a red run can be replayed.
if [ -z "${ADAM_TEST_SEED:-}" ]; then
  ADAM_TEST_SEED=$(( $(date +%s) % 1000000000 ))
fi
ADAM_TEST_REQUIRE_DB=1
export ADAM_TEST_CASES ADAM_TEST_MAX_OPS ADAM_TEST_RACE_ROUNDS ADAM_TEST_SEED ADAM_TEST_REQUIRE_DB
[ -z "${ADAM_TEST_RACE_WORKERS:-}" ] || export ADAM_TEST_RACE_WORKERS

pkgs=""
features=""
for a in $only; do
  case "$a" in
    memory) crate=adam-store-testkit ;;
    *) crate="adam-store-$a" ;;
  esac
  pkgs="$pkgs -p $crate"
  features="${features:+$features,}$crate/stronger"
done

echo "stronger-tests: mode=$mode seed=$ADAM_TEST_SEED cases=$ADAM_TEST_CASES max_ops=$ADAM_TEST_MAX_OPS race_rounds=$ADAM_TEST_RACE_ROUNDS adapters=$only"
echo "stronger-tests: replay with ADAM_TEST_SEED=$ADAM_TEST_SEED sh tools/stronger-tests.sh --$mode$(for a in $only; do printf ' --only %s' "$a"; done)"

# shellcheck disable=SC2086 # $pkgs and $CARGO_TOOLCHAIN are words on purpose
exec cargo ${CARGO_TOOLCHAIN:-} nextest run --profile stronger --locked $pkgs --features "$features" \
  -E 'binary(~stronger_)'
