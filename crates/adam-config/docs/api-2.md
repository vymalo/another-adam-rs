# API (2)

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
