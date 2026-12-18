# Tests (5)

`wrong_content_type_is_rejected_cleanly`,
`an_oversized_body_is_an_invalid_request`), authentication on every route,
keepalive frames, caller isolation). Unit tests in `src/backend.rs`
(`class_table`, `the_source_is_kept_and_not_repeated_in_the_message`,
`a2a_errors_do_not_leak_the_cause`, the extension entries of `src/extensions.rs`, `steer/v1` included, `locale/v1`'s card entry and its reading (`src/locale.rs`), `reasoning/v1`'s entry and its reading (`src/reasoning.rs`), `model-pick/v1`'s entry and its reading (`src/model_pick.rs`: the choices with their `efforts`, the named default `params.defaultModel` and `params.defaultEfforts`, the default never a pick), `file-refs/v1`'s entry and the card's `defaultInputModes` with it (`FILE_INPUT_TYPES`, `src/card.rs`), `prompt-statement/v1`'s entry and its reading (`src/prompt_statement.rs`: activation, an absent envelope, every malformed entry refused without its value), the send paths and
the legacy push config of `src/rest.rs`, and which paths are public in `src/docs.rs` and `src/auth.rs`). The crate's own
dev-dependency turns on `test-util`. Offline, no environment variables.
