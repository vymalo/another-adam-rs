# Tests (4)

`tests/push.rs` (the official client and a local webhook: off by default and card flags, create/get/list/delete, secrets write-only,
another caller refused, disallowed URLs refused, each state change delivered in order with the token and the credentials,
a config in `SendMessage`, retry after 500s, **delivery resumes after a restart on the same store without loss**, give-up
after the bound, a redirect never followed, a private address refused at delivery), `tests/list_tasks.rs` (order, pages by
cursor, filters, isolation, bad and foreign tokens), `tests/card.rs` (the extended card needs authentication and shows the
extra entries; the signature verifies with the key set and fails when the card is altered; the extended card is signed too),
`src/signing.rs`'s `the_turn_keys_of_adam_core_sign_as_aws_lc_rs_does` (the turn signature of `adam-core`, pure Rust, gives
the bytes `aws-lc-rs` gives for the same PKCS#8 key)
and `tests/round_trip.rs`: a real A2A client (`a2a-client-lf`) against the router
over TCP, using `InMemoryBackend` (card, send, streaming, get, cancel,
resubscribe, `input-required` follow-ups, a message to a finished task as `-32004`, error mapping, malformed bodies
(`malformed_json_with_a_valid_token_is_rejected_cleanly`,
