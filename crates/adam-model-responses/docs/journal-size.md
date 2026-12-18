# Journal size

Verified 2026-11-29 against OpenAI's reference and guides, with the sources, on the
evidence page of ADR 0097.
Not confirmed (*unverified*): that a gateway forwards `store`, `include` and a `function_call_output`
that carries images unchanged; that `include` is accepted for a model that does not reason.

## Journal size

A turn is journaled with the provider's items (opaque, never logged or shown). Bound, from
`tests/wire.rs`: the stored message is at most the raw items, plus the neutral text and arguments it
keeps beside them, plus 512 bytes of binding. The encrypted blob dominates and its size is the
provider's (not documented); measured with a blob of 2, 8 and 32 KiB, a turn costs the blob plus
about 0.8 KiB.

## Tests
