# The command sandbox (ADR 0116)

This page is the Linux sandbox; [macOS](sandbox-macos.md) has the same API over Seatbelt.

`Sandbox` is a `Confine` that also restricts what a command can read, write, reach and signal. It
wraps the command in the host's root-owned `/usr/bin/bwrap` (mount, pid, ipc and network namespaces; probed at
start on a canary) and in the `adam-sandbox-exec` helper (Landlock and seccomp). **The host builds and ships the
helper** (`cargo build --release -p adam-confine --bin adam-sandbox-exec`) beside the app, not writable by
everyone. Without it: at best `Partial`.

- `isolation()` is `Full` (all three layers shown working, **network off**, Landlock ABI 6 = Linux 6.12, a work
  folder that is not home, a system folder or a hidden folder), `Partial(missing)` or `None(reason)`. Offer a
  mode that never asks only on `Full`. A `None` sandbox refuses the command (`ConfineError::Unavailable`); a
  missing layer is said, never assumed.
- The temporary root (`SandboxPolicy::new`) is a folder of the host's own, private to the user: it is set to `0700`.
  A link, another user's folder or a shared one (the sticky bit, as `/tmp` has) is refused and left as it is, so the
  sandbox is not `Full` and refuses the command.
- The network is off unless `NetworkSwitch` is on. The environment is cleared; the host's `PATH`, `HOME`,
  `TMPDIR` and `LD_*` never reach the command.
- **No startup files of the machine run.** With a mount namespace `/etc/profile` and `/etc/profile.d` are empty
  and `PATH` is set before the shell starts (a desktop script otherwise failed on the journal socket).
- Details: [git](sandbox-git.md), [cargo](sandbox-cargo.md). The process-wide profile is
  [the engine-process profile](../../../docs/reference/engine-process-profile.md): `enter_current_process`
  confines the calling process and never returns half confined.

Tests: [unsafe and tests](unsafe-and-tests.md).
