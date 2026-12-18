# adam-config

The configuration loader of adam-rs (ADR 0099): an optional YAML or JSON file, the environment over it, and
`${VAR}` / `${file:/path}` references so a secret is never in the file. It knows no setting: the caller gives it a
table of `Key`s (`adam_service::KEYS` and each binary's own rows). From a table it also writes the file's JSON
Schema, the effective configuration, and a file that adopts an environment.

Layers: default, then file (`--config`, `ADAM_CONFIG`, `/etc/adam/adam.yaml`), then environment. A secret key
must hold a `${VAR}` or `${file:..}` reference, never a literal. [All the rules](docs/loading-rules.md).

Every problem is collected; `ConfigErrors` is `Invalid` (exit 78) and carries no value read from a file or variable.

`Loader::new(TABLE, &env).load()` gives `Settings` (`get(var)`, `layer(var)`, `is_secret(var)`; `Debug` redacts
secrets). A list key is a comma-separated string. A row is `Key::new("limits.max_processes", "MAX_PROCESSES", Kind::Int).default_value("4")`. More: [schema and print](docs/schema.md), [testkit](docs/testkit.md).
Tests: `cargo nextest run -p adam-config` (maps and temp files, no process environment).
