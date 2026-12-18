# adam-owner-pipe: what is checked where

```sh
cargo test -p adam-owner-pipe --locked
cargo check -p adam-owner-pipe --target x86_64-pc-windows-gnu --tests --locked
```

| Check | Runs on |
|---|---|
| name rules; the SDDL has one entry and refuses text that is not a SID; `same_account`; SID shape; the directory SDDL | every target |
| the crate type-checks for Windows | CI, `tools/ci/windows-check.sh` |
| the owner connects; a second first instance is refused; a non-pipe name is refused; the client accepts a server of its own account and refuses another SID; a private directory keeps working for its user and has one entry | a Windows runner only (`src/windows.rs`). *Unverified*: not run yet |
| another user cannot open the pipe | *Unverified*: no test has a second account. It rests on Windows' access check against the DACL |

Facts about Windows come from the Microsoft documentation of `CreateNamedPipe` and security descriptor strings
(*verified* by reading, 2026-12-12, not by a run).
