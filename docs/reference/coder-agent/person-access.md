# What the person may do on a repository

With `PERSON_MODE` on and a lease key (`PERSON_LEASE_KEY_FILE` or `PERSON_LEASE_KEY`, [environment](../environment.md)), the coder asks GitHub **as the person** first. It does so before touching a repository (ADR 0072, second slice). The App's credential reaches more
than the person does, so it is never the answer to "may they".

| Before | Needs | Tool |
|---|---|---|
| a clone, a fetch, the default branch | read (`pull`) | `prepare_workspace`, a reference checked out on first use |
| a commit and a push | write (`push`) | `commit_and_push`, `publish_scratch` |

1. The assertion is held in memory when the gate accepts it (`adam_person::PersonAccess::hold`), never in the context,
   journal or a log.
2. The first check of a job redeems a lease of the person's token: `POST {PERSON_ISSUER}/thread-tools/{thread}/person/lease`
   (lease key as bearer, assertion as body). The token stays in memory until 30 s before it ends, then is leased again
   while the assertion lasts. The coder doesn't renew a lease: it skips the answer's `renewal` handle.
3. `GET /repos/{owner}/{name}` with that token says whether the person may. The tool refuses before anything is cloned or
   pushed, in one sentence naming no token, key or host.

[Refusals and limits](person-access-refusals.md).
