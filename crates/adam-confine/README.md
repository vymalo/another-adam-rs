# adam-confine

The Unix backends of the `Confine` port of `adam-workspace`: the OS limits on a command that
[ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)
decision 6 asks for. A command is stopped for its own overuse, and **adam is not**.

## What it does

| Backend | Enforces | Needs |
|---|---|---|
| `Rlimits` | `RLIMIT_FSIZE`, `RLIMIT_NOFILE`, `RLIMIT_CPU`, `RLIMIT_AS` (Linux only), `nice` 10, idle I/O priority (Linux), a process group of its own | any Unix, no rights |
| `SystemdScope` | the same minus `RLIMIT_AS`, plus one transient scope per command with `MemoryMax`, `CPUQuota` and `TasksMax` | a systemd user manager that delegates `memory`, `cpu` and `pids` |
| `best_effort()` | `SystemdScope` when the memory controller is delegated, else `Rlimits` | probes once, at start |

`describe()` says what is enforced: `SystemdScope::detect` makes a real scope and **reads the limits back
from its cgroup**, so it reports `Partial` naming `memory`, `cpu share` or `process count` when a distribution does
not delegate that controller. `Rlimits` is always `Partial`: it caps no CPU rate and no process count (**never
`RLIMIT_NPROC`**, which on Linux counts every process of the user), and `RLIMIT_AS` caps the address space, not
resident memory, so a runtime that reserves much address space (a JVM, Node) needs a higher limit there.

```rust
use adam_confine::best_effort;
use adam_workspace::{Confine, ProcessLimits};

let confine = best_effort();
let mut cmd = tokio::process::Command::new("sh");
cmd.arg("-c").arg("make");
let confined = confine.confine(&mut cmd, &ProcessLimits::new().with_memory(2 << 30))?;
// set stdio, spawn, wait ...
// `confined.finish(Ended::from(status)).await` says `Some(Stopped::Memory { .. })` when the OS stopped it.
# Ok::<(), adam_workspace::ConfineError>(())
```

* A command that passes its memory is killed by the kernel; the scope's `Result` is `oom-kill` and `finish` returns
  `Stopped::Memory`. A file over `RLIMIT_FSIZE` is `Stopped::FileSize` (the signal, or a shell's `128 + signal`).
  Neither is an error: the tool tells the model and the run goes on.
* `stop()` kills the whole scope, which a process that left its process group cannot escape. `finish()` resets the
  scope, so none piles up in the user manager.
* The scope's unit is `adam-cmd-<pid>-<n>` under the slice `adam-commands`.

## `unsafe`

Two places, both here; every other crate keeps `forbid(unsafe_code)`. `src/child.rs`: setting a limit in the child needs
`Command::pre_exec`, a closure that makes system calls (`getrlimit`, `setrlimit`, `setpriority`, `ioprio_set`) and
nothing else. `src/helper.rs`: the raw system calls of Landlock, seccomp, `prctl` and `close_range` in the
`adam-sandbox-exec` program, which runs after `exec` in a process of its own (so it may allocate and lock freely).

## Not here

macOS (`DarwinBackground`, with a watchdog for memory) and Windows (`JobObject`) are a separate card; `Enforcement::Partial`
names what a backend leaves out, so they fit the port without changing it. The crate is `cfg(unix)`.

## Tests

`tests/conformance.rs` runs `confine_conformance!` over both backends, and the card's proof: the same 700 MB memory
hog finishes under `NoConfine` and does not under a 256 MB limit. The `scope` cases skip where no user manager makes a
scope; `ADAM_TEST_REQUIRE_SYSTEMD=1` (CI sets it) turns that into a failure and `ci_has_the_full_scope` requires all
three controllers. The process flood runs only against a backend that enforces everything.

```sh
cargo test -p adam-confine
# a machine where the limits are the point: inside a scope of its own
systemd-run --user --scope -p MemoryMax=4G -p TasksMax=4096 cargo test -p adam-confine -- --test-threads 1
```

## The engine process profile

`adam_confine::engine` (Linux, x86-64 and aarch64) is a wall that a process puts on **itself**, for the content process of a
browser engine: code from the network, with only the unix sockets of its own IPC to keep. `engine::apply(&Profile)` sets
`no_new_privs`, then Landlock (the `Profile`'s read-only paths, its read-write folders, no TCP, and from ABI 6 no abstract
socket and no signal outside), then the allow-list filter of `seccomp::build_engine`: `socket` and `socketpair` of `AF_UNIX`
only, `connect`, `sendmsg`/`recvmsg` (`SCM_RIGHTS`), `memfd_create`, threads (`clone` with `CLONE_THREAD` and no `CLONE_NEW*`),
and no `execve`, `fork`, `bind`, `listen`, `accept`, `kill`, `ptrace`, mount or namespace call. A call that is not named fails
with `EPERM` (only another architecture kills). Call it before the first thread; it fails closed (an `Error` means: end the
process). `Profile::system()` names the system paths such a process reads; the list was written from the engine's IPC and
runtime source, not yet from a trace of a running engine (*unverified*). Tests: `tests/engine.rs` runs each case in a child
that applies the profile to itself; `ADAM_TEST_REQUIRE_SANDBOX` makes a kernel without Landlock fail them.

## The command sandbox (ADR 0116)

`Sandbox` (Linux) is a `Confine` that also restricts what a command can read, write, reach and signal. It wraps the
command in the host's `/usr/bin/bwrap` (root-owned, probed at start by running the real wrapper on a canary) for
mount, pid, ipc and network namespaces, and in the `adam-sandbox-exec` helper (ship it next to the app) for Landlock
and a seccomp filter. **The host builds and ships the helper**: `cargo build --release -p adam-confine --bin adam-sandbox-exec`, installed beside the app's executable (a Tauri sidecar), root's or the user's own and not writable by everyone. Without it the sandbox is `Partial` at best.

* `isolation()` says `Full` (all three layers, shown working, **the network off**, a Landlock of ABI 6, which is Linux
  6.12, and a folder that is not the home folder, a system folder or a hidden folder of the home), `Partial(missing)` or
  `None(reason)`. A host offers a mode that never asks only on `Full`. With the network on the sandbox says `Partial`.
* A sandbox that is `None` refuses the command (`ConfineError::Unavailable`); it never runs it bare. A layer that is
  missing is said and not applied (the helper is told), never assumed.
* The network is off unless the host's `NetworkSwitch` is on. The environment is cleared and given back a short list;
  the host's own `PATH`, `HOME`, `TMPDIR` and `LD_*` never reach the command.
* **A login shell runs none of the machine's startup files.** The commands run as `bash -lc`, and a login shell reads
  `/etc/profile` and `/etc/profile.d/*`, which are the desktop's: on Ubuntu 26.04 an input-method script logs through
  `systemd-cat`, which opens the journal's unix socket, which the sandbox refuses, so every command printed "Failed to
  create stream fd: Operation not permitted" before its own output. With a mount namespace `/etc/profile` and
  `/etc/profile.d` are the sandbox's own and empty, and the `PATH` (the toolchains, then the system's) is set before the
  shell starts. Without one (`Partial`) the machine's files still run.
* **The person's cargo configuration does not stop a build.** `~/.cargo/config.toml` is read-only here and cargo reads
  it. The sandbox gives the command environment overrides (they win over the file), **only** where the configuration
  that applies (cargo's own order: the project's `.cargo/config.toml` files, nearest first, then the person's) would
  break in here: `build.target-dir` or `build.build-dir` outside the project become `<project>/target` and
  `<project>/target/build` (a path the project's own file puts inside the project still wins); a `rustc-wrapper` of
  `sccache` or `cachepot` (a cache folder and a socket the sandbox refuses) is switched off; a `[target.<triple>]`
  linker at a path the sandbox hides becomes `cc`; and with the network off `CARGO_NET_OFFLINE=true`, so a crate that
  is not in the cache fails at once with cargo's offline message instead of retrying a download. A variable the host set
  on the command is never replaced, and nothing is made writable that was not. Not covered: `include = [...]` files,
  `[source]` replacements that name a hidden folder, `http.cainfo` at a hidden path with the network on, `cfg(...)`
  tables. `network_off_note(output)` gives the host a sentence for the model when output shows a download that could
  not happen (the host calls it while its switch is off).
* **The sandbox never writes to, restores or deletes anything of the person's.** With a mount namespace the folder's
  `.git` (and a linked worktree's git directory and common directory, and its `.git` file) is mounted **read-only,
  whole**: a command reads history (`status`, `diff`, `log`, run with `GIT_OPTIONAL_LOCKS=0`) and edits files, and
  cannot commit, switch branch or configure; git answers "Read-only file system" and `git_refusal_note(output)` gives
  the text to tell the model. In "never ask" a commit therefore asks: a command that writes to git is one the app asks
  about, outside this mode. The `core.hooksPath` folder and the files the configuration includes, when inside the folder,
  are read-only too; one that does not exist yet, or that is deeper than the folder's top level (its parent could be renamed), is named and the sandbox is `Partial`. Without a mount namespace the
  sandbox is `Partial` and says the folder's git is not protected.
* The git plan is decided once, at `SandboxPolicy::new` (a linked worktree's `.git` file is followed only when its
  directory is outside the folder and names the file back). A `.git` that **appears** where the policy found none makes
  the sandbox `Partial` until the host makes a new policy, with the person's say; nothing is deleted. A repository a
  command creates in a subfolder is not covered by the plan; the app's own git (next point) runs in the sandbox, so a
  repository like that cannot make it run a hook or a filter outside the walls.
* **The app's own git runs in this sandbox.** `adam-code-tools` runs `git` for its file tools (`ls-files`, `rev-parse`,
  `status`, `apply`). When the host attached a sandbox to the local agent (`EngineBuilder::local_agent_governor`, or
  `PersonDir::with_governor`), every one of those runs through the same sandbox (`Confine::confine_host`), **with the
  network off even when the person's `NetworkSwitch` is on**, from the empty environment and the flags it always had
  (`GIT_CONFIG_NOSYSTEM`, `core.hooksPath=/dev/null`, `core.fsmonitor=false`) plus `GIT_OPTIONAL_LOCKS=0`. It **fails
  closed**: a sandbox that cannot be made, or cannot hold the command, gives an error that says git was not run; there
  is no bare fallback. So **`isolation() == Full` implies the app's own git is held too**: a host needs no other check
  to offer a mode that never asks. With no governor, or a governor whose backend is not a sandbox (rlimits, a systemd
  scope), git runs as it did, and in the deployment's git sandbox when `GIT_SANDBOX_SOCKET` is set. The folder's `.git`
  is read-only in there, so a git that must write (a commit) is not one of the file tools' questions.
* **With a sandbox attached, the listing tools never show more than without one.** When git does not answer in the
  sandbox (the sandbox refused it, git did not start, any failure), `list_files`, `find_files` and `search_files` give an
  error: they do not walk the folder, which would show the files the repository's ignore rules hide (a `.env`). The
  only failure that lets the walk go on is git's own "not a git repository", the answer it gives without a sandbox too.
  `git` must be reachable at the sandbox's system `PATH` (`/usr/bin/git`).
* **A folder inside a larger repository** (the common case: the project is a subfolder) keeps the ignore rules of the
  folders above it, and the repository's history stays out of the sandbox. For the host's own git only, the
  `.gitignore` files from the repository's top down to the folder, and the person's global excludes file, are bound
  read-only at their own paths, and git is given a synthetic empty repository (`GIT_DIR`, with `GIT_WORK_TREE` the
  top) that carries a copy of the repository's `info/exclude`. Git then applies the same rules and sees no history, no
  index, no configuration of the repository. The listing is the untracked files no rule hides: a file that is tracked
  **and** matches an ignore rule is shown by a git with the real index and not by this one (less, never more), and
  `status` says everything is untracked. The sandbox stays `Full`: nothing of the real `.git` is mounted.
* A command that starts in a process that is already nicer than 10 (a build at idle priority) still starts: the
  command's niceness is the larger of the two, never a value the process may not set.
* Of the temporary root, only directories the sandbox made (they hold a marker) are ever removed, never one found by its
  name alone.
* `tests/sandbox.rs` runs every escape without the sandbox first (it must work) and then in it. CI sets
  `ADAM_TEST_REQUIRE_SANDBOX=1` where the job's first step finds the runner can make `Full` (job `sandbox`, part of the
  required `lint`). A runner that cannot make `Full` does **not** fail the job: the job says so in a warning and in its
  summary, runs the layers the runner has, and the tests that need `Full` are skipped and named (a skip is printed as a CI
  annotation). So a green `sandbox` job proves `Full` only when it did not warn.
* The `test-util` feature adds `SandboxPolicy::without(Guard)` and `with_bwrap`, for the tests only.

```rust
use adam_confine::{Network, NetworkSwitch, SandboxPolicy, sandbox_best_effort};
use adam_workspace::Confine;

let net = NetworkSwitch::new(Network::Off);
let sandbox = sandbox_best_effort(SandboxPolicy::new("/work", "/app-temp").with_network(net.clone()));
if sandbox.isolation().is_full() { /* offer the never-ask mode */ }
```
