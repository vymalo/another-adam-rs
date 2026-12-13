#!/usr/bin/env bash
# Windows (issue #783, ADR 0114): the tests that run on a Windows runner (CI job `windows-test`). Run it there; on
# another system the Windows-only tests are not built. CI calls this script, and a new Windows test goes into it, never
# only into `.github/workflows/ci.yml`.
#
# - adam-owner-pipe, adam-process-job and adam-beneath-root: the named pipe's access control, a Job Object that takes
#   its child tree with it, the open beneath a handle.
# - adam-git-sandbox: its suites. `--no-default-features`: the server binaries and `tests/relay.rs` are not built here.
#   The tests that need a shell script, a signal or a socket file are Unix only, each with its reason.
# - adam-workspace (slice 7): its unit and integration tests. The git sandbox they use is built by the test itself
#   (`testing_sandbox`), with its defaults. The tests that read `/proc`, make a named pipe in a directory or copy a
#   symbolic link are Unix only, each with its reason.
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo test -p adam-owner-pipe -p adam-process-job -p adam-beneath-root --locked
cargo test -p adam-git-sandbox --no-default-features --locked
# `--no-fail-fast`: one failing suite must not hide the others.
cargo test -p adam-workspace --locked --no-fail-fast
