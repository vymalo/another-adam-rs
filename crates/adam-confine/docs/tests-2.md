# Tests (2)

`Sandbox` (Linux) is a `Confine` that also restricts what a command can read, write, reach and signal. It wraps the
command in the host's `/usr/bin/bwrap` (root-owned, probed at start by running the real wrapper on a canary) for
mount, pid, ipc and network namespaces, and in the `adam-sandbox-exec` helper (ship it next to the app) for Landlock
and a seccomp filter. **The host builds and ships the helper**: `cargo build --release -p adam-confine --bin adam-sandbox-exec`, installed beside the app's executable (a Tauri sidecar), root's or the user's own and not writable by everyone. Without it the sandbox is `Partial` at best.
