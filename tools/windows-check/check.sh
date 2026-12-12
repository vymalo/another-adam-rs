#!/usr/bin/env bash
# Windows (issue #783, ADR 0114): type-check what the slices have ported for `x86_64-pc-windows-gnu`.
#
# - PORTED crates must check clean, with their tests.
# - adam-git-sandbox is ported file by file (ADR 0114, slice plan in the pull request of slice 1). It still fails, but
#   only in the files of NOT_YET. An error in any other file (the transport, the client, a new file) fails
#   this check. Moving a file out of NOT_YET is the proof that its slice landed; never add one to it.
# - adam-workspace and adam-engine are listed as the crates that follow; they are not checked until the sandbox
#   compiles, because cargo stops at the first crate that fails.
#
# `self-test` plants a Unix-only import in the client and expects the check to fail.
set -euo pipefail
cd "$(dirname "$0")/../.."

# CI sets CARGO_TERM_COLOR=always; the error lines are matched as plain text.
export CARGO_TERM_COLOR=never
TARGET=x86_64-pc-windows-gnu
PORTED='adam-owner-pipe'
# Files of adam-git-sandbox that still use Unix-only APIs, and the slice that removes each (ADR 0114):
#   slice 2: config.rs environment.rs protocol.rs subcommand.rs (OS strings as bytes, file modes)
#   slice 3: server.rs (process group and signal: a Job Object)
#   slice 4: cwd.rs (the directory check by descriptor: handle-relative opens)
NOT_YET='config|cwd|environment|protocol|server|subcommand'

check() {
  local pkg out status=0
  for pkg in $PORTED; do
    echo "windows-check: $pkg must check clean"
    cargo check -p "$pkg" --tests --locked --target "$TARGET"
  done

  echo "windows-check: adam-git-sandbox may fail only in: ${NOT_YET//|/ }"
  # `--color never` and the escape strip: CI's runner colours the lines even with CARGO_TERM_COLOR=never, and
  # a coloured `path: <ESC>error[...]` line would not match the pattern below.
  out=$(cargo check -p adam-git-sandbox --no-default-features --locked --target "$TARGET" \
    --message-format short --color never 2>&1) || status=$?
  out=$(sed -E $'s/\x1b\\[[0-9;]*m//g' <<<"$out")
  # An error line is `path:line:col: error[...]`. Errors without a path (cargo, a dependency) are not allowed.
  local errors stray
  errors=$(grep -E ': error(\[|:)' <<<"$out" || true)
  stray=$(grep -Ev "^crates/adam-git-sandbox/src/(${NOT_YET})\.rs:|could not compile" <<<"$errors" || true)
  stray=$(grep -v '^$' <<<"$stray" || true)
  if [ -n "$stray" ]; then
    echo "windows-check: errors outside the files that are not ported yet:" >&2
    echo "$stray" >&2
    return 1
  fi
  if [ "$status" -ne 0 ] && [ -z "$errors" ]; then
    echo "windows-check: cargo failed with no error line; the output follows" >&2
    echo "$out" >&2
    return 1
  fi
  local count
  count=$(grep -c "^crates/adam-git-sandbox/src/.*: error" <<<"$errors" || true)
  if [ "$status" -eq 0 ]; then
    echo "windows-check: adam-git-sandbox checks clean: add it to PORTED and empty NOT_YET"
  else
    echo "windows-check: adam-git-sandbox: $count errors, all in files not ported yet"
  fi
}

case "${1:-check}" in
  check) check ;;
  self-test)
    cp crates/adam-git-sandbox/src/client.rs /tmp/windows-check-client.rs.bak
    trap 'cp /tmp/windows-check-client.rs.bak crates/adam-git-sandbox/src/client.rs' EXIT
    echo 'use std::os::unix::fs::PermissionsExt as _;' >> crates/adam-git-sandbox/src/client.rs
    if check >/dev/null 2>&1; then
      echo "windows-check: self-test: the check passed with a Unix-only import in the client" >&2
      exit 1
    fi
    echo "windows-check: self-test: the check fails when a ported file uses a Unix-only API" ;;
  *) echo "usage: $0 [check|self-test]" >&2; exit 2 ;;
esac
