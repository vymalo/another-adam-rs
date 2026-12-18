# Small features

- **Parallel tool calls:** `subagent_start` without `wait` declares `access`. `Tool::cancel_remote` stops a cancelled run's remote task.
- **`current_time`** (`src/clock.rs`): built in, no arguments, answers `{"epoch_ms": 1796878800123, "utc": "2026-12-10T05:00:00.123Z"}`. Always on, never behind a loader; an agent's own tool of that name wins.
- **Files by id:** an inbound payload's `files` (`FILES_KEY`, at most `MAX_INBOUND_FILES`, each `{fileId, mediaType, name?}`) become `ContentPart::File` parts of the user message (start, continuing run, delivered message). Nothing is kept; no byte is here (`src/files.rs`).
- **`session_send`** (card C11): `SessionSend::new(Arc<SessionInbox>)` messages another session of the same person. Offered only when a folder's `tools:` names it; off with `sessionSend: false`. Answers `delivered`, `not_delivered` or `unreachable` with the id, never the reason. Tests: `tests/session_send.rs`.
- **Eager tools** (ADR 0066, S2): `Listing::eager` (`with_eager`, `is_eager`) names the tools a lean agent always gets. `ToolCtx::source_ctx` serves a source's loader. A loaded tool a tracking source still holds is never journaled as removed.
