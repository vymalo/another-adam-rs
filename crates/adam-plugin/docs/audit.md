# adam-plugin: `Audit`

`Audit<W: Write + Send + Sync>` (ADR 0050, H6b) is a plugin that writes each observed event as one JSON line (already
bounded and scrubbed) to `W`, once per event key, so a replay adds nothing. It is off unless a deployment registers it
and an agent file names it in `plugins:` (H6a). A failing writer is a counted observer failure.

`W` must be `Sync` since ADR 0101: its state is an `adam_cell::Cell`, which lends `&W` to every thread. A writer that is
only `Send` goes behind your own `tokio::sync::Mutex` or a channel.

Tests: `tests/audit.rs`, golden `tests/golden/audit_lines.json` (write it with `UPDATE_GOLDEN=1`).
