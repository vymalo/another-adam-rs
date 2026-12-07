# The bench: OpenCode V2

Part of the [bench guide](../README.md).

## OpenCode V2

The owner chose OpenCode V2 (`@opencode/cli` 2.x) for the benchmark. Every fact of the plan's recommendation 3 was
verified on 1.19.6 only, so each was checked again against **2.3.0**: the binary of the pin, run on this machine against a
local OpenAI-compatible stub (the test `opencode.test.mjs` repeats it with `BENCH_TEST_OPENCODE_BIN`), and its source at the
tag `v2.3.0` (`raw.githubusercontent.com/anomalyco/opencode/v2.3.0`) and its `CHANGELOG.md`.

| Fact | At 2.3.0 | How, 2026-11-17 | Differs from 1.19.x |
|---|---|---|---|
| headless command | `opencode run [flags] [message...]`, `--format default\|json`, `--model provider/model#variant`, `--auto`, `--title`; `--standalone` runs a private server instead of the background service | `opencode run --help`, `opencode --help` | **no `--dir`**: the working directory is the directory; **`--standalone` is new** |
| the statement | on stdin it reaches the model byte for byte; `--title` leaves two requests for a two-step task (three without it) | stub's journal | none |
| `instructions` in the configuration, and an agent's `prompt` | both are in the configuration schema; `instructions` files are sent as "Instructions from: <path>" system text (see "The shared system prompt") | source at `v2.3.0` and the bundle's strings; **not run** | none known |
| `OPENCODE_CONFIG_CONTENT` | read; with `OPENCODE_CONFIG`, `OPENCODE_CLI_CONFIG_CONTENT` and `OPENCODE_CONFIG_DIR` | the names are in the binary; a config with the provider, model, `small_model`, `permission`, agent `steps`, `autoupdate` and `share` ran | none |
| provider | `@ai-sdk/openai-compatible` at the stub's address; the model's id reaches the request; `stream_options.include_usage` is set; the limit is sent as **`max_completion_tokens`** (8192) | stub's journal | 1.19 sent `max_tokens`; the meter clamps both |
| `permission` | `external_directory: deny` refuses a write outside the directory (`Permission denied: external_directory`); `question` accepts only an action | stub's journal; `packages/core/src/v1/config/permission.ts` | none |
| agent `steps` | in the schema (`packages/core/src/v1/config/agent.ts`, with `maxSteps` deprecated) | source. **Its effect was not run**: a bad value (`"x"`) was accepted without an error, so the stub proves nothing about `steps`, `small_model`, `autoupdate` or `share` | none |
| `OPENCODE_DISABLE_AUTOUPDATE`, `OPENCODE_DISABLE_MODELS_FETCH` | both names are in the binary; the run made no network request but the stub's | strings of the binary, the stub's journal | none |
| tokens and cost | `step_finish` has `tokens` `{input, output, reasoning, cache: {read, write}}` and `cost`; the session's totals are in the export | the JSON stream, the export | **no `total`** in `tokens` |
| export | `opencode session export [--standalone] <session>` prints `{info, messages}`; it needs a session id when stdin is not a terminal; a second process reads a session the first one made when they share `HOME` | run, then export, on this machine | **`opencode export` became `opencode session export`** |
| tools offered | `edit glob grep question read shell skill subagent write execute`; `write` and `edit` take **`path`** | stub's journal | `bash` is `shell`, `task` is `subagent`, `filePath` is `path`, `execute` is new |
| background jobs | **`run` waits for the background shells, subagents and image jobs its prompt started**, prints `waiting for N background job(s)` (a `background_wait` event) and has no time limit; SIGTERM cancels the session and its jobs; a failed model call is retried (`retry` events) | `CHANGELOG.md` of 2.x ("`opencode run` now waits for the background shell commands, subagents, and image jobs"); the retries seen when the stub was down | **new** |

**Background subagents** (V2 runs them in the background by default and tells the parent when they are idle). The choice:
**leave them on and let `run` wait for them.** `run` ends only when they are done, so the run's patch is the work of all
of them; the container's time limit (50 minutes) is the only bound, as for adam, and a run that is killed at it is
`timeout`. Turning subagents off would take away a tool that adam has too (its `explorer` and `reviewer`) and the report
would compare a handicapped agent. The cost is the same as for adam: the meter counts every call of every session. OpenCode's
own stream shows the main session only, so `selfReported` is lower than the meter's when subagents work; the export has them. `selfReported.input` is every input token, the cached ones included, as the meter's and adam's are (OpenCode's own `tokens.input` leaves the cache reads and writes out, so the driver adds them back); `cached` is a part of it. The meter's cost is the source of truth.
The refusal of a call is retried by OpenCode, so the harness watches the meter and ends the container itself (`budget_hit`). The end
of a run, at the time limit or on a refusal, is the same for both agents: a polite stop (OpenCode: SIGTERM; adam: `CancelTask`), the
configured cancel grace, then a forced stop. OpenCode's stderr is capped at 1 MiB inside the container.

**Fairness.** Both agents get the same step limit, the same context window, the same cancel grace, **the same uid**
(10001) and **the same CPU and memory** from one setting (`lib/runtime.mjs`, recorded in the configuration fingerprint
and in the run record as `limits: runtime`); a task's own `cpus` and `memory_mb` are for its environment check and its
grading, never for an arm. The clock of a run starts when the agent is started
(adam: the first message; OpenCode: the container), and adam's `wallMs` is the time to the decision, not the cancel grace.
OpenCode needs no network to load its provider (*verified 2026-11-17*: it ran with the proxy dead and a new home).

**What cannot be made equal** (the report says so): the tool guides inside the system prompts (the task sections are shared: "The shared system prompt"), the tool sets, the subagents (adam's 40 turns,
OpenCode's `task`), compaction, retries and prompt caching; adam's check-cycle rule and pull request flow; OpenCode's
own process runs inside the sandbox, adam's runs outside it; the one line of preamble; the nudge against OpenCode's denied
`question` tool; LSP; and what a step limit means.

```mermaid
sequenceDiagram
    autonumber
    participant R as runner (lib/runner.mjs)
    participant D as driver (lib/agents/*.mjs)
    participant G as git server
    participant S as stack (lib/stack.mjs)
    participant A as agent
    participant M as meter (lib/meter.mjs)
    R->>D: prepare(ctx)
    alt adam
        D->>G: push the base (lib/gitops.mjs)
        D->>S: reset the slot, start the coder with the run's settings
        R->>D: run(ctx)
        D->>A: SendStreamingMessage (lib/a2a.mjs)
        loop every 10 s
            D->>A: GetTask
        end
        D->>A: one fixed reply on the first input-required, CancelTask on the second or at the limit
    else OpenCode
        D->>S: clone the base into a directory of the volume, mount the verified binary
        R->>D: run(ctx)
        D->>A: opencode run in a container of the task image
    end
    A->>M: model calls
    R->>D: collect(ctx)
    R->>D: stop(ctx): the agent and what it started are removed and confirmed
    D->>S: read the final tree as a tar stream into a directory the harness owns
    D-->>R: the patch
    R->>D: cleanup(ctx)
```
