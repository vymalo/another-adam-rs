# adam-git-sandbox

Runs the coder's **local `git` where no secret is readable.**

`git` runs what a repository's configuration names: a `filter.<x>.clean` in a scratch project's `.git/config`, a
`textconv`, the configuration of an embedded repository that the coder's `git status`, `git add -A` or `git diff` enters.
Git has no switch that turns this off, and driver names are arbitrary, so it cannot be overridden key by key. The repositories
inside a run's working tree are written by the run. So the command has to run **where nothing secret can be read**: in this
crate's server, in a container of the coder's pod that has no Secret volume, no secret variable and no service-account token.

The crate is a library and two binaries, all in the coder image:

| | What |
|---|---|
| `adam-git-sandbox` | the **server**: listens on a Unix socket, runs the one `git` it resolved at startup for each connection, and streams the output back |
| `adam-git` | the **relay**: stands in for `git`; sends its arguments, its directory, the variables the sandbox allows and its input over the socket, and ends with git's exit code. It never runs git itself |
| `adam_git_sandbox` (the library) | the protocol, the environment allow-list, the directory check, the server and the **client** that [`adam-workspace`](../adam-workspace/README.md) uses in its own process |

The server's binary composes the process's subscriber with `adam_otel::init(filter)`: the JSON log layer, and the
OTel layer beside it when `OTEL_EXPORTER_OTLP_ENDPOINT` is set ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md)).

It is **off unless the socket is configured** (`GIT_SANDBOX_SOCKET` in the coder). Which commands go where, and why a
command that carries a token never does, is in [`adam-workspace`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#where-git-runs-the-git-sandbox);
the decision is [ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md) (open decision 6, issue
[#118](https://github.com/vymalo/another-adam-rs/issues/118)).

```sh
GIT_SANDBOX_LISTEN=/run/git/git.sock GIT_SANDBOX_ROOT=/work adam-git-sandbox &
GIT_SANDBOX_SOCKET=/run/git/git.sock adam-git -C /work/workspaces/run/slot status --porcelain
```

## A command from end to end

```mermaid
sequenceDiagram
    participant C as client (the coder, or adam-git)
    participant S as server: accept loop
    participant H as connection task
    participant G as git, in a process group of its own

    C->>S: connect to the socket (mode 0600)
    S->>H: spawn a task
    C->>H: request frame (argv, cwd, env)
    H->>H: version? arguments? cwd a plain directory below the root? environment allow-list
    alt not acceptable
        H-->>C: refused frame, one log line
    else
        H->>G: the server's own git, an empty environment plus the allowed pairs
        C->>H: stdin frames, stdin end
        H->>G: stdin
        G-->>H: stdout, stderr
        H-->>C: stdout and stderr frames
        G-->>H: exit
        H->>G: SIGKILL to the process group (what the command left running)
        H-->>C: one log line, then the exit frame
    end
```

```mermaid
stateDiagram-v2
    [*] --> Reading: accepted
    Reading --> Refused: no request in 10 s, a bad request, a directory outside the root or not plain
    Reading --> Waiting: the request is acceptable
    Waiting --> Running: a place among GIT_SANDBOX_MAX_COMMANDS
    Waiting --> Refused: the server is shutting down
    Running --> Done: git exited
    Running --> Killed: the client went away, or SIGTERM
    Done --> [*]: log line, exit frame, group killed
    Killed --> [*]: group killed, log line
    Refused --> [*]: log line, refused frame
```

A command **never outlives its connection**: when git exits, the server kills the process group it ran in (a filter that
daemonised does not stay); when the client goes away (a timeout, a killed relay) or the server gets SIGTERM, it kills the group
while the command still runs. Dropping the future of [`Client::output`] is how a timeout ends the command.

## The protocol

One connection, one command. Frames in both directions:

```text
+------+--------------------+----------------+
| kind | length (u32, BE)   | payload        |
| 1 B  | 4 B                | length bytes   |
+------+--------------------+----------------+
```

| Kind | Direction | Payload |
|---|---|---|
| `0x01` request | client to server | JSON [`Request`](src/protocol.rs); exactly one, and the first frame |
| `0x02` stdin | client to server | bytes for the command's standard input |
| `0x03` stdin end | client to server | empty: the standard input is closed |
| `0x81` stdout | server to client | bytes the command wrote to its standard output |
| `0x82` stderr | server to client | bytes the command wrote to its standard error |
| `0x83` exit | server to client | JSON `{"code": 0}` or `{"signal": 9}`; the last frame of a command that ran |
| `0x84` refused | server to client | JSON `{"reason": "bad_directory", "message": "..."}`; the last frame of a command that was not started |

A payload is at most 4 MiB; data is cut into frames of at most 32 KiB. A client stays connected until it has read the last frame; a
connection that ends earlier is how it says it has gone. The server reads a request within 10 s, and at most 256 MiB of standard
input from one client. A frame of an unknown kind, a payload that is not what its kind says and a second request end the
connection. The request:

```json
{
  "v": 1,
  "argv": ["-c", "core.hooksPath=/dev/null", "status", "--porcelain=v1", "-z"],
  "cwd": "/work/workspaces/run-1/lib",
  "env": [{"name": "GIT_DIR", "value": "/work/git/github.com/acme/lib.git/worktrees/run-1+lib"}]
}
```

`argv` is what follows `git`. The server puts its own `git` in front of it, **whatever the request says**.
An argument that looks like a program, a shell or another git is an argument. A string that is not UTF-8 crosses as `{"b64": "..."}`; see "Strings that are not Unicode" below. Unknown fields are refused,
and so is any `v` but `1`. `reason` is one of `bad_request`, `unsupported_version`, `no_arguments`, `bad_directory`, `spawn_failed`,
`shutting_down`; the message names no argument and no value of the environment.

### Strings that are not Unicode

A string is text when it is valid Unicode. On Unix, the rest crosses as the bytes the system holds, unchanged
(`{"b64": "..."}`). On Windows, a string is UTF-16 and has no such bytes, so the sandbox carries valid Unicode only:

* A Windows client with a string that holds an unpaired surrogate sends nothing and fails with
  `ProtocolError::NotUnicode` (class `Invalid`: the same input never works).
* A Windows server that reads a `b64` form whose bytes are not UTF-8 refuses the request as `bad_request`. A Unix client's
  non-UTF-8 argument therefore does not run on a Windows server. It is refused, never changed into another string.
* `GIT_SANDBOX_GIT` is an executable file. On Unix that is an execute bit; on Windows there is no mode, so it is a file named
  `*.exe` or `*.com`. A `.bat` or `.cmd` file is refused, because `cmd.exe` would read the arguments again as its own syntax.

## What a command gets

* **The directory** must be the root (`GIT_SANDBOX_ROOT`) or below it, spelled with plain components (no `..`). Every component
  is opened from the root without following a link. A slot or a mirror that a run replaced by a link to somewhere else is refused
  (`bad_directory`). The check runs right before the command starts. Git gets the name and not a descriptor, so a swap in the
  moment between is not seen. What that buys a run is a place in the sandbox, which holds nothing secret. "Opening a directory
  beneath the root" below says how each platform does it.
* **The environment** is the request's, filtered by an allow-list, and a fixed `PATH` (`/usr/local/bin:/usr/bin:/bin`). Allowed:
  the locale and time zone (`LANG`, `LANGUAGE`, `LC_ALL`, `TZ`), `HOME`, the variables that say which repository git works on and who
  wrote the commit (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`,
  `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_NAMESPACE`, `GIT_CEILING_DIRECTORIES`, `GIT_DISCOVERY_ACROSS_FILESYSTEM`, `GIT_AUTHOR_*`,
  `GIT_COMMITTER_*`) and the ones that say how it behaves (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`,
  `GIT_TERMINAL_PROMPT`, `GIT_OPTIONAL_LOCKS`, `GIT_NO_REPLACE_OBJECTS`, the pathspec switches). **Not allowed**, whatever the
  client sends: `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>` and `GIT_CONFIG_PARAMETERS` (the way the coder
  hands a token to a command, so a command that carries one cannot reach the sandbox by mistake), `GIT_EXEC_PATH`, `GIT_ASKPASS`,
  `SSH_ASKPASS`, `GIT_SSH*`, `GIT_PROXY_COMMAND`, `GIT_EDITOR`, `GIT_PAGER`, `GIT_EXTERNAL_DIFF`, `GIT_TEMPLATE_DIR`, `GIT_TRACE*`, `TMPDIR`,
  proxies, certificates and every other variable. Both ends apply the list: the client so that a secret never leaves its process, the
  server because it does not trust its client. The server starts from an empty environment, so nothing of the server's own is inherited.
* **The process** is the server's `git` in a process group of its own, with the client's input and the output going back as frames.

## The transport

How a client reaches the server is one trait, `transport::Transport`, and the server and the client touch nothing else. A
connection carries one command; what it is made of is the transport's business.

| Target | Transport | The address | Only the user can reach it because |
|---|---|---|---|
| Unix | a stream socket | a path, `GIT_SANDBOX_LISTEN` | the socket is made in a `0700` directory, set to `0600`, then renamed into place |
| Windows | a named pipe | `\\.\pipe\name` | the pipe has a DACL with one entry, for the user of the process, made by [`adam-owner-pipe`](../adam-owner-pipe/README.md) |

The Windows pipe has the first-instance flag. A process that took the name first makes the server fail to start, so it never
receives the clients. The pipe refuses clients on other machines.

The client checks the server before it sends a byte. It opens the pipe at the identification impersonation level, so the
server can learn who the client is and cannot act as it. It then reads the process id behind the pipe, opens that process, and
compares the user of its token with the user of the client. The check fails closed. Another user, a process the client cannot open, or any failed step
writes nothing. The call fails with `ClientError::ForeignServer` (class
`Unauthenticated`, exit code 77, never retried). The Unix socket has no such check: its directory is `0700`.

`transport::testkit::conformance` is the suite every transport passes. With no server there is no stream. Bytes go both ways, and
each side sees the other's end of file. Clients at once get streams of their own. A taken address is not bound twice, `close` gives
the address up, and a dead server's address is taken over. The Unix transport runs the suite on every build. The Windows one runs
it on a Windows runner only: its behaviour is *unverified* until then.

## Holding a command and what it starts

A command never outlives its connection, so the server must be able to end git and everything git started. That is one module,
`containment`, with one implementation per target.

| Target | The command runs in | Ending it | The exit frame says |
|---|---|---|---|
| Unix | a process group of its own | `SIGKILL` to the group | the code, or the signal |
| Windows | a Job Object, made by [`adam-process-job`](../adam-process-job/README.md) | `TerminateJobObject`; or closing the job, which Windows does when the server dies | the code. There is no signal: `signal` is empty |

On Windows the process is made suspended, put in the job, and only then resumed, so nothing it starts is outside the job. The
job allows no breakaway and its handle is not inheritable. Closing the job ends every process in it, so a server that is killed
leaves no command behind. A Unix group has no equal of that last guarantee.

## The environment of a command

The server gives a command only the names of an allow-list, and its own `PATH` (`FIXED_PATH`). On Unix a name is exact. On
Windows a name is not case-sensitive: `Home` is `HOME`. It is kept once, in the spelling of the list. A name with a letter
outside ASCII is never allowed. `FIXED_PATH` on Windows is the `usr\bin` of a Git for Windows in its default place and the
system directories.

## Opening a directory beneath the root

The `cwd` module holds the volume's directory open and opens each component of a requested directory from it. One implementation per
platform:

| Target | Holds the directory as | Opens a component with | Refuses |
|---|---|---|---|
| Unix | a descriptor | `openat` with `O_NOFOLLOW` | a symlink |
| Windows | a handle, by [`adam-beneath-root`](../adam-beneath-root/README.md) | `NtCreateFile` relative to the handle, without following | every reparse point: a symlink, a junction, a mount point |

On Windows a path is also refused as `bad_directory` when it is relative, drive-relative (`C:work`), on a share or not below the
root. So is a path with a component that holds `..`, a separator, a wildcard or a colon (a drive or an alternate data stream).
So is a component that is a device name (`NUL`, `CON`, `COM1` ...) or ends in a dot or a space. The root is matched as text and case-sensitively. A client that spells the
root in another case is refused, which fails closed. The Windows `unsafe` is in `adam-beneath-root`; this crate stays
`forbid(unsafe_code)`.

## Windows

The crate checks for Windows, with its tests: `tools/windows-check/check.sh` fails when any file uses a Unix-only API. The server
binary (`adam-git-sandbox`) builds on Windows since slice 7 of the Windows backend (#783). It stops on Ctrl-C, Ctrl-Break, console close, logoff or
system shutdown, as Windows has no SIGTERM, and each command ends with its Job Object. `adam-workspace` builds it for its own tests (`testing_sandbox`).
`tests/relay.rs`, which runs the two binaries with a shell, stays Unix only. In `tests/server.rs` a test that needs a shell
script, a signal or a socket file is Unix only, each with its reason. The others run on a Windows runner (CI job `windows-test`,
`cargo test -p adam-git-sandbox --no-default-features`). Their result stays *unverified* until the job has run.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md):

- [Variables](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md#variables)
- [Exit codes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md#exit-codes)
- [Logs](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md#logs)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md#tests)
- [What it does not do](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md#what-it-does-not-do)
