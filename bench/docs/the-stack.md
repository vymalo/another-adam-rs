# The bench: the stack

Part of the [bench guide](../README.md).

## The stack

`bench/compose.yaml` reuses the dev stack's pieces without changing `dev/`; `lib/stack.mjs` drives it with `docker compose`
and starts the arms and the grading as **host containers** of the task image on the host's Docker. Each image is in the
host's store once. Every container of the stack that is ours runs **the coder image of `bench/pins.json`** (the relays,
the git sandbox, the pusher): no other image is added to the dev stack's postgres, WireMock and git server.

| Service | What |
|---|---|
| `postgres`, `mock-github`, `git-server` | the coders' databases (one for each slot, `postgres-init.sql`), the WireMock mock that makes `open_pull_request` succeed, the dev git server (owner `bench` is made on first push) |
| `gitbox-1`, `gitbox-2` | `adam-git-sandbox` of the same image: no network, no secret, a read-only root, an in-memory `/tmp`, the slot's work directory; the coder's git runs there (`GIT_SANDBOX_SOCKET`), so what a repository's configuration names cannot read a secret or reach the network |
| `meter-1`, `meter-2` | TCP relays with one fixed target, the harness's meter on the host |
| `pub-coder-1`, `pub-coder-2`, `pub-git` | TCP relays that publish a coder's A2A port and the git server on the loopback |
| `pusher-1`, `pusher-2` | one-shot containers that put a run's base on the git server: no secret, a read-only root, the base read-only; the scratch repository it builds (a whole copy of the base, 2 GB for a large one) is in `pusher-scratch` of the slot's work directory, on disk, made and removed by the harness around each push, never in a tmpfs (a 256 MB `/tmp` was full for element-web: "No space left on device"); its `/tmp` (16 MB) holds only the one-line git configuration. `gitbox`'s 64 MB `/tmp` holds no repository: git keeps its temporary packs in the repository, which is on the work volume |

The coder, the OpenCode arm and the grading are **host containers** the harness starts with `docker run`: the coder from
the task image, with `--env-file` (mode 0600), `--user 10001:10001`, the runtime's limits, its binaries and agent folder
mounted read-only, and `RUN_ENVIRONMENT=local`; the OpenCode arm and the grading from the task image, with the work
directory at `/work`. The coder and the OpenCode arm join the slot's internal network; `pub-coder-N` publishes the
coder's A2A port on the loopback.

**Networks** (all internal but `egress`; a test over the rendered file holds each member list):

| Network | Members |
|---|---|
| `slot-N` | `git-server`, `meter-N`, `mock-github`, `postgres`, `pub-coder-N`; the coder of the slot joins it at run time (`adam-bench_slot-N`) |
| `gitpub-net` | `git-server`, `pub-git`, `pusher-1`, `pusher-2` |
| `verifier` | no service: the network a grading's host container joins (`adam-bench_verifier`), so gradings share one internal network and have no route out. The harness makes it, because Compose makes no network that has no service, and refuses one that exists without the internal flag |
| `egress` | the five relays and nothing else; a grading whose verifier asks for `public` joins it at run time. A plain bridge network (not internal): a container on it has the host's route out, any host and port, names resolved by Docker's resolver. No relay or allow-list stands in the way; "alone in its window" is about time, not reach |

So no coder, sandbox, git server or database has a route to the internet, and slot 1 and slot 2 share no network (the
git server, postgres and the mock answer on both; they do not connect the slots). A grading whose verifier asks for
`public` joins `egress` for its window, alone; every other grading joins `verifier`.

* **Every run has a repository of its own** on the git server (`bench/<slug>-<run hash>.git`), made by the pusher and deleted at
  cleanup. A second run of a task, the other arm and a retry never see an `agent/*` branch of another run.
* **The meter is the harness's own** (it holds the ledger's lock and the key). The relay forwards its bytes and reads none, and
  closes a connection that is idle for ten minutes. The meter listens on `BENCH_METER_PORT` (18090) and `BENCH_METER_BIND`,
  which is **`0.0.0.0`** for the bench: only a path with a run token of 192 bits reaches the model. The relays reach it at
  `BENCH_METER_HOST`, the source address of the host's default route (`ip route get 1.1.1.1`), because under rootless Docker
  the bridge gateway a container sees is not the host's address.
* **Before every run** the slot's containers are reaped (every container with the slot's labels removed, the list read and
  required empty) and its work directory emptied (everything under `/work` but the sandbox's directory, checked). After a
  run, the agent is stopped and that is confirmed (the coder removed, the containers it started reaped) **before** its
  tree is read.
* **Both arms run as uid 10001** and get the same CPU and memory from one setting (`lib/runtime.mjs`: 4 CPU, 12 GB). The
  coder container and OpenCode's container get them; a task's own `[environment] cpus` and `memory_mb` are for its
  environment check and its grading, never for an arm. `configFingerprint` records the runtime, so a change in it is a
  change of configuration.
* **`ALLOW_LOCAL_REPOS` stays on**, because the bench serves plain `http://`; `ALLOWED_REPO_HOSTS` is the git server only. The
  coder's policy still accepts a local path or a `file://` URL when it is on (`Policy::check` in `crates/adam-workspace`);
  the coder's container holds nothing but the work directory, so that reaches nothing of the host's.
* **`BENCH_COMPOSE_BUILD=0`** starts the stack without `--build` (the default builds). A host whose builds cannot reach the package mirrors (behind a proxy) builds the git-server image itself (`docker build -t adam-bench-git-server dev/git-server`) and sets this; `bench doctor` then fails if an image compose would have built is missing (`compose images`), so a run never starts on one. Any other value is refused.
* The compose file has two slots. A third needs its own services (listed in the file's header) and a database.
