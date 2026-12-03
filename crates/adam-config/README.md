# adam-config

The configuration loader of adam-rs ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)):
an optional YAML or JSON file, the environment over it, and `${VAR}` / `${file:/path}` references so a secret is never
in the file. It knows no setting: the caller gives it a table of `Key`s (`adam_service::KEYS` and each binary's own rows).
It also writes what a table implies: the JSON Schema of the file, the effective configuration, and a file that adopts an environment.

## What it does

| Step | Rule |
|---|---|
| Which file | `Loader::config_flag` (`--config`), else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`. Asked for and missing is an error; the default path missing is no file. `ADAM_CONFIG` set and blank turns the default off. Never the working directory |
| Read | at most 1 MiB, UTF-8, extension `.yaml`, `.yml` or `.json` (any other is an error) |
| Parse | YAML 1.2 (`no` is a string) or JSON, into the same value. Aliases are bounded (an alias bomb is refused), merge keys, unknown tags and duplicate keys are refused |
| Keys | dotted snake_case (`model.base_url`), nested or as a dotted name. A key not in the table is an error naming the closest; a value of the wrong kind is an error |
| References | `${VAR}` (unset or blank is an error), `${VAR:-default}`, `${file:/abs/path}` (at most 64 KiB, UTF-8, trailing newlines removed, empty is an error), `$${` is a literal `${`. Any other `${` is an error. A substituted value is never scanned again |
| Secret keys | `Key::secret()` must hold a reference and no default; a literal is an error naming the key, never the value. `Key::url_password()` lets a URL with no password be literal |
| Layers | built-in default, then the file, then the environment (`Key::var`, today's names). A blank variable is unset and never hides the file's value, unless the key is `allow_empty()` |

Every problem is collected, and `ConfigErrors` is `Invalid` (`adam_error::Classify`), which the binaries exit with 78.
No message carries a value read from a file or variable.

## API

| Item | Purpose |
|---|---|
| `Key`, `Kind`, `Secret` | one row of the table: key, variable, kind, secret rule, default, `allow_empty` |
| `Lookup` | `name -> Option<String>`; implemented for closures, `HashMap`, `BTreeMap`, `ProcessEnv`, `Settings` |
| `Loader::new(table, env).config_flag(..).default_path(..).load()` | the one entry point |
| `Settings` | the result: `get(var)`, `layer(var)`, `is_secret(var)`, `file()`, `file_keys()`. `Debug` redacts secrets and anything resolved from a reference |
| `schema::generate(table, &Options)`, `schema::render(&Value)` | the JSON Schema (draft 2020-12) of the file, and its committed text (keys sorted, two-space indent) |
| `effective(table, &Settings, sources)` | the configuration in force as YAML; a value held as a secret is `"<redacted>"`; `sources` ends each line with `# default`, `# file` or `# env` |
| `emit_file(table, &dyn Lookup, schema_url)` | a file for the keys the environment sets; a secret is `${VAR}`, never its value; a literal `${` is written `$${` |
| `ConfigErrors`, `Problem`, `RefFileReason` | every problem found |

A list key is carried as a comma-separated string, so an element with a comma is an error. A `Kind::Json` value is
carried as compact JSON and its strings are not expanded.

```rust
use std::collections::HashMap;
use adam_config::{Key, Kind, Loader};

const TABLE: &[Key] = &[
    Key::new("limits.max_processes", "MAX_PROCESSES", Kind::Int).default_value("4"),
    Key::new("model.api_key", "MODEL_API_KEY", Kind::String).secret(),
];
let env: HashMap<String, String> = HashMap::new();
let settings = Loader::new(TABLE, &env).load().unwrap();
assert_eq!(settings.get("MAX_PROCESSES").as_deref(), Some("4"));
```

## Tests

`cargo nextest run -p adam-config`: `tests/loader.rs` holds the cases ADR 0099 slice C1 lists. They use a map as the
environment and temporary files; none reads the process environment or a database.

## The testkit (slice C2)

`features = ["testkit"]` adds `adam_config::testkit`, the checks each binary's table must pass: `check_table`, `asked_names` and
`assert_complete` (every variable a parser asks for is a row, and the reverse), `each_key_alone_equals_its_variable_alone`
and `defaults_equal_the_parsers`. The tables are `adam_service::KEYS`, `adam_coder::config::keys()` and
`adam_agent::config::keys()`; the three sidecar binaries stay environment only.

## The schema, `print` and the examples (slice C3)

`schema::generate` builds the schema from the table, so it is never written by hand: nested objects from the dotted keys,
a type from the `Kind`, the built-in `default`, `additionalProperties: false` at every level, and `x-adam-env` (the
variable that overrides the key). A number or a flag may also be a `${...}` string. A key that is a string takes a string,
so `retention.days` is `"90"`. A secret key takes a string that holds a reference (its `pattern`), and a URL key says that
a password in it is a reference. The one thing a table does not hold is the sentence of meaning: the caller passes it
(`Options::describe`; the binaries' tests read it from `docs/reference/environment.md`).

The reference page has parts in `docs/reference/environment/`. `testkit::reference_page` reads the page and its parts
as one text, in order, for the binaries' tests.

A file may carry a top-level `$schema` string, which names its schema and sets nothing; a YAML file names it in a
`# yaml-language-server: $schema=...` comment.

The testkit gains `assert_schema_golden` (equal to the committed file; `ADAM_UPDATE_GOLDEN=1` rewrites it),
`assert_schema_agrees_with_the_loader`, `assert_examples_are_valid` (every example file validates against the schema, loads,
and the `.full.` one sets every key), `assert_print_redacts_every_secret`, `assert_sources_name_the_layer` and
`assert_emit_file_writes_references`. The `testkit` feature brings `jsonschema` (already in the tree).
