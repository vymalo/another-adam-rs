# The identity entry

`identity/v1` tells the agent who a message was sent for: a short-lived assertion the orchestrator signs, with a pseudonym
and no e-mail address. The agent checks it before anything is written, and refuses a bad one in every mode.

Keys that cannot be had are a retryable error: the agent never serves a message it could not check. The run keeps the
facts in the protected context key `vymalo.verifiedPerson`, never the assertion.

See [the settings](../environment/04-a2a-features-signing-traces-and-notifications-03.md#who-the-person-is-identityv1-roles-that-serve-a2a)
and [the checks](../../../crates/adam-person/README.md).
