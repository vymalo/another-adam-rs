# The dev stack and bench jobs of xtask

Part of [the commands](commands.md). These jobs drive the stack of `compose.yaml` as a client does, and the benchmark
harness. A job is a file under `tools/xtask/src/dev/`, or `tools/xtask/src/bench.rs`. Its header says what it proves and
which variables it reads.

## The scenarios

They need `curl`, and `git` for the ones that read the git server. Start the stack first:
`docker compose --profile app up -d --build --wait`. Each check prints an `ok` or a `FAIL` line, and one `FAIL` fails the
job. A log or a journal that cannot be read is an error, never a skip. `NO_RESTART=1` leaves out the steps that restart a
service.

| Command | What it proves | CI |
| --- | --- | --- |
| `cargo xtask dev e2e coder` | A task becomes a branch and one pull request. `SCENARIO` is `default`, `files`, `scratch`, `second-repo` or `create-repo`, `ANSWER` is `yes` or `no`, `GITHUB_AUTH` is `token` or `app`. | `coder.yml` |
| `cargo xtask dev e2e uploads` | A file over the inline cap goes to the bucket by reference. `UPLOADS_E2E_TAMPER=1` must fail. | `coder.yml` |
| `cargo xtask dev e2e hooks` | The deployment's hook program denies the push (ADR 0050). It needs `dev/compose.hooks.yaml`. | `coder.yml` |
| `cargo xtask dev e2e resume` | A fresh coder on an empty cache is ready, and claims a waiting run, under the ceilings. It recreates the coder. | `coder.yml` |
| `cargo xtask dev e2e greeting\|agent\|choices\|cards\|painter` | The coder's greeting and questions, and the other agent folders. | `coder.yml`, in the full run |
| `cargo xtask dev e2e promotion` | A delegate judges one promotion pass (ADR 0096). It needs cargo and no stack. | none |

## The other jobs

| Command | What it does | CI |
| --- | --- | --- |
| `cargo xtask dev chat [URL] [TEXT]` | A chat in the terminal, or one message. | none |
| `cargo xtask dev gateway-usage` | adam's report of each model call beside the gateway's. | none |
| `cargo xtask dev live-probe` | Each model wire against a real model: [the live probe](commands.md#the-live-probe). | `live-probe.yml` |
| `cargo xtask dev p2-measure [both\|postgres\|mongo]` | What a run of 50 commits writes to the databases. | none |
| `cargo xtask bench dry-run [--phase PHASE]` | Both agents of the bench on a scripted model: [the dry run](../../../bench/docs/dry-run.md). It skips without `BENCH_TEST_DOCKER=1`. | `bench-dry-run.yml`, by hand |

## A job that is killed

Some scenarios restart a service on an edited folder. Others start a server, or a whole stack. What a job changes is put
right by a second process, `cargo xtask afterwards` (`tools/xtask/src/afterwards.rs`), because a signal ends a program
without running its destructors. Never start it by hand.

```mermaid
sequenceDiagram
    participant J as the job
    participant H as xtask afterwards
    participant D as docker compose
    J->>H: start, in a process group of its own
    J->>H: "up coder" on a pipe
    J->>D: restart the coder on the edited folder
    Note over J: ends, fails or is killed
    J--xH: the pipe closes
    H->>D: start the coder on the caller's settings
```

```mermaid
stateDiagram-v2
    [*] --> Waiting: started
    Waiting --> Waiting: a step is added
    Waiting --> Done: "forget", then the pipe closes
    Waiting --> Restoring: the pipe closes
    Restoring --> Done: each step, the last one first
    Restoring --> Failed: a step fails, and the next ones still run
    Done --> [*]
    Failed --> [*]
```

A new kind of cleanup is a variant of `Step`, with its line in `line` and `parse`. `tools/xtask/tests/killed_jobs.rs` kills
a job with TERM and with KILL and looks for what is left.

`Step` holds process ids: `parse` refuses 0 and 1, which `kill` would read as more than one child.
