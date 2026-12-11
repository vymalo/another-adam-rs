#!/bin/sh
# ADR 0095, T5: run the stronger tests (property and race suites, behind the `stronger` cargo feature) of every
# store crate that has them, against the databases named by the ADAM_TEST_* variables.
#
#   sh tools/stronger-tests.sh [--quick | --full] [--only memory|sqlite|postgres|mongodb|redis|budgets|faults]...
#
#   --quick   (default) 256 sequences of up to 20 operations, 20 race rounds: the local run before a pull request
#   --full    the counts `main` runs: 4096 sequences of up to 80 operations, 200 race rounds
#   --deep    the nightly run: 8192 sequences of up to 120 operations, 600 race rounds, 32 fault scripts of up to 60
#             operations, 2048 cases per skew profile
#   --only    run one adapter (repeatable); the default is all five and the budgets. `memory` is the in-process stores and
#             references, with the in-folder L1 (the memory ports' models and races, ADR 0095 T6); `postgres`, `mongodb` and
#             `redis` run their L2 `Memory` adapter's model and 32-writer races too. `budgets` is the performance gate
#             of the PostgreSQL store (ADR 0095, T4): `--quick` gates statements only, `--full` statements and latency.
#             `faults` is the wire faults and kills (ADR 0095, T3b): a toxiproxy between the stores and their databases, and
#             the databases' containers killed and started; never in the default selection (below)
#
# Needs: cargo and cargo-nextest, and the databases of docs/how-to/testing.md (`docker compose up -d --wait`):
#   ADAM_TEST_POSTGRES_URL  ADAM_TEST_MONGODB_URI  ADAM_TEST_REDIS_URL   (sqlite and the memory store need nothing)
#   `budgets` also needs the PostgreSQL started with `-c shared_preload_libraries=pg_stat_statements` (the compose
#   stack's server has no such module; docs/how-to/testing.md has the one-line `docker run`).
#   `faults` also needs toxiproxy and the databases' own containers, which the tests kill and start (never a shared
#   database): ADAM_TEST_TOXIPROXY_URL, ADAM_TEST_POSTGRES_CONTAINER, ADAM_TEST_MONGODB_CONTAINER, and, when toxiproxy
#   does not see the databases at the address the tests use, ADAM_TEST_POSTGRES_UPSTREAM and ADAM_TEST_MONGODB_UPSTREAM
#   (`host:port` as toxiproxy sees them); ADAM_TEST_POSTGRES_PROXY_PORT / ADAM_TEST_MONGODB_PROXY_PORT (15432, 17017) are
#   where the proxies listen. `--only faults` sets ADAM_TEST_REQUIRE_TOXIPROXY=1: a missing piece fails, never skips.
# A selected adapter whose variable is unset FAILS (ADAM_TEST_REQUIRE_DB=1 is set here, as in CI): a run that skipped
# is not a run. Unselect it with --only. The budgets run SKIPS (with a message) when `pg_stat_statements` is not
# loaded, unless `--only budgets` names it: then ADAM_TEST_REQUIRE_PG_STAT=1 is set and the run fails instead.
#
# Environment (all optional, each overrides the mode):
#   ADAM_TEST_SEED       the seed of the run. Unset: this script picks one and prints it. A failure is replayed with
#                        `ADAM_TEST_SEED=<seed> sh tools/stronger-tests.sh` (and the case's own line, printed by the test).
#   ADAM_TEST_CASES      sequences per property        ADAM_TEST_MAX_OPS     operations per sequence
#   ADAM_TEST_RACE_ROUNDS, ADAM_TEST_RACE_WORKERS   the race load (the suite's defaults: 20 rounds, 32 workers); the race cases of the
#                        conformance suites run here too and take the same load (ADR 0095, T7)
#   ADAM_TEST_BUDGETS    `statements` (the --quick default) or `all` (--full): what the budgets gate; ADAM_B1_N the timed calls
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
    --deep) mode=deep ;;
    --only)
      [ "$#" -ge 2 ] || { echo "stronger-tests: --only needs an adapter" >&2; exit 2; }
      case "$2" in
        memory|sqlite|postgres|mongodb|redis|budgets|faults) only="$only $2" ;;
        *) echo "stronger-tests: unknown adapter '$2' (memory, sqlite, postgres, mongodb, redis, budgets, faults)" >&2; exit 2 ;;
      esac
      shift
      ;;
    -h|--help) sed -n '2,40p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "stronger-tests: unknown argument '$1'" >&2; exit 2 ;;
  esac
  shift
done
# `budgets` named on the command line must run; in the default selection it may skip.
require_pg_stat=0
case "$only" in *budgets*) require_pg_stat=1 ;; esac
[ -n "$only" ] || only="memory sqlite postgres mongodb redis budgets"

case "$mode" in
  quick) cases=256; max_ops=20; rounds=20; budgets=statements ;;
  full) cases=4096; max_ops=80; rounds=200; budgets=all ;;
  # The nightly run: about three times --full. The fault sweep and the skew profiles are capped by their own variables
  # (each script costs two runs per store call; six skew profiles), so --deep raises those caps too.
  deep) cases=8192; max_ops=120; rounds=600; budgets=all
    ADAM_TEST_FAULT_SCRIPTS="${ADAM_TEST_FAULT_SCRIPTS:-32}"
    ADAM_TEST_FAULT_MAX_OPS="${ADAM_TEST_FAULT_MAX_OPS:-60}"
    ADAM_TEST_SKEW_CASES="${ADAM_TEST_SKEW_CASES:-2048}"
    export ADAM_TEST_FAULT_SCRIPTS ADAM_TEST_FAULT_MAX_OPS ADAM_TEST_SKEW_CASES ;;
esac
ADAM_TEST_BUDGETS="${ADAM_TEST_BUDGETS:-$budgets}"
ADAM_TEST_CASES="${ADAM_TEST_CASES:-$cases}"
ADAM_TEST_MAX_OPS="${ADAM_TEST_MAX_OPS:-$max_ops}"
ADAM_TEST_RACE_ROUNDS="${ADAM_TEST_RACE_ROUNDS:-$rounds}"

# One seed for every adapter, printed first, so a red run can be replayed.
if [ -z "${ADAM_TEST_SEED:-}" ]; then
  ADAM_TEST_SEED=$(( $(date +%s) % 1000000000 ))
fi
ADAM_TEST_REQUIRE_DB=1
export ADAM_TEST_CASES ADAM_TEST_MAX_OPS ADAM_TEST_RACE_ROUNDS ADAM_TEST_SEED ADAM_TEST_REQUIRE_DB ADAM_TEST_BUDGETS
# `faults` is never run by accident: the tests kill the database's container and need the proxy.
case "$only" in
  *faults*) ADAM_TEST_REQUIRE_TOXIPROXY=1; export ADAM_TEST_REQUIRE_TOXIPROXY ;;
esac
if [ "$require_pg_stat" = 1 ]; then
  ADAM_TEST_REQUIRE_PG_STAT=1
  export ADAM_TEST_REQUIRE_PG_STAT
fi
[ -z "${ADAM_TEST_RACE_WORKERS:-}" ] || export ADAM_TEST_RACE_WORKERS

pkgs=""
features=""
# Beside the `stronger_` targets, the conformance races (ADR 0095, T7: the six race cases of `store_conformance!` and the
# `sixteen_writers_*` cases of the memory ports): they take the same `ADAM_TEST_RACE_*` load, so the mode scales them too.
conformance_races='concurrent_commits_single_winner|journal_concurrent_writers_agree|claim_is_exclusive_under_concurrency|pinned_claims_are_exclusive_and_stable_under_concurrency|conversation_race_single_winner|push_claim_is_exclusive_under_concurrency|sixteen_writers_share_one'
filter="(binary(~stronger_) | test(/$conformance_races/))"
for a in $only; do
  case "$a" in
    memory) crates="adam-store-testkit adam-memory-testkit adam-memory" ;;
    redis) crates=adam-memory-redis ;;
    budgets) crates=adam-store-postgres ;;
    faults) crates="adam-store-postgres adam-store-mongodb" ;;
    *) crates="adam-store-$a" ;;
  esac
  for crate in $crates; do
    case " $pkgs " in *" -p $crate "*) ;; *) pkgs="$pkgs -p $crate"; features="${features:+$features,}$crate/stronger" ;; esac
  done
  # The budgets measure the memory's calls too (the `memory` feature of the PostgreSQL store).
  [ "$a" != budgets ] || features="$features,adam-store-postgres/memory"
done
# The budgets target runs only when `budgets` is selected: `--only postgres` is the property, race and fault suites.
case " $only " in
  *" budgets "*) ;;
  *) filter="$filter & !binary(=stronger_budgets)" ;;
esac
# `--only budgets` is the performance gate alone, not the PostgreSQL suites with it.
case "$only" in
  " budgets") filter='binary(=stronger_budgets)' ;;
esac
# The wire faults and the kills need a proxy and containers of their own: they run when `faults` is named, and never
# with the other suites (the others share their databases; these cut and restart one).
wire='binary(=stronger_proxy_faults) | binary(=stronger_kills)'
case " $only " in
  *" faults "*)
    case "$only" in
      " faults") filter="$wire" ;;
      *) filter="($filter) | ($wire)" ;;
    esac
    ;;
  *) filter="($filter) & !($wire)" ;;
esac
# The pooler suite (`adam-store-postgres::pooler`, ADR 0092) is not this run's: it needs PgBouncer in front of the
# server, which `tools/check-pooler.sh` starts and `ci.yml`'s `postgres-pooler` job runs, and its race cases carry
# the conformance names the filter above selects. `ci.yml`'s conformance job excludes it the same way, so a run here
# would fail on `ADAM_TEST_POOLER_URL` under the `ADAM_TEST_REQUIRE_DB=1` this script sets.
filter="$filter & !binary_id(adam-store-postgres::pooler)"

# `--deep` runs three times the work of `--full`: its nextest profile (`.config/nextest.toml`) allows a test an hour, not 20 minutes.
profile=stronger
[ "$mode" != deep ] || profile=stronger-deep

echo "stronger-tests: mode=$mode seed=$ADAM_TEST_SEED cases=$ADAM_TEST_CASES max_ops=$ADAM_TEST_MAX_OPS race_rounds=$ADAM_TEST_RACE_ROUNDS adapters=$only"
echo "stronger-tests: replay with ADAM_TEST_SEED=$ADAM_TEST_SEED sh tools/stronger-tests.sh --$mode$(for a in $only; do printf ' --only %s' "$a"; done)"

# shellcheck disable=SC2086 # $pkgs and $CARGO_TOOLCHAIN are words on purpose
exec cargo ${CARGO_TOOLCHAIN:-} nextest run --profile "$profile" --locked $pkgs --features "$features" \
  -E "$filter"
