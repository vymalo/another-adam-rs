# Use (2)

| Check | Runs on |
|---|---|
| The name rules; the SDDL has one entry and refuses text that is not a SID | every target (`cargo test -p adam-owner-pipe`) |
| The crate type-checks for Windows | CI, `cargo check --target x86_64-pc-windows-gnu` (`tools/ci/windows-check.sh`) |
| The owner connects; a second first instance is refused; a name that is not a pipe is refused; the client accepts a server of its own account and refuses one of another SID; a directory made private keeps working for its user and has one entry | a Windows runner only (tests in `src/windows.rs`). *Unverified*: not run yet |
| `same_account`, the SID shape, the directory SDDL | every target |
| Another user cannot open the pipe | *Unverified*: no test has a second account. It rests on the Windows access check against the DACL above |

Facts about Windows here come from the Microsoft documentation of `CreateNamedPipe` and of security descriptor strings
(*verified* by reading, 2026-12-12; not by a run).
