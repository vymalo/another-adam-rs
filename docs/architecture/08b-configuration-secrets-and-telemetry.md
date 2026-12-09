# Configuration, secrets and telemetry

How a process is configured, where its secrets come from and why they stay out of files and logs, and what it reports about itself. The crates are in [governance and support](05c-governance-and-support.md#configuration-telemetry-and-extension).

## Configuration

[`adam-config`](../../crates/adam-config/README.md) loads the configuration ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)). It knows no setting: the caller gives it a table of `Key`s. The tables are `adam_service::KEYS` and the rows of `adam-coder` and `adam-agent`. The three sidecar binaries read the environment only.

| Layer, lowest first | Source |
|---|---|
| Built-in default | the `Key` row |
| File | optional YAML or JSON: `--config`, else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`. Never the working directory |
| Environment | the variable of the `Key`; a blank variable is unset |

What holds:

* **A key not in the table is an error.** So is a value of the wrong kind. Every problem is collected, and the binaries exit 78 (`Invalid`).
* **A secret key holds a reference.** `${VAR}` or `${file:/abs/path}`. A literal secret is an error that names the key and never the value.
* **A substituted value is never scanned again.**
* **The schema and the examples come from the table.** `adam_config::schema::generate` builds the JSON Schema, and `emit_file` writes a file for the keys the environment sets, with secrets as `${VAR}`. [Environment variables](../reference/environment.md) is the reference.

## Secrets

A secret reaches a process from its environment, or from a file named by `${file:...}`. It is never in the configuration file. The code keeps it out of logs and outputs at these places:

| Where | What holds |
|---|---|
| `adam-config` | `Settings` prints secrets and referenced values as redacted. `effective` writes a held secret as `<redacted>`. No error message carries a value |
| Credential types | `StaticToken`, `ScopedToken` and `HostScoped` in `adam-workspace` print `<redacted>` in `Debug` |
| `Redactor` (`adam-code-tools`) | replaces the exact value of each registered secret, and its Base64 form, in tool results and errors, check progress lines and the agent's final failure message |
| `Redactor` (`adam-mcp`) | registers every value that `${VAR}` expansion put into an MCP server's command, arguments, environment, URL or headers, in plain, URL-encoded and JSON-escaped form. Server errors and stderr pass through it before they are logged or shown |
| `StepIo` (`adam-llm-agent`) | scrubs every string of a step's input and output with the agent's redactor, then cuts them to 4 KiB and 8 KiB. Redaction comes first, so a cut cannot leave half a secret |
| `adam-coder` | `protect` hides each `${VAR}` an agent's `mcp.json` names from the processes of runs (`HidingEnvironment`) and registers its value with the redactor |
| `adam-otel` | an invalid endpoint is an error that names the variable and never echoes the value; a URL with a user name or password is refused |

A redactor replaces exact values. It is not a detector: a secret that was never registered, or was hashed or split across lines, is not found. The server refuses to start without an A2A bearer token ([the roles](05d-processes-and-profiles.md#processes-and-roles)).

## Telemetry

[`adam-otel`](../../crates/adam-otel/README.md) sends spans, metrics and logs over OTLP/HTTP ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md)).

* **Off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set.** With no endpoint, `Otel::start` builds no exporter and no thread.
* **Never a run's failure.** The batch queue is bounded (2048 spans); a full queue drops, and an export failure is a log line.
* **The labels are a closed set.** A label value passes `labels::Name` (`[a-z0-9._-]`, at most 64 bytes), or the point is not recorded. Run states and token directions are enums.
* **Spans only.** Log lines do not become span events.
* **What is measured.** `adam-runtime` counts runs by state. `adam-llm-agent` records `adam.tool.duration`, `adam.llm.tokens` and `adam.llm.duration`.

The processes that compose the layer beside their JSON log layer are `adam-coder`, `adam-agent`, `adam-egress` and `adam-git-sandbox`.
