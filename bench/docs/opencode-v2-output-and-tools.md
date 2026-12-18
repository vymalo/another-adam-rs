# The bench: OpenCode V2 output, export and tools

Part of [OpenCode V2](opencode-v2.md). Checked at 2.3.0, 2026-11-17.

| Fact | At 2.3.0 | Differs from 1.19.x |
|---|---|---|
| tokens and cost | `step_finish` has `tokens` `{input, output, reasoning, cache: {read, write}}` and `cost`; the session totals are in the export | **no `total`** in `tokens` |
| export | `opencode session export [--standalone] <session>` prints `{info, messages}`; it needs a session id when stdin is not a terminal; a second process reads a session the first made when they share `HOME` | **`opencode export` became `opencode session export`** |
| tools offered | `edit glob grep question read shell skill subagent write execute`; `write` and `edit` take **`path`** | `bash` is `shell`, `task` is `subagent`, `filePath` is `path`, `execute` is new |
| background jobs | **`run` waits for the background shells, subagents and image jobs its prompt started**, prints `waiting for N background job(s)` (a `background_wait` event), has no time limit, and retries a failed model call (`retry` events). SIGTERM cancels the session and its jobs | **new** (the `CHANGELOG.md` of 2.x says it; retries seen when the stub was down) |

Tool names and the prompt: [the shared system prompt](the-shared-system-prompt.md).
