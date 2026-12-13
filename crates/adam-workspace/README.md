# adam-workspace

Per-run git worktrees, push and pull requests for coding agents. git is the
durable artifact: a run's result is a pushed branch and a pull request. A run's workspace holds
several repositories and scratch projects ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#a-runs-workspace-slots-scratch-projects-and-the-copy-between-them)).

## Where it sits

The **workspace and code-host layer** of the coder agent, used by
[`adam-coder`](../../crates/adam-coder/README.md) (and by anything that wants isolated
worktrees). It defines three ports, `GitCredentials`, `CodeHost` and `Environment` (where a run's
processes run, [below](#where-a-runs-processes-run-the-environment-port)), and ships
the implementations that need no network in the same crate (`StaticToken`, `ScopedToken`, `HostScoped`;
`MemoryCodeHost` for tests; `Local`). The GitHub adapter (`GitHub`, `GitHubApp`) is the crate
[`adam-code-host-github`](../adam-code-host-github/README.md), so this crate compiles neither `reqwest` nor a
TLS provider. Nothing implementation-specific appears in a trait signature. It has no default feature; `test-util`
adds `MemoryCodeHost`. It shells out to the `git` CLI so mirrors, worktrees and
authentication behave like the real tool.

## Where a run's processes run: the environment port

A run's files are a workspace, and the processes that act on them (the project's checks, a command to look
around, a coding agent) run somewhere. Until now that was always the caller's own container. `Environment` is the
seam that lets it be somewhere else without the callers changing; `Local` is the one implementation here and
behaves as the callers always did. A caller describes what to run (`ExecSpec`), asks the run's `EnvSession` to
`prepare` it, and spawns what comes back (`PreparedCommand`) in its own process group. **Paths are the same in
every environment** (`cwd` is absolute and inside a slot of the run), which keeps working directories, file
requests and the git snapshots valid without any mapping. What stays in the caller whatever the environment is:
all git work, and the file tools (they act on the shared files).

```mermaid
sequenceDiagram
  participant C as caller (the coder's tools)
  participant E as Environment
  participant S as EnvSession
  participant J as janitor
  C->>E: ensure(workspace, progress)
  E-->>C: steps while it is made (pull, build, start)
  E-->>C: the run's session, the same one on the next call
  C->>S: prepare(ExecSpec: program, cwd, env, hide)
  S-->>C: PreparedCommand (program, args, cwd, env, env_clear, env_remove, exec id)
  C->>C: spawn it in a process group of its own
  alt the command times out, or the run is cancelled
    C->>C: kill the process group
    C->>S: kill(exec id)
  end
  J->>E: release(run), before the workspace is removed
  J->>E: held_runs(), release what a crash left
```

```mermaid
stateDiagram-v2
  [*] --> Unmade: a run starts
  Unmade --> Made: ensure (single-flight per run)
  Unmade --> Failed: ensure fails (Unavailable, Config, Build, Timeout)
  Failed --> Unmade: the next call tries again, or the caller says otherwise
  Made --> Made: prepare, spawn, kill
  Made --> Lost: the environment vanished (Lost)
  Lost --> Unmade: ensure makes it again
  Made --> Released: release(run)
  Failed --> Released: release(run)
  Released --> [*]
```

* `ExecSpec.env` is **never a secret**, so no secret is ever in an argument list, and an environment gives its processes none
  ([ADR 0038](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0038-the-coder-drops-opencode-and-adam-acp-stays-a-library.md)). **Breaking change of the port
  (Rule 2):** `EnvSession::tool_path`, `EnvSession::secret_ref` and `SecretRef` are gone; their only use was to bring the coder's
  OpenCode and the model key into an environment. An implementation that still has them stops compiling until it removes them.
* `ExecSpec.background` (a **public field**: a struct literal of `ExecSpec` stops compiling; the constructors set it `false`) says the process is meant to outlive its call. The `ExecId` an environment makes for it starts with `bg-` (`ExecId::is_background`, `BACKGROUND_PREFIX`, `exec_id_for`), and a pod's `adam-exec active-fg` does not count it, so a development server never keeps the pod from being made again for a new slot. `LocalSession` ids are `local-<n>`, `bg-local-<n>`.
* `ExecSpec.hide` names variables of the caller's own environment that the process must not see (the caller's secrets).
  `Local` passes them as `env_remove` and keeps the rest of the environment (`env_clear` false); an environment that starts
  a process with nothing of the caller's has nothing to hide and sets `env_clear`. A name in both `env` and `hide` is hidden.
* `kill` is for what lives where the caller cannot reach; the caller has already killed the process it spawned, so `Local`'s
  is a no-op. `release` is idempotent, and the janitor calls it before it removes the workspace; `held_runs` lets an orphan
  sweep find what a crash left (`Local` holds nothing). `seal` is defaulted too: the caller calls it after every slot it adds (the
  file and git tools never call `ensure`), and an environment whose view of the workspace is fixed when it is made (a run pod mounts
  each slot) makes itself again then, when nothing runs in it, instead of at the next command. It never makes an environment, and
  answers `EnvError::Unavailable` while a command runs in one that lacks the slot.
* `set_image` is defaulted too, and its default **refuses**: only an environment that runs a run in a pod of its own has an
  image of the run's to choose (ADR 0052). An implementation records the choice where the run's state is, makes the pod again
  when it differs, and `repository_image_prefixes` says whether it can move a run to a repository's image at all (`None`: it
  cannot; `Some([])`: it can, and the deployment allows none). The `devcontainer` module (public) reads the file: the
  specification's lookup, `customizations.adam.image` over `image`, and a refusal in words for a configuration that builds its
  image, uses Compose, names no image, names a path or a `${...}`, or names an image outside the prefixes.

* `workspace_image` is the image the deployment pins by digest as the default dev container (ADR 0052 slice 7b). It serves a
  repository that opted in and has no `devcontainer.json`. The default is `None`. The `devcontainer` module also reads the
  opt-in (`workspace_opt_in`: the file `.adam/environment.json` with `{"workspace": true}`) and checks the pin
  (`check_pinned_image`: `<name>@sha256:<64 lower-case hex digits>`, never a tag).
* `EnvSession::image_digest` has a default that says `None`. A pod session says the digest the node pulled for its image
  (`sha256:` and 64 lower-case hexadecimal digits, ADR 0052). A run can then name the bytes that ran, not only the tag it asked
  for. An implementation that wraps a session must forward it (`HookedEnvironment` and `HidingEnvironment` do). It adds no
  required method (Rule 2).
* `EnvSession::instance` has a default that says `None`. A pod session says the pod's UID, which changes when the pod is made
  again under the same name (the idle sweep, a new image). The coder runs a repository's lifecycle
  commands once per instance (ADR 0052), so another instance is set up again. A wrapper must forward it
  (`HookedEnvironment` and `HidingEnvironment` do). It adds no required method (Rule 2).
* `Devcontainer::lifecycle` reads the commands of `onCreateCommand`, `postCreateCommand` and `postStartCommand`, in that
  order. A string is a shell line, an array is a program and its arguments, and an object runs its entries one after another
  by name. The other hooks are never read. It refuses a hook that is not a command, an empty or NUL-holding command, one over
  8 KiB, and more than 16 commands. `LIFECYCLE_TIMEOUT` (10 minutes in all) is the budget the caller keeps to. This crate runs
  nothing.
* `Devcontainer::variables` reads `containerEnv`, then `remoteEnv` over it, into `RepositoryVariables`: at most 64 names of
  letters, digits and `_`, values of 8 KiB without a NUL byte, `${...}` not expanded. `Debug` shows names only, and `digest()`
  tells two sets apart without a value. `ReservedVariables` is the list a repository may not set (ignoring case, by name or
  prefix); `RepositoryVariables::check` refuses the whole set and names the collision, never a value.
  `ReservedVariables::of_the_run_environment` is `DENIED_ENV` and `LD_*`.
* `Environment::set_variables` and `Environment::reserved_variables` have defaults: the first sets nothing and refuses a
  non-empty set, the second says what the run environment reserves. A wrapper must forward both (`HookedEnvironment` does, and
  `HidingEnvironment` adds the names it hides). They add no required method (Rule 2).
* `ensure` may be slow (an image to build): it reports `EnvStep`s through `EnvProgress`, which the caller shows. It is
  single-flight per run, and a caller may drop its future.
* An implementation that runs processes elsewhere is a crate of its own (ADR 0009 of the orchestration layer: swapped at
  build time); this crate holds the port, `Local` and the reader of a `devcontainer.json` (`devcontainer`, public: the
  specification's lookup and the image a configuration names). [`adam-env-kubernetes`](../adam-env-kubernetes/README.md)
  is the implementation that makes something: a run pod of the run's own ([ADR 0019](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0019-a-runs-processes-in-a-pod-of-their-own.md)).
  **Breaking change (Rule 2):** `Environment::rebuild(run, use_default)` is gone (ADR 0052): an implementation stops
  compiling until it removes its override, and a caller uses `set_image` or makes the run's environment again through
  `release` and the next `ensure`.

## A mirror for each person

With `PERSON_MODE` on, a mirror is one person's: `git/p-<label>/...` ([the page](../../.agents/docs/reference/person-mirrors.md)).

## A slot's directory on each platform

`safe_fs::SlotDir` opens a slot's directory once and holds it. Everything the coder does in the slot is
relative to that held directory. A run cannot lead it elsewhere by renaming or replacing a name.
Each platform has its own implementation of the held directory (`safe_fs/slot_dir/unix.rs` and `windows.rs`,
ADR 0114 slice 5). The walk, the resolution of links and `SlotDir` itself are shared.

| | Unix | Windows |
|---|---|---|
| A directory is held as | a descriptor | a handle, through [`adam-beneath-root`](../adam-beneath-root/README.md) (it holds the `unsafe`) |
| A name is opened with | `openat2` with `RESOLVE_BENEATH`, or `openat` and `O_NOFOLLOW` | `NtCreateFile` relative to the handle, without following a reparse point |
| Refused | a symlink at any component | a symlink, a junction or a mount point at any component; `..`, a drive, a stream and a device name |
| A file is made with | `O_EXCL` | `FILE_CREATE`; a name that is there, a link included, is `AlreadyExists` |
| A file is replaced by | a new file and `renameat` | a new file and `FileRenameInfoEx` with POSIX semantics (NTFS) |
| A link that stays inside the slot | followed on a read | refused: `read_link` and `symlink` are `Unsupported` |
| `set_private` and `make_private` | mode `0700` | `Unsupported`: a directory keeps its inherited ACL |
| `SlotDir::is_still_here` compares | the device and the inode | the volume's file id |

Slice 6 ports the disk budget and the metadata stamp, through `adam-beneath-root`:

| | Unix | Windows |
|---|---|---|
| The free space (`HostDisk`) | `statvfs` | `GetDiskFreeSpaceExW`: the free space of the calling user, quota taken off |
| What a file takes (`DiskBudget`) | allocated blocks (`MetadataExt::blocks`) | the allocation size of the file's own handle; the length when that cannot be read (it can only overcount) |
| A listing's cache stamp | the metadata directory's time and inode | each slot file's name, length, time and file id (`FileIdInfo`); the directory's own time ticks too slowly to tell two renames apart. A file with no readable id (FAT) means no cache |

Slice 7 ports the rest. The crate compiles on Windows and its tests run there (CI job `windows-test`,
`tools/windows-check/test.sh`). `tools/windows-check/check.sh` fails on a Unix-only API in any file:

| | Unix | Windows |
|---|---|---|
| `login_shell` finds `bash` (else `sh`) as | a file with an execute bit on `PATH` | a file `bash.exe` on `PATH`, not the one in the system directory (the launcher of the Windows Subsystem for Linux) |
| `copy_into` copies a file's permission bits | all of them | the read-only attribute (the slot directory shows no write bit for a read-only file) |
| `copy_into` copies a symbolic link | as a link, when it stays inside the project | `WorkspaceError::Unsupported`, class `Unsupported`: the slot directory does not read a link |
| `add_base_checkout` links the slot's ignored files into the base | symbolic links | not at all: the base is whole as git sees it, without the installed dependencies |
| Reading a small file (`commondir`, `gitdir`) | `O_NOFOLLOW` and `O_NONBLOCK` | `FILE_FLAG_OPEN_REPARSE_POINT`, and a reparse point on the opened handle is refused |
| `testing_sandbox::GitSandboxServer` listens on | a socket file in the test's directory | a named pipe, and the server is the `adam-git-sandbox.exe` that the test builds |
| `testing_stdio`: the probe that finds a process by its marker | `/proc/<pid>/environ` | `Step::Unsupported`: Windows has no such file, and reading another process's memory needs `unsafe` |

A Unix-only test says why. It reads `/proc`, plants a named pipe in a directory, copies a link to `/etc/passwd`, or
checks the execute bit.

## Errors

`WorkspaceError` implements `adam_error::Classify` (see
[`adam-error`](../adam-error/README.md)).

| Variant | Class |
|---|---|
| `Auth`, `NoPerson` | `Unauthenticated` |
| `NotFound`, `NoDefaultBranch` | `NotFound` |
| `Invalid` | `Invalid` |
| `Transient { message, source }` | `Transient` |
| `RateLimited { retry_after }` | `RateLimited` |
| `Conflict` (the run id is bound to another repository; a slot name is taken; the remote is not empty; the host refused a merge by its own rules) | `Rejected` |
| `Corrupt` | `Corrupt` |
| `Unsupported` (the platform cannot do it: on Windows, copying a symbolic link into a repository) | `Unsupported` |
| `Git`, `Http`, `Io` | `Internal` |

`EnvError` implements `Classify` too: `Unavailable`, `Lost` and `Timeout` are `Transient` (worth another try), `Config`,
`Refused` and `Build` are `Invalid` (the repository's configuration or the request is at fault), `Io` is `Internal`, and
`Hook` takes its class from the hook's own `ExecHookError` (`Variable` is `Invalid`, `Failed` carries the hook's class, so
a transient hook failure is retried by a caller that decides from classes). No variant carries a secret; `Build` carries the
end of the build's output, which the caller scrubs.

Only `Transient` and `RateLimited` are retryable. The `GitHub` code host
([`adam-code-host-github`](../adam-code-host-github/README.md)) answers HTTP 429, and a 403 that GitHub marks as a rate limit, with
`RateLimited`; `retry_after` is the `Retry-After` header, else the time until
`x-ratelimit-reset`, capped at one hour. HTTP 5xx and transport failures are
`Transient`, with the `reqwest` error kept as the `source` (its URL removed).
`Io` keeps the `io::Error` as its `source`. No message or source carries the
token, and a message does not repeat its source.

## See also

[`adam-coder`](../../crates/adam-coder/README.md),
[`adam-acp`](../adam-acp/README.md),
[`adam-error`](../adam-error/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#api-at-a-glance)
- [A run's workspace: slots, scratch projects, and the copy between them](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#a-runs-workspace-slots-scratch-projects-and-the-copy-between-them)
- [GitHub App credentials](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#github-app-credentials)
- [Sharing a root between processes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#sharing-a-root-between-processes)
- [Features](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#features)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#tests)
