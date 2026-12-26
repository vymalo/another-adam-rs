# adam-llm-agent: built-ins

## `current_time`

Every agent has it (`src/clock.rs`): no arguments, answers `{"epoch_ms": 1796878800123, "utc": "2026-12-10T05:00:00.123Z"}`. It is always on. An agent's own tool of that name wins.

## The date in every request

`LlmAgentBuilder::current_date(true)` (a folder's `current_date: true`) sends `current_date_turn` with every model call: today's date in UTC, and that what the model remembers may be out of date. It is a user message after the history, before the interface language. It is never in `system` or in the history, so the cached prefix keeps its bytes. `RecordedRequest::date` says which date was sent. A small model skips `current_time`; this line it cannot skip. Off by default. Test: `tests/context_and_sources.rs`.

## Files by id

An inbound payload's `files` (`FILES_KEY`, at most `MAX_INBOUND_FILES`, each `{fileId, mediaType, name?}`) become `ContentPart::File` parts of the user message. Nothing is kept and no byte is here (`src/files.rs`).

## Session messaging (`session_send`, card C11)

`SessionSend::new(Arc<SessionInbox>)` messages another session of the same person. A folder's `tools:` must name it, and `sessionSend: false` turns it off. It answers `delivered`, `not_delivered` or `unreachable` with the id, never the reason. Tests: `tests/session_send.rs`.

## Tool sources (ADR 0066, S2)

`Listing::eager` (`with_eager`, `is_eager`) names the tools a lean agent always gets. `ToolCtx::source_ctx` serves a source's loader. A loaded tool that a tracking source still holds is never journaled as removed. `subagent_start` without `wait` declares `access`. `Tool::cancel_remote` stops a cancelled run's remote task.

The promotion reviewer is on [its page](reviewer.md).
