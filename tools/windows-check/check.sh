#!/usr/bin/env bash
# Windows (issue #783, ADR 0114): type-check what the slices have ported for `x86_64-pc-windows-gnu`.
#
# - PORTED crates must check clean, with their tests. adam-git-sandbox is one since slice 4: every file of it has a
#   Windows implementation, and a Unix-only API anywhere in it fails this check.
# - adam-workspace is ported file by file (slices 5 to 7). Its slot directory (safe_fs) is ported since slice 5. It still
#   fails, but only in the files of NOT_YET. An error in any other file, the slot directory included, fails this check.
#   Moving a file out of NOT_YET is the proof that its slice landed; never add one to it. The crate joins PORTED when
#   NOT_YET is empty.
# - adam-engine follows (slice 7).
#
# `self-test` plants a Unix-only import in the client of the sandbox, and in the Windows slot directory of
# adam-workspace, and expects the check to fail for each.
set -euo pipefail
cd "$(dirname "$0")/../.."

# CI sets CARGO_TERM_COLOR=always; the error lines are matched as plain text.
export CARGO_TERM_COLOR=never
TARGET=x86_64-pc-windows-gnu
PORTED='adam-owner-pipe adam-process-job adam-beneath-root adam-git-sandbox'
# Files of adam-workspace that still use Unix-only APIs, and the slice that removes each (ADR 0114):
#   slice 6: disk (statvfs, MetadataExt::blocks), workspace (MetadataExt: mtime, ino)
#   slice 7: environment (PermissionsExt in the PATH search), run_workspace (PermissionsExt in the copy),
#            testing_sandbox (UnixStream), testing_stdio (process_group)
NOT_YET='disk|workspace|environment|run_workspace|testing_sandbox|testing_stdio'

check() {
  local pkg flags
  for pkg in $PORTED; do
    flags=''
    # `server` builds the allocator (a C build) and the binaries, which are Unix only until slice 7: a crate that
    # takes the library, as adam-workspace does, takes it without them.
    [ "$pkg" = adam-git-sandbox ] && flags='--no-default-features'
    echo "windows-check: $pkg must check clean"
    # shellcheck disable=SC2086
    cargo check -p "$pkg" $flags --tests --locked --target "$TARGET" || return 1
  done
  check_workspace
}

# adam-workspace may fail only in the files of NOT_YET.
check_workspace() {
  local out status=0
  echo "windows-check: adam-workspace may fail only in: ${NOT_YET//|/ }"
  # `--color never` and the escape strip: CI's runner colours the lines even with CARGO_TERM_COLOR=never, and
  # a coloured `path: <ESC>error[...]` line would not match the pattern below.
  out=$(cargo check -p adam-workspace --tests --keep-going --locked --target "$TARGET" \
    --message-format short --color never 2>&1) || status=$?
  out=$(sed -E $'s/\x1b\\[[0-9;]*m//g' <<<"$out")
  # An error line is `path:line:col: error[...]`. Errors without a path (cargo, a dependency) are not allowed.
  local errors stray
  errors=$(grep -E ': error(\[|:)' <<<"$out" || true)
  stray=$(grep -Ev "^crates/adam-workspace/src/(${NOT_YET})\.rs:" <<<"$errors" || true)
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
  count=$(grep -c "^crates/adam-workspace/src/.*: error" <<<"$errors" || true)
  echo "windows-check: adam-workspace: $count errors, all in files that are not ported yet"
}

# Plant a Unix-only import at the end of `$1` and expect the check to fail; restore the file.
plant() {
  local file=$1 backup
  backup=$(mktemp)
  cp "$file" "$backup"
  trap 'cp "'"$backup"'" "'"$file"'"' EXIT
  echo 'use std::os::unix::fs::PermissionsExt as _;' >>"$file"
  if check >/dev/null 2>&1; then
    echo "windows-check: self-test: the check passed with a Unix-only import in $file" >&2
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
    plant crates/adam-workspace/src/safe_fs/slot_dir/windows.rs ;;
  *) echo "usage: $0 [check|self-test]" >&2; exit 2 ;;
esac
