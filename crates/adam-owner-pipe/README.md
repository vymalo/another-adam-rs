# adam-owner-pipe

Named pipes for Windows that **only the user who made them can open**.

A Windows named pipe made with no security descriptor gets a default one that lets `Everyone` read it. A user who can read
the pipe can take a connection from the real client, and read what a command writes. This crate makes the pipe with a
descriptor of its own, and keeps the one place that needs `unsafe` out of
[`adam-git-sandbox`](../adam-git-sandbox/README.md), which stays `forbid(unsafe_code)`.

| What | How |
|---|---|
| Who may open the pipe | a protected DACL with one entry: all access to the SID of the user of the process token. No entry for the system, the administrators or `Everyone` |
| A pipe taken before this process | the first instance is made with `FILE_FLAG_FIRST_PIPE_INSTANCE`: when another process has the name, the call fails, and the server does not start (fail closed) |
| Clients on other machines | refused (`PIPE_REJECT_REMOTE_CLIENTS`) |
| Handles in child processes | not inherited (`bInheritHandle` is false), so a `git` that the server starts does not hold the pipe |
| The name | `\\.\pipe\` and one segment, checked by `validate_name` before any call |

The crate has no log line and never writes a name, a SID or a descriptor anywhere.

## Use

```rust,ignore
let rule = adam_owner_pipe::OwnerOnly::current_user()?;
let first = rule.create(name, true)?; // fails when the name is taken
let next = rule.create(name, false)?; // the instance for the next client
```

`OwnerOnly` exists on Windows only. `validate_name`, `owner_only_sddl` and their errors build everywhere, so their tests run on
Linux.

## What is checked where

| Check | Runs on |
|---|---|
| The name rules; the SDDL has one entry and refuses text that is not a SID | every target (`cargo test -p adam-owner-pipe`) |
| The crate type-checks for Windows | CI, `cargo check --target x86_64-pc-windows-gnu` (`tools/ci/windows-check.sh`) |
| The owner connects; a second first instance is refused; a name that is not a pipe is refused | a Windows runner only (tests in `src/windows.rs`). *Unverified*: not run yet |
| Another user cannot open the pipe | *Unverified*: no test has a second account. It rests on the Windows access check against the DACL above |

Facts about Windows here come from the Microsoft documentation of `CreateNamedPipe` and of security descriptor strings
(*verified* by reading, 2026-12-12; not by a run).

## Tests

```sh
cargo test -p adam-owner-pipe --locked
cargo check -p adam-owner-pipe --target x86_64-pc-windows-gnu --tests --locked
```
