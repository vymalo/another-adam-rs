# Windows (2)

The crate checks for Windows, with its tests: `cargo xtask check windows-check` fails when any file uses a Unix-only API. The server
binary (`adam-git-sandbox`) builds on Windows since slice 7 of the Windows backend (#783). It stops on Ctrl-C, Ctrl-Break, console close, logoff or
system shutdown, as Windows has no SIGTERM, and each command ends with its Job Object. `adam-workspace` builds it for its own tests (`testing_sandbox`).
`tests/relay.rs`, which runs the two binaries with a shell, stays Unix only. In `tests/server.rs` a test that needs a shell
script, a signal or a socket file is Unix only, each with its reason. The others run on a Windows runner (CI job `windows-test`,
`cargo test -p adam-git-sandbox --no-default-features`). Their result stays *unverified* until the job has run.
