# The testkit (feature `testkit`)

`adam_config::testkit` brings `jsonschema` and the checks each table must pass: `check_table`, `asked_names`,
`assert_complete` (every variable a parser asks for is a row, and the reverse),
`each_key_alone_equals_its_variable_alone`, `defaults_equal_the_parsers`, `assert_schema_golden`
(`ADAM_UPDATE_GOLDEN=1` rewrites), `assert_schema_agrees_with_the_loader`, `assert_examples_are_valid` (each
example validates and loads; the `.full.` one sets every key), `assert_print_redacts_every_secret`,
`assert_sources_name_the_layer`, `assert_emit_file_writes_references`.

Tables: `adam_service::KEYS`, `adam_coder::config::keys()`, `adam_agent::config::keys()`.
