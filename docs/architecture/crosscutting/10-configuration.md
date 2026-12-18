# Configuration

`adam-config` loads the configuration (ADR 0099). It knows no setting: the caller gives it a table of `Key`s. The tables are `adam_service::KEYS` and the rows of `adam-coder` and `adam-agent`. The three sidecar binaries read the environment only.

| Layer, lowest first | Source |
|---|---|
| Built-in default | the `Key` row |
| File | optional YAML or JSON: `--config`, else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`. Never the working directory |
| Environment | the `Key`'s variable; a blank variable is unset |

* **An unknown key is an error.** So is a value of the wrong kind. Every problem is collected, and the binaries exit 78 (`Invalid`).
* **A secret key holds a reference**: `${VAR}` or `${file:/abs/path}`. A literal secret is an error naming the key, never the value.
* **A substituted value is never scanned again.**
* **Schema and examples come from the table.** `adam_config::schema::generate` builds the JSON Schema; `emit_file` writes a file for the keys the environment sets, secrets as `${VAR}`. Reference: [Environment variables](../../reference/environment.md).
