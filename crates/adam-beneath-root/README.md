# adam-beneath-root

Opens a directory **beneath a directory that is already held**, on Windows, one component at a time. It refuses every reparse
point (a symlink, a junction, a mount point) at each step.

On Unix [`adam-git-sandbox`](../adam-git-sandbox/README.md) does this with `openat` and `O_NOFOLLOW` (its `cwd` module, through
`rustix`, which needs no `unsafe` in the caller). Windows has no `O_NOFOLLOW`. The equal is `NtCreateFile` with a
`RootDirectory` handle and `FILE_OPEN_REPARSE_POINT`. This crate holds the one call that needs `unsafe` for it, so
`adam-git-sandbox` stays `forbid(unsafe_code)`.

It is a crate of its own, not a module of [`adam-owner-pipe`](../adam-owner-pipe/README.md) or
[`adam-process-job`](../adam-process-job/README.md). It is a third subject (paths, not pipes or processes) with other Windows
features and another review. `adam-workspace` takes it in a later slice of the Windows backend, and should not link a pipe or a
job to do so.

## What an open does

`Dir::open_child(name)`:

1. `check_component(name)`: one plain name. Refused before any call: empty, `.`, `..`, a separator, a colon (a drive, or a stream
   as in `name:stream`), a control character and a wildcard. Also refused: a trailing dot or space, and a name over 255 UTF-16 units.
   A DOS device name (`NUL`, `CON`, `COM1` ...) is refused too, with or without an extension.
2. `NtCreateFile` relative to the held handle, `FILE_OPEN`, `FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT`. The kernel gets the
   name as it is: no Win32 path parsing, no drive, no `..`.
3. The attributes of the opened handle: a reparse point of any kind is refused (`ReparsePoint`), and so is anything that is not a
   directory (`NotDirectory`).
4. The final path of the handle (`GetFinalPathNameByHandleW`) must be exactly one component below the final path of the held
   directory (`Outside`). A short name (`PROGRA~1`) passes: it is the same entry in the same directory.

`Dir::open_root(path)` follows links in `path`: the operator chose it. Its final path is what children are checked against.

Handles are opened with `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`, so holding one does not stop a run from
replacing the directory.

The check ends when the open does. A command that is later given the path as text opens it again, and a swap between the two is
not seen. The same holds on Unix. What the check buys is that the place was a plain directory of the volume a moment before.

## What is checked where

| Check | Runs on |
|---|---|
| `check_component`: the names above | every target (unit tests in `src/component.rs`) |
| The crate type-checks for Windows | CI, `tools/windows-check/check.sh` (through `adam-git-sandbox`) |
| A plain subdirectory opens; a junction or a symlink is refused at the end and on the way; a directory swapped for a junction is refused; `..`, a drive, a stream and a device name are refused; a file and a missing name are not directories | a Windows runner only (tests in `src/windows.rs`, CI job `windows-test`). *Unverified*: not run yet |

Facts about Windows here come from the Microsoft documentation of `NtCreateFile`, `FILE_OPEN_REPARSE_POINT`,
`GetFinalPathNameByHandleW` and the naming of files. They are *verified* by reading on 2026-12-13, not by a run.

## Tests

```sh
cargo test -p adam-beneath-root --locked
cargo check -p adam-beneath-root --target x86_64-pc-windows-gnu --tests --locked
```
