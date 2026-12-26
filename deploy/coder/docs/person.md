# Who the person is (`identity/v1`)

The chart has no value for it yet. Set these in `config.extraEnv`: `PERSON_MODE` (`off` default, `optional`, `required`), `PERSON_ISSUER`, `PERSON_AUDIENCE`, `PERSON_JWKS_URL`, `PERSON_CA_FILE` for an orchestrator behind a private CA, and `PERSON_REQUIRED` for `required: true` on the card. Leave the mode off until the orchestrator signs for this agent. They are not the `identity.*` values of [the `/rpc` check](rpc-check.md). Settings: [environment reference](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-03.md#who-the-person-is-identityv1-roles-that-serve-a2a).

**What the person may do.** Set `PERSON_LEASE_KEY_FILE` to a mounted secret, in `config.extraEnv`. Not with `topology: split`.

**A mirror for each person.** With the mode on, a run pod mounts only its person's mirror, `git/p-<label>/<host>/<owner>/<repo>.git`. The coder plans the mounts; the chart needs no value. **The volume grows with people times repositories**: [size it](../../../.agents/docs/reference/person-mirrors.md#storage-for-the-chart).

Back to [the chart](../README.md).
