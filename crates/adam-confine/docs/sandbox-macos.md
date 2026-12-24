# The command sandbox on macOS

`Sandbox` on macOS runs a command under Seatbelt, through the system's `/usr/bin/sandbox-exec`. A host uses the
API it uses on Linux: `SandboxPolicy`, `NetworkSwitch` and `sandbox_best_effort`. There is no helper to ship.

| A command may | |
|---|---|
| read | the system, the developer tools, Homebrew's programs, the toolchains under the home folder, the work folder |
| write | the work folder except its git, and a private temporary and home folder that go with the command |
| reach | nothing with the network off; IP with it on. No unix socket of another program |
| signal and inspect | its own processes |

Everything else is refused, because the profile starts from `(deny default)`. That covers the rest of the home
folder, even its names, and the services that would act for the command: `launchd`, the keychain, the
pasteboard and Apple events. A set-user-id program (`sudo`, `ps`) does not start.

`(deny default)` alone does not hide the arguments and the environment of the person's other processes (*verified*
2026-12-24 on macOS 26.7.3). So the profile also denies `process-info*` and `sysctl*` by name, then allows a short
list.

`mktemp` and the developer tools ignore `TMPDIR` and use the person's folder under `/var/folders`. Each command gets
a folder of its own inside it, through `DIRHELPER_USER_DIR_SUFFIX`, and it goes with the command.

## It is never `Full`

`isolation()` is `Partial`, and names why, or `None(reason)`, and then the command is refused. A host offers a mode
that never asks only on `Full`, so it does not offer one on macOS.

- There is no process namespace. A process that leaves the command's group can outlive it, still in the sandbox.
- The private temporary folder has no size limit.
- Apple calls `sandbox-exec` deprecated (its manual page, *verified* 2026-12-24 on macOS 26.7.3).
  A start-up probe runs it on canaries, so a macOS without it gives `None`.

## Limits

A command also gets the limits of `DarwinBackground`. Background priority makes a build slower: macOS gives such a
process less CPU, disk and network than what the person is using.

An app that is itself in the App Sandbox may not be able to start `sandbox-exec` (*unverified*). The probe then
fails and the sandbox is `None`.
