#!/usr/bin/env bash
# Windows (issue #783, ADR 0114): type-check what the slices have ported for `x86_64-pc-windows-gnu`.
#
# - PORTED crates must check clean, with their tests. adam-git-sandbox is one since slice 4: every file of it has a
#   Windows implementation, and a Unix-only API anywhere in it fails this check.
# - adam-workspace and adam-engine follow (slices 5 to 7); they are not checked until the sandbox compiles, because
#   cargo stops at the first crate that fails. They join PORTED when their slice lands.
#
# `self-test` plants a Unix-only import in the client and expects the check to fail.
set -euo pipefail
cd "$(dirname "$0")/../.."

# CI sets CARGO_TERM_COLOR=always; the error lines are matched as plain text.
export CARGO_TERM_COLOR=never
TARGET=x86_64-pc-windows-gnu
PORTED='adam-owner-pipe adam-process-job adam-beneath-root adam-git-sandbox'

check() {
  local pkg flags
  for pkg in $PORTED; do
    flags=''
    # `server` builds the allocator (a C build) and the binaries, which are Unix only until slice 7: a crate that
    # takes the library, as adam-workspace does, takes it without them.
    [ "$pkg" = adam-git-sandbox ] && flags='--no-default-features'
    echo "windows-check: $pkg must check clean"
    # shellcheck disable=SC2086
    cargo check -p "$pkg" $flags --tests --locked --target "$TARGET"
  done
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
