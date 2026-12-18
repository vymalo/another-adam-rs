# notify-postgres: oversize events

`NOTIFY` rejects 8,000 bytes or more, so nothing over `MAX_PAYLOAD_BYTES` (7,999) is sent.

| Event | When too big |
|---|---|
| `Status` | keeps its status, loses the tail of `detail`, cut at a character boundary. The full text is in the run |
| `Step` | fits by construction (id 128 bytes, label 200 characters, detail 1,000). A tool call's `input` (up to 4 KiB) and `output` (up to 8 KiB, ADR 0011) that do not fit cross **without them** (`Encoded::Truncated`), the step whole. In one process (`ROLE=all`) nothing is lost |
| `TextDelta` | fits: at most `MAX_TEXT_DELTA_BYTES` (1,024) and a 128-byte stream id |
| `ReasoningDelta` | the same bounds. A process that predates the variant drops it, so reasoning is never taken for text in a rolling deploy |
| `Usage` (`usage/v1`) | fits (under 4 KiB). An older process drops it |
| `Progress`, `Custom`, `Artifact` | not sent to other processes (debug log). A file artifact over a payload (a file is up to 4 MiB) is dropped unserialized. Artifacts still reach subscribers through the durable poll (`RunView::artifacts`) |
| a signal | small unless the agent name is absurd; then dropped |

Unit tests build the largest of each bounded kind.

**There is no events table.** It would make events replayable, but add a write, schema, sequence and retention job to
every event, for a best-effort stream whose durable half is already the run record. Considered and rejected.
