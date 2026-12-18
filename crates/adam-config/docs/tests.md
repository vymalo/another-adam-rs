# Tests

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
