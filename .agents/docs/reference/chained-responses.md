# Chained responses: rules to check

For people: [Chained responses](../../../docs/reference/chained-responses.md). This page is what to check when you
change how the Responses wire builds a request or reads an answer.

## Invariants

* **The request is still a function of the journal.** The id and the fingerprint are in the assistant turn
  (`ProviderTurn::response`, `crates/adam-model/src/types.rs`), so a run resumes on any worker. A journal without
  them sends the whole history.
* **A turn chains only to what the provider holds.** `chain_point` in `crates/adam-model-responses/src/wire.rs`
  needs a turn that `replay_items` accepts (same model, wire, endpoint), a valid id, a fingerprint equal to the one
  recomputed over the rendered items up to the turn, and a non-empty tail.
* **Background and batch never chain.** They call `wire::build_request`, which is `State::Stateless`; `stamped` takes the link off.
* **Recovery is once.** `send_interactive` in `crates/adam-model-responses/src/lib.rs` resends in full only when the
  refused request was chained. `from_http` in `crates/adam-model-http/src/errors.rs` maps `response_not_found` and
  `previous_response_not_found` (400 or 404) to `ModelError::NotFound`.
* **A response with `"store": false` is not a chaining point.** `parse_response` in `wire.rs` leaves the
  `ResponseLink` off it. A `400` with another code than the two above is not retried.
* **A chain is trusted only while it is echoed.** `complete` and `stream` in `lib.rs` check that a chained call's
  answer carries the `previous_response_id` sent (`peek` reads a stream up to its first event). If not, the answer is
  dropped, `stop_chaining` sets the flag shared by the clones, and `send_stateless` sends the call again.
* **The prompt pair is not in the body**, so a chained body leaves it alone.

## Tests

`crates/adam-model-responses/tests/chain.rs`: a turn chained by id (complete and stream), recovery after expiry, a
changed history, another model, a client that does not chain, a signed prompt on a chained run, a gateway that ignores the id (complete and stream).
`crates/adam-model-http/src/errors.rs`: the error mapping. The shared suite
(`crates/adam-model-testkit/src/lib.rs`) accepts a chained second request.

## Evidence

* adam-gateway `crates/adam-gateway/src/responses.rs` (`continue_from`) and `error.rs`: `404` `response_not_found`.
  Before its chain fix, an emulated continuation carried only the previous turn.
* adam-gateway `crates/adam-gateway/src/signed_agents.rs`: no body check of the prompt envelope.
