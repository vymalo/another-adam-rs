# Environment variables: the person's lease key

One part of the [environment variables](../environment.md) reference.

### What the person may do on a repository (`identity/v1`, roles that run workers)

With the lease key below, the coder asks GitHub **as the person** before it clones or pushes ([the coder](../coder-agent.md#what-the-person-may-do-on-a-repository)). It needs `PERSON_MODE` `optional` or `required`, `PERSON_ISSUER` and, to ask GitHub, `GITHUB_API_URL`. Without a lease key nothing is asked.

| Variable | What it does | Default |
|---|---|---|
| `PERSON_LEASE_KEY_FILE` | The file that holds this agent's lease key: a secret of at least 32 and at most 512 printable ASCII bytes (a trailing newline is cut). The orchestrator's `person.agents.<id>.leaseKey` is the same key. The coder sends it as the bearer of `POST {PERSON_ISSUER}/thread-tools/{thread}/person/lease`. Set this or `PERSON_LEASE_KEY`, not both | unset |
| `PERSON_LEASE_KEY` | The same key, from the environment. Use the file in a deployment: a variable is shown by tools that list a process's environment | unset |

A key that is too short, a file that cannot be read, both variables, or a key with the mode `off` is exit 78. The problem names the variable and never the key. The key is also scrubbed from every tool result.
