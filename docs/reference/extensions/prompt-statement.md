# The prompt-statement entry

A client that activated `prompt-statement/v1` puts one entry in a message's metadata under the URI:

```json
{"user": "<the person's COSE envelope, base64url>", "binding": "<base64url CBOR preimage of the envelope's payload>"}
```

Both members are required. In a project whose owner pays, a third one is `pledge`, the statement that the owner's device
signed, of the same form and size as `user`. No other is allowed. `user` is at most 1,024 base64url characters, `binding` at most 1,368
(1 KiB decoded). The agent checks shape and size only. The gateway recomputes the payload from the binding and verifies
the envelope.

- **Every model call of the run carries the pair**, byte for byte, as `Prompt-User-Signature` and `Prompt-Binding`, beside
  `X-Run-Id`. adam sends no `Prompt-Statement` and signs nothing. A newer message's pair replaces the old one; a message
  with no entry keeps the run's.
- **The owner's pledge goes with its pair.** Each of those calls also carries it as `Project-Pledge`. A newer pair without a
  pledge ends it, so no later call is charged to that owner. A `pledge` that is not a string of the right form refuses
  the message.
- **The card says so** with `params.pledge: true`. An agent without it would charge the person who wrote, so a caller sends
  it no message of such a project. adam refuses to call another agent for one over the compact wire when that agent's card lacks it. Over
  the other bindings adam sends neither the pair nor the pledge, so nobody is charged by them.
- **Not in a mixed batch.** A run with a pledge takes the one-run path.
- **The old shape is refused.** An entry with a `statement` member, a missing member or a malformed value refuses the
  message (the error names the member, never its value). A run whose stored state holds the old shape loads with no pair,
  so the gateway refuses its next call and the run parks.
- **Gateway refusals.** `prompt_expired` parks the run until the person's next signed message (`Park::UntilWoken`).
  `prompt_signature_invalid` and `prompt_signature_required` fail the call without parking. A limit of the project or an owner who ran out is a `402`, which parks the run until the
  next message, and the run's reason names which one it was. `project_too_many_in_flight`, `project_unavailable` and `budget_unavailable` park it on a timer.
  `project_refused` fails the call.
