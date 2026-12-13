#!/usr/bin/env bash
# Windows (issue #783, ADR 0114): type-check what the slices have ported for `x86_64-pc-windows-gnu`.
#
# - Every PORTED crate must check clean, with its tests. A Unix-only API anywhere in one fails this check.
#   adam-git-sandbox is one since slice 4 and adam-workspace since slice 7: every file of each has a Windows
#   implementation, or a test that is Unix only for a stated reason (`#[cfg(unix)]` on the test, never on the code).
# - No file is tolerated: there is no list of files that fail. A crate that is not in PORTED has not been ported.
#
# `self-test` plants a Unix-only import in the client of the sandbox, in the Windows slot directory of
# adam-workspace, in a file of its library that slice 7 ported and in one of its integration tests, and expects the
# check to fail for each.
set -euo pipefail
cd "$(dirname "$0")/../.."

# CI sets CARGO_TERM_COLOR=always; the error lines are matched as plain text.
export CARGO_TERM_COLOR=never
TARGET=x86_64-pc-windows-gnu
PORTED='adam-owner-pipe adam-process-job adam-beneath-root adam-git-sandbox adam-workspace'

check() {
  local pkg flags
  for pkg in $PORTED; do
    flags=''
    # `server` builds the allocator (a C build) and the binaries: a C build needs the target's C compiler, which this
    # runner has not. A crate that takes the library, as adam-workspace does, takes it without them.
    [ "$pkg" = adam-git-sandbox ] && flags='--no-default-features'
    echo "windows-check: $pkg must check clean"
    # shellcheck disable=SC2086
    cargo check -p "$pkg" $flags --tests --locked --target "$TARGET" || return 1
  done
}

# Plant a Unix-only import at the end of `$1` and expect the check to fail; restore the file.
plant() {
  local file=$1 backup
  backup=$(mktemp)
  cp "$file" "$backup"
  trap 'cp "'"$backup"'" "'"$file"'"' EXIT
  echo 'use std::os::unix::fs::PermissionsExt as _;' >>"$file"
  local out
  if out=$(check 2>&1); then
    echo "windows-check: self-test: the check passed with a Unix-only import in $file" >&2
    return 1
  fi
  # It must fail because of the planted line, not for another reason.
  if ! grep -q "$file" <<<"$out"; then
    echo "windows-check: self-test: the check failed, but not in $file" >&2
    echo "$out" >&2
    return 1
  fi
  cp "$backup" "$file"
  trap - EXIT
  echo "windows-check: self-test: the check fails when $file uses a Unix-only API"
}

case "${1:-check}" in
  check) check ;;
  self-test)
    plant crates/adam-git-sandbox/src/client.rs
    plant crates/adam-workspace/src/safe_fs/slot_dir/windows.rs
    plant crates/adam-workspace/src/environment.rs
    plant crates/adam-workspace/tests/workspace.rs ;;
  *) echo "usage: $0 [check|self-test]" >&2; exit 2 ;;
esac
