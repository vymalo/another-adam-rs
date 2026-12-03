# The bench: `bench doctor` and the dry run

Part of the [bench guide](../README.md).

## `bench doctor`

`node bench/bin/bench.mjs doctor [--start]` checks Node, a proxy set without `NODE_USE_ENV_PROXY=1`, Docker and its compose
plugin, whether the daemon is rootless, free disk (in `$BENCH_HOME` and in
Docker's root) and the coder image by digest. **Disk rule (changed 2026-11-19; before it counted free space alone).** An image already
on the machine is space the run does not need to find: the check **passes when `free + the size (docker's .Size) of the coder image and of
each selected task image that is present` is at least 20 GB** (a failure under 20 GB), and warns under 100 GB on the same sum (so 8 GB free with a 12 GB coder
image present passes, 8 GB free with none present fails). **Just in time (the default; `--keep-images` gives the rule above):**
the floor is the coder image plus the largest task image plus 10 GB of margin (the layers being unpacked, the bases, the
results), never under 20 GB, and only the coder counts as present, because task images are removed after their runs; it uses
the sizes found here, else 12 GB for the coder and 3.5 GB for a task image, and warns under the floor plus 30 GB
(about 25.5 GB and 55.5 GB with nothing measured). A task image's size includes its shared base, so a few shared layers
are counted more than once. The failure says both numbers. **For each selected task image** it runs the coder's binary with no
configuration as uid 10001 in that image: exit 78 means the coder starts (it refuses an empty configuration), a loader
error or another architecture means the image cannot run it. **The probe runs the binaries of the pinned coder image**, and
`bench/pins.json` still names the build before ADR 0053 decision 11's static one: in a Debian bookworm task image those
fail on glibc (`GLIBC_2.38` and `GLIBC_2.39` not found) and the image is **refused for both arms**, until slice 6b moves
the pin. The static build (musl) starts in bookworm (probed by hand: exit 78), so once the pin moves the image's C library
stops being the question; an image that cannot run the binary at all is refused for both arms. A second row, `opencode in task image <id>`, starts the pinned OpenCode binary there (`--version`, uid 10001, no network)
the way a run does: an image without glibc (Alpine) gets the harness's runtime mounted and the row says so; one where the binary
still does not start is a **failure** (its runs would be `Failed_infra`, found before a paid run). It needs the verified binary
(fetched from npm into `$BENCH_HOME/opencode/<version>`) and the coder image; without them the row is a warning, "not probed".
The output names the distribution and the error. With
`--start` it brings the stack up and runs a container of the coder image on the host, for each slot and for the grading,
and asks the runtime whether it takes the arms' limits (a refusal is a warning: both arms still get the same setting).
Compose 2.24 or newer and an x64 machine are required. The exit is 1 when a check fails, which includes a task image the
coder cannot start in. Every `docker` child it starts gets the same allow-list as the stack (`dockerEnv` in
`lib/containers.mjs`), never the model's key (`bench/test/doctor.test.mjs`): the compose plugin, the daemon query and
the image inspection, the probes of each task image, and with `--start` the stack's compose calls, the coder's files
extracted from the image, the host containers and the limit probe. The `ip` child that finds the meter's address gets it
too.

## The dry run

`sh bench/dry-run.sh` (Docker-gated: `BENCH_TEST_DOCKER=1`; a failure under `BENCH_TEST_REQUIRE_DOCKER=1`) runs both agents
through three tasks of `bench/tasks/self/` on the stack, with a scripted model (`lib/agent-script.mjs`, served by
`lib/scripted-model.mjs`) that tells the callers apart by the tools they are offered and the task by a `[mock:<name>]` marker.
The harness runs in a session of its own and the script's cleanup stops that whole process group, so a stopped dry run
leaves no `resume-child` behind: a child that outlived it rebuilt the self images under the next run, which then failed
with `No such image` (the test is `bench/test/dryrun-sh.test.mjs`).

| Task | Statement | The scripted model writes | Grade |
|---|---|---|---|
| `hello` | create `hello.txt` holding `hello` | `hello.txt` with `hello` | 1 |
| `fix-add` | fix `add` in `add.mjs` (a hidden `node --test`) | `add.mjs` with `a + b` | 1 |
| `wrong` | create `bye.txt` holding `farewell` | `bye.txt` with `goodbye` | 0 |

The images are built from the pinned coder image (`ARG BASE_IMAGE`), which has Node, git and `sh`. adam makes six model
calls for a task and OpenCode three. The phases, decided by `lib/dryrun-checks.mjs` from the ledger:

1. **grades and cost.** The environment check passes for each task, as a host container. The grades are 1, 1, 0 for both agents. A run's cost is
   its scripted calls times one call's price, and the model saw exactly the calls the ledger settled.
2. **budget.** With a price that makes a call's worst case about $32.8 and a reservation of $34, a run fits two calls, the
   third is refused (429), and the run ends `budget_hit`, graded.
3. **kill and resume.** A child process runs three OpenCode runs and kills itself (`SIGKILL`) after the second call of the
   second; a new child starts. The first run is not run again, the second has a second attempt with the first one's spend
   kept as waste, the third runs once.

The configuration of the dry run sets `limits.minutes` to 10: the same key a real run reads.

Two things a shared host makes visible, worth knowing before blaming the harness (measured 2026-11-29, rootless Docker
29.9.3): the four ports it publishes default to `18083`, `18090`, `18081` and `18082`, and another stack on the same host
will hold one of them — the run dies on `Bind for 127.0.0.1:18083 failed: port is already allocated`; override them with
`BENCH_GIT_PORT`, `BENCH_METER_PORT`, `BENCH_CODER_1_PORT` and `BENCH_CODER_2_PORT`. And a run leaves the temporary home it made (`BENCH_HOME` unset) holding
files owned by the container's uid in the rootless mapping, so the script's own removal fails ("was not removed; remove it
by hand"): remove it with `docker run --rm -v <dir>:/w alpine sh -c 'rm -rf /w/*'`.

`.github/workflows/bench-dry-run.yml` runs it on `workflow_dispatch` only. The tests of the checks, the runner (on fake
agents, a real meter and ledger, and a crash that stands for the kill), the drivers (on a fake container runtime and a fake
A2A server), the stack (on a fake `docker`) and the self-test tasks (their gold and empty changes, on this machine) are in
`bench/test` and need no container runtime. **The dry run passed on this machine on 2026-11-19** (Docker 29.9.3 rootless, the pinned coder image, `BENCH_HOME` and `TMPDIR` outside the repository): the three environment checks, the six runs of phase 1 with grades 1, 1, 0 and their costs, the budget phase and the kill/resume phase.
