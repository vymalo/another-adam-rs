# bench: a benchmark harness for adam-coder and OpenCode

Runs the same tasks through two agents, `adam-coder` and OpenCode, on one model in two arms, grades the results
in a pristine image and reports pass rates with intervals and what they cost. Decision and shape:
[ADR 0048](https://github.com/vymalo/another-adam-rs/blob/d825e79f5c4d0424a51da044d2bb9313adff8765/docs/decisions/0048-a-benchmark-harness-for-adam-coder-and-opencode.md).

**Built (pull requests 1 to 4 of 4):** the meter, the cost and the cap, the ledger, the configuration and its
guards, the statistics and the report; the task sources (public and own), the statement lint, selection, the
environment check and grading by patch replay; the compose stack, the adam and OpenCode drivers, the runner, `doctor` and
the dry run; and `pilot`, `confirm`, `run` and `regrade`, with task blocks, slots, the pilot's budget and the final report
("Pilot and run" below). Node 22 or later (CI runs 22 and 24), no dependencies: only Node's standard library. **The dry
run, the stack and the coder probe have run on the host's Docker (2026-11-19); nothing that needs a real model endpoint, a
model key or two slots has.** See "The dry run" and "Unverified".

## What it never holds

The endpoint URL, the model id, the prices and the key are the owner's and live **outside** this repository.
The harness refuses any file it reads or writes (the configuration, `$BENCH_HOME`, `--ledger`, `--out`) that is
inside a work tree: it walks up from the real location of the path (symlinks resolved, missing directories
skipped) and refuses at the first directory with a `.git`, a directory or a file, and also inside its own checkout
and the working directory. It refuses an unknown field, and a field **named like a secret** (`key`, `token`,
`password`, `auth`, ...) that holds any non-empty value of any type; only a number under a name that also says what
it counts (`token_budget`) passes. It refuses a string with a known key prefix or long hex anywhere. The extra
"long dense text" rule is not applied to `modelId`, `modelLabel` or anything inside an arm, so a real model id such as
`Qwen3-Coder-480B-A35B-Instruct-FP8` is accepted. The key is read only from the environment variable the
configuration names, and a key with a space, a line break or another control character is refused (exit 78, naming
the variable, never the value). An `http:` endpoint must be on the loopback (`127.x`, `localhost`, `::1`); any other
host must be `https:`. An error names the field and never quotes a value; the exit code is 78. The report shows the
model's label, never its id, unless `--show-model-id`. These key tests are heuristics, not a guarantee: keep the key
out of the file.

Every value below is made up.

```json
{
  "endpoint": "https://models.example.test/v1",
  "modelId": "example-model",
  "modelLabel": "Example Model",
  "prices": { "inputPerMTok": 3, "cachedInputPerMTok": 0.3, "cacheWritePerMTok": 3.75, "outputPerMTok": 15 },
  "capUSD": 100,
  "perRunBudgetUSD": 3,
  "arms": {
    "max": { "reasoning_effort": "high" },
    "off": { "reasoning_effort": "none" }
  },
  "keyEnv": "BENCH_MODEL_API_KEY",
  "concurrency": 2,
  "repeats": 1
}
```

| Field | Meaning |
|---|---|
| `endpoint` | the OpenAI-compatible base URL with its `/v1`; no credentials, query or fragment |
| `modelId`, `modelLabel` | what is sent upstream, and what the report shows |
| `prices` | USD per million tokens: input, cached input, cache write, output |
| `capUSD`, `perRunBudgetUSD` | the most the benchmark may spend, and what one run reserves (not above the cap) |
| `arms` | named JSON fragments merged into every request of the arm; they may not set `model`, `messages`, `tools`, `tool_choice`, `stream`, `stream_options` or `n` |
| `keyEnv` | the environment variable that holds the key (default `BENCH_MODEL_API_KEY`) |
| `wire` | optional: the wire adam speaks to the meter, and the meter to the endpoint (ADR 0097): `chat`, `responses` or `anthropic`. Default `responses`, as adam. It is set as adam's `MODEL_WIRE` for every run. OpenCode speaks `chat` whatever this says, so its calls are the `chat` row of the report |
| `wirePrices` | optional: per wire, the prices that differ from `prices` (any of `inputPerMTok`, `cachedInputPerMTok`, `cacheWritePerMTok`, `outputPerMTok`): a wire may cache at its own price. A wire with no entry uses `prices` |
| `wirePaths` | optional: per wire, the request path on the endpoint's host when it is not the endpoint's own path plus the wire's (`/chat/completions`, `/responses`, `/messages`), for a gateway that serves Messages at, say, `/anthropic/v1/messages` |
| `urgency` | optional: what the endpoint serves (ADR 0098). `asked` is `interactive`, `deferred` or `bulk`; `mechanism` is `stream`, `background`, `tier`, `off_peak` or `batch`. Default `interactive` and `stream`. A mechanism lazier than `asked` is refused |
| `mechanismPrices` | optional: per mechanism, `{ "multiplier": 0.5 }` of `prices`, above 0 and at most 1 (the cap counts the base prices, so it stays an upper bound). `stream` is 1 unless given. A mechanism with no entry has an unknown cost in the report |
| `concurrency` | runs at once, 1 to 8 (default 2) |
| `repeats` | runs of every cell: each task is run this many times per agent and arm, 1 to 10 (default 1). A repeat is a paid run, so the pilot's projection and the per-run reservations count every one; the repeats of one task are not independent observations, so a cell's interval is indicative |
| `contextWindow` | **required**: the model's context window; both agents are given this one value |
| `limits` | optional, the same for both agents: `minutes` (the time limit of a run, 50), `steps` (adam's turn limit and OpenCode's `steps`, 200), `cancelGraceSeconds` (60) and `outputTokens` (the meter's clamp of every call's output, and OpenCode's output limit, 8192; a reasoning arm needs more: at 8192 the reasoning used it all and no answer came, 2026-11-21) |
| `timeouts` | optional: the meter's first-byte and idle timeouts in seconds |
| `tasks` | optional: task sources and grading, see Tasks |

A placeholder for the optional blocks (made-up numbers):

```json
{
  "urgency": { "asked": "bulk", "mechanism": "batch" },
  "mechanismPrices": { "batch": { "multiplier": 0.5 } },
  "wire": "anthropic",
  "wirePrices": { "anthropic": { "cachedInputPerMTok": 0.3, "cacheWritePerMTok": 3.75 } },
  "wirePaths": { "anthropic": "/anthropic/v1/messages" }
}
```

**Cache and cost by wire (ADR 0097 W7).** The meter serves `POST /r/<token>/v1/chat/completions`, `/responses` and
`/messages`; a run has one wire and a request to another wire's path is a `404`. It reads each wire's own usage
fields, the ones adam's wire crates read (*verified 2026-12-03*, `crates/adam-model-openai`, `-responses`, `-anthropic`):
Chat `prompt_tokens_details.cached_tokens`; Responses `input_tokens_details.cached_tokens` and `cache_write_tokens`
(streamed, in `response.completed`); Messages `cache_read_input_tokens` and `cache_creation_input_tokens`, with the
input the three added (streamed, `message_start` and `message_delta` merged). A number a wire does not report is
`null` in the ledger and `unknown` in the report, never 0. Each call's pending record carries `wire`; a ledger from
before this change shows `not recorded`. The report's section has one row per wire: runs, calls, input, cached input,
hit rate (cached over input, of the calls that reported it), cache write, output, cost at the wire's prices, latency
p50 and p95. To decide the opt-in text-delta path, run the bench once per wire on the same tasks and read the rows
side by side: a path earns its place where its hit rate holds, its cost does not rise and its pass rate does not
fall; a row with an `unknown` hit rate decides nothing. The pass rates are in the section above, per agent and arm.

**Cost and latency by mechanism.** The report has one row per mechanism: runs, calls, tokens in and out, the meter's
cost at the base prices, the cost at the mechanism's price, latency p50 and p95 per call, and how many calls were served
more immediately than asked. The meter writes `urgency`, `mechanism` and, on a downgrade, a `note`
(`asked`, `served`, `mechanism`, `cause`, adam's shape) on each call's pending record. The source is the configuration
checked against the wire: a call that streamed is `stream` whatever was configured (cause `observed`). adam's own note
is not read: `usage/v1` does not carry it. A ledger from before this change shows `not recorded`, with an unknown cost.

The file is `$BENCH_CONFIG` (default `~/.config/adam-bench/config.json`); results are in `$BENCH_HOME`
(default `~/.local/share/adam-bench`, also refused inside a work tree, as are `--ledger`, `--against` and `--out`). The schema is `SCHEMA` in
`bench/lib/config.mjs`.

```sh
BENCH_MODEL_API_KEY=... node bench/bin/bench.mjs config    # what may be shown of the configuration
node bench/bin/bench.mjs report                            # report.md from the ledger
node bench/bin/bench.mjs numbers                           # the figures per agent, from the ledger (NUMBERS.md)
node bench/bin/bench.mjs numbers --ledger after.jsonl --against before.jsonl
                                                           # ADR 0090: both ledgers and the change, on the tasks both finished
```

## How a run goes

```mermaid
sequenceDiagram
    autonumber
    participant H as harness (bin/bench.mjs)
    participant L as ledger (lib/ledger.mjs)
    participant Me as meter (lib/meter.mjs)
    participant E as the owner's endpoint
    participant A as agent (adam coder or OpenCode)
    participant R as grader (pristine task image, lib/grade.mjs)
    H->>L: reserve the per-run budget (lib/cap.mjs)
    H->>Me: open the run with its token and its arm fragment
    Note over H,A: the base of the task, the stack and the agent: "The agents" below
    loop each model call
        A->>Me: POST /r/token/v1/(chat/completions, responses or messages)
        Me->>L: pending record with the worst case
        Me->>E: key injected, model and arm rewritten, max tokens clamped
        E-->>Me: response with usage
        Me->>L: settled record with the actual cost (lib/cost.mjs)
        Me-->>A: response
    end
    H->>H: collect the patch of the final tree, at most 5 MB (collectPatch in lib/grade.mjs)
    loop three times
        H->>R: pristine container of the task image: git apply model.patch, /tests read-only, bash /tests/test.sh
        R-->>H: /logs/verifier/reward.txt, 1 or 0
    end
    H->>L: Done with the result, the unused reservation is free
    H->>L: the report reads the ledger (lib/report.mjs)
```

```mermaid
stateDiagram-v2
    [*] --> Planned
    Planned --> NotStarted: reservation would cross the cap
    Planned --> Reserved: reservation fits
    Reserved --> Preparing
    Reserved --> Interrupted: harness stopped
    Preparing --> Running
    Preparing --> Failed_infra: environment did not start
    Preparing --> Interrupted: harness stopped
    Running --> Collecting: agent ended, time or budget reached
    Running --> StoppedByCap: global cap reached
    Running --> Interrupted: harness stopped
    Collecting --> Grading: patch saved
    Collecting --> Interrupted: harness stopped
    Grading --> Grading: stopped, grade again from the saved patch
    Grading --> Done: three grades recorded
    Interrupted --> Planned: on resume, the spend stays as waste
    Interrupted --> Failed_infra: the third interruption, for good
    Failed_infra --> Planned: retry, at most two
    Done --> Grading: bench regrade, only when the grade is invalid
    Done --> [*]
    NotStarted --> Planned: a later start with room under the cap
    StoppedByCap --> [*]
```

The states and their transitions are `TRANSITIONS` in `bench/lib/ledger.mjs`, which refuses any other. The
harness that drives a run through them is `lib/runner.mjs`. **Resume** reads the
ledger (`resumeActions`): a `Done` or `StoppedByCap` run is never repeated, a `NotStarted` one is planned again by a start with room under the cap; a run that was
`Reserved`, `Preparing`, `Running`, `Collecting` or `Interrupted` starts again from scratch; a `Grading` run is
graded again and never run again; a `Failed_infra` run is retried twice and then given up, **unless its failure cannot change on a retry** (a clone the task image's git cannot read, a base that does not match its marker twice, a run id a driver refuses: `PermanentError` in `lib/errors.mjs`): that one is `final` at once and is left out like the third interruption. A run is allowed
**at most two interruptions**: the third time it ends `Failed_infra` for good (`final`), so an interrupted run is not paid
for on every restart. The report lists such a run among those left out, with its wasted spend.

## The guide

The rest of this guide is in [`docs/`](docs/):

- [What each piece does](docs/what-each-piece-does.md)
- [Tasks](docs/tasks.md)
- [Grading and what the host trusts](docs/grading-and-what-the-host-trusts.md)
- [The stack](docs/the-stack.md)
- [The agents](docs/the-agents.md)
- [OpenCode V2](docs/opencode-v2.md)
- [Agent variants](docs/agent-variants.md)
- [The shared system prompt](docs/the-shared-system-prompt.md)
- [The shared prompt's substitutions](docs/the-shared-prompt-substitutions.md)
- [The runner, the pilot and the run](docs/the-runner-pilot-and-run.md)
- [bench doctor and the dry run](docs/doctor-and-the-dry-run.md)
- [Tests and what is unverified](docs/tests-and-what-is-unverified.md)
