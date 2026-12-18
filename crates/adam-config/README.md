# adam-config

The configuration loader of adam-rs (ADR 0099):
an optional YAML or JSON file, the environment over it, and `${VAR}` / `${file:/path}` references so a secret is never
in the file. It knows no setting: the caller gives it a table of `Key`s (`adam_service::KEYS` and each binary's own rows).
It also writes what a table implies: the JSON Schema of the file, the effective configuration, and a file that adopts an environment.

## Parts

- [What it does](docs/what-it-does.md)
- [API](docs/api.md), [more](docs/api-2.md)
- [Tests, The testkit (slice C2)](docs/tests.md)
- [The schema, `print` and the examples (slice C3)](docs/the-schema-print-and-the-examples-slice.md), [more](docs/the-schema-print-and-the-examples-slice-2.md)
