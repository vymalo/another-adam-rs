# What a pass does

1. **Locally**, as the built-in pass does: submit L1's changed problems as evidence and find the candidates with the pure
   rule (`adam_memory::PassLocal`). No candidate, no call: the delegate is not even asked.
2. Read the delegate's agent card (`<url>/.well-known/agent-card.json`). If it does not declare
   `https://agents.vymalo.com/a2a/extensions/promotion/v1`, fail `Unsupported` and send nothing.
3. Send **one task**: a user message with one `DataPart` (`application/vnd.adam.promotion+json`,
   `adam.promotion.request/v1`), the extension in `A2A-Extensions` and in the message, and the message id
   `promo:<pass id>`. Poll `GetTask` (500 ms, growing to 10 s) until the task ends or the deadline passes.
4. Validate the **whole** answer (one artifact, one `DataPart`, `adam.promotion.verdicts/v1`, parsed with
   `deny_unknown_fields`), then record each approval through `Memory::record`.

The request holds: the pass id, the thresholds, and per candidate its promotion id, audience, scrubbed root cause and
remedy, counts, score and the opaque `l1:` labels. It holds **no L1 key, no run, conversation or caller id, no message,
no tool output, no repository, path or host, and no token**; the tests read it off the wire.
