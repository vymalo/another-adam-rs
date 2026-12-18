# The prompt-statement entry

A client that activated `prompt-statement/v1` puts one entry in a message's metadata under the URI:

```json
{"user": "<the person's COSE envelope, base64url>", "binding": "<base64url CBOR preimage of the envelope's payload>"}
```

Both members are required, no other is allowed. `user` is at most 1,024 base64url characters, `binding` at most 1,368
(1 KiB decoded). The agent checks shape and size only. The gateway recomputes the payload from the binding and verifies
the envelope.

- **Every model call of the run carries the pair**, byte for byte, as `Prompt-User-Signature` and `Prompt-Binding`, beside
  `X-Run-Id`. adam sends no `Prompt-Statement` and signs nothing. A newer message's pair replaces the old one; a message
  with no entry keeps the run's.
- **The old shape is refused.** An entry with a `statement` member, a missing member or a malformed value refuses the
  message (the error names the member, never its value). A run whose stored state holds the old shape loads with no pair,
  so the gateway refuses its next call and the run parks.
- **Gateway refusals.** `prompt_expired` parks the run until the person's next signed message (`Park::UntilWoken`).
  `prompt_signature_invalid` and `prompt_signature_required` fail the call without parking.
