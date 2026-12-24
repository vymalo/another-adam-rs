# Testing: the store load test

Part of [testing](../testing.md).

The load test finds which part of the PostgreSQL store gives way first. It runs the real agent loop over a scripted
model, with more people at each step. It is a measurement: no CI job runs it, and it fails on no number. The results so
far: [what limits the PostgreSQL store](../../reference/store-adapters/postgres-limits.md).

Use a throwaway server. The test writes tables named `load_*` and leaves them there.

## Run it

1. Start a server on cores of its own, so the test does not take its CPU:

   ```sh
   docker run -d --name load-pg --cpuset-cpus 0 -e POSTGRES_PASSWORD=postgres -p 127.0.0.1:5433:5432 \
     postgres:18.7@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328 \
     -c shared_preload_libraries=pg_stat_statements
   ```

2. Run the test on the other cores:

   ```sh
   cargo build --release -p adam-llm-agent --example store_load
   ADAM_LOAD_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5433/postgres \
     WORKERS=4096 STEPS=256,512,1024 taskset -c 1-3 target/release/examples/store_load
   ```

3. Change one setting and run it again. Remove the server when you finish: `docker rm -f load-pg`.

## Settings

| Variable | Default | What it sets |
|---|---|---|
| `STEPS` | `16,64,256` | how many runs are open at once, step by step |
| `REPLICAS` | `2` | runtimes, each with a pool and a listener of its own |
| `WORKERS` | `4` | runs one replica works on at once, as in a deployment |
| `POOL` | `16` | connections of one replica |
| `TURNS`, `THINK_MS` | `5`, `2000` | model calls in a run, and how long one takes on average |
| `TOOL_BYTES` | `4096` | the size of a tool's answer |
| `STREAM`, `LOCAL_EVENTS`, `NOTIFIER`, `WATCH` | `true`, `false`, `true`, `true` | streamed text, events kept in the process, wake-up signals, a reader for each run |
| `WARMUP_SECS`, `HOLD_SECS` | `5`, `15` | the wait after a step starts, and how long it is measured |
| `PG_CPUACCT` | unset | the server's `cpuacct.usage` file (cgroup v1), for the column "server cores" |

## Read the result

- **Of ideal** near 100% means the store keeps up. Compare it with "added per call".
- **In a model call** below "runs open", with an idle server: the worker slots are the limit.
- **Server cores** near the cores you gave it: the server's CPU is the limit.
- **Failed** or **refused** above 0: read the `first error` line, then the server's log.
- **Own cores** near the cores left for the test: the test is the limit, and the numbers are a lower bound.

Give long runs time: `WARMUP_SECS` must be longer than one run, or no run has ended yet and the columns say `n/a`.
