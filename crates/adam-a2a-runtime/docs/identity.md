# Identity (`identity/v1`)

With `RuntimeTaskBackend::with_person_gate` (an [`adam-person`](../../adam-person/README.md) gate whose mode is not `off`), every message is checked **before anything is written**.

- A bad assertion on a message that activated the extension: `invalid params`, in every mode. So is no assertion in `required` mode, or a message that did not activate it in that mode.
- Keys that cannot be had: `unavailable`, which a client retries. The backend never serves a message it could not check.
- A good assertion's facts, `{"sub", "links"?}`, are the context key `CONTEXT_VERIFIED_PERSON` (`vymalo.verifiedPerson`, protected; read with `verified_person`). The newest message wins; in `optional` mode a message with none clears it.
- `with_person_access` also holds the assertion in memory for the lease of the person's token, nowhere else.
- A message to another person's task is refused and delivers nothing; a referenced task of another person is not continued. A child session's message is checked; its run takes no facts yet.

Mode `off` or no gate: the context is as it was. Tests: `tests/identity.rs`. Entry: [Extensions](../../../docs/reference/extensions.md#the-identity-entry).
