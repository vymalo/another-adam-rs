# The schema, `print` and the examples (slice C3) (2)

The testkit gains `assert_schema_golden` (equal to the committed file; `ADAM_UPDATE_GOLDEN=1` rewrites it),
`assert_schema_agrees_with_the_loader`, `assert_examples_are_valid` (every example file validates against the schema, loads,
and the `.full.` one sets every key), `assert_print_redacts_every_secret`, `assert_sources_name_the_layer` and
`assert_emit_file_writes_references`. The `testkit` feature brings `jsonschema` (already in the tree).
