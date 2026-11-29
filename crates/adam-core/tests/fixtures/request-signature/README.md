# Request signature test vectors (test only)

`v7-turn-signature.json` is copied byte for byte from the test vectors of the shared prompt-signature contract
(its vector V7, 2026-11-25): two request signatures (`adam-request/v1`) of one model request, V7a by a key named by a
certificate chain (`x5c`), V7b by a key id (`kid`). Ed25519 is deterministic, so the strings are exact.

Every key, seed and certificate in it is **test material only**, made from fixed seeds so that anyone can re-sign; none
is used anywhere else. Do not edit the file: copy it again from the contract's vectors when they change.

`crates/adam-core/tests/request_signature.rs` reproduces both strings with `adam_core::turn::sign_request_at`, verifies
them with `verify_request`, and checks that a changed body, method, path, run or `prompt_jti` fails.

`v7-responses-turn-signature.json` is **adam's own**, not the contract's: the same keys, run, `prompt_jti`, `iat` and
nonce as V7, signing a `POST /v1/responses` request (ADR 0097; the default wire) instead of a chat one. It shows the
signature is the same scheme on every wire, because it covers the method, the path and the body and nothing about which
API the path names. `the_responses_vectors_give_the_exact_strings_and_bind_their_path` reproduces both strings. It is
written by the ignored test `regenerate_the_responses_vectors` (`UPDATE_VECTORS=1`), so unlike the file above it may be
regenerated.
