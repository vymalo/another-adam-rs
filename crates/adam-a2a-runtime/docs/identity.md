# Identity (`identity/v1`)

Entry and checks: [Extensions](../../../docs/reference/extensions/identity.md).

With `with_person_gate` (a gate of [`adam-person`](../../adam-person/README.md) whose mode is not
`off`), every message is checked **before anything is written**. A bad assertion is `invalid params` in
every mode; so is a missing one when the mode is `required`. Keys that cannot be had are
`unavailable`, which clients retry. A good assertion `{"sub", "links"?, "project"?}` becomes the context key
`vymalo.verifiedPerson`; the newest message wins, and in `optional` mode a message without one clears it.
A message to a task of another person or project is refused. A finished task of the same project is continued
whoever of its people asked. A schedule records the project without its memory (`VerifiedPerson::for_later`). Tests: `tests/identity.rs`.

