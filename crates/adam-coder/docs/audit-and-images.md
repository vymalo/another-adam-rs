# Audit and images

## The `audit` plugin (ADR 0050)

A folder lists `plugins: [audit]`; another name is `Error::UnknownPlugin` (exit 78). The `chat`
profile registers it too. It is `adam_plugin::Audit` over `audit::LogSink` (`src/audit.rs`): one JSON
line per observed event in the process log, target `adam_audit`, message `audit event`, field `line`, and
`truncated: true` when a line past 256 KiB was cut.

With `OTEL_EXPORTER_OTLP_ENDPOINT` the same record also goes out over OTLP. `RUST_LOG` decides whether
`info` lines reach either sink. The plugin only observes: it never allows or refuses a call. A call a
hook program of `ADAM_HOOKS_FILE` refused appears as a `tool.denied` line with its reason; the dev stack's
`dev/hooks/no-git-push.sh` vetoes every way to push (`tests/dev_hooks.rs`). Tests: `tests/plugins.rs`.

## Pictures

With `MODEL_INPUT_MODALITIES=text,image` (off by default) `read_file` of a PNG, JPEG, GIF or WebP gives a
line (`` `shot.png` is an image (image/png, 120.0 KiB, 800×600) ``) and the picture follows. An SVG is text.
A picture over a limit, or from a source the deployment does not send, is a line, never an error.

Bytes live in `<WORKSPACE_ROOT>/images/<scope>/<sha256>.<ext>` per conversation (`FileImages`): private,
no link followed, 64 MiB a scope, hash checked on the first read in a process, never in the journal. The
janitor sweeps scopes: one with an open run stays, an idle one goes, one nobody can place goes after 30 days
(`IMAGE_SCOPE_BACKSTOP`). **An image is not scrubbed**
([Secrets](../../../docs/reference/coder-agent.md)).
