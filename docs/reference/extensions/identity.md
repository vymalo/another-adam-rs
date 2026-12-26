# The identity entry

`identity/v1` tells the agent who a message was sent for: a short-lived assertion the orchestrator signs, with a pseudonym
and no e-mail address. The agent checks it before anything is written, and refuses a bad one in every mode.

Keys that cannot be had are a retryable error: the agent never serves a message it could not check. The run keeps the
facts in the protected context key `vymalo.verifiedPerson`, never the assertion.

The card says `params.claims: ["github"]`, `params.project: true` and `params.memory: true`: the agent reads the claims `project`
and `memory`. An agent that does not say it must not be sent the claim, because it refuses a claim it does not know.

| `project` | Meaning |
|---|---|
| `id` | the project the message belongs to, 1 to 64 bytes |
| `role` | `owner`, `manager` or `member`: what the person is in it when the message is sent |
| `memory` | `write` for a chat every member reads, `read` for a chat of one person. Left out: the run has no memory |

Outside a project, `memory` says what the run may do with what the agent learned with this person. A message with both claims is
refused.

| `memory` | The run |
|---|---|
| `write` | recalls and records |
| `read` | recalls only: the person switched learning off |
| `none` | has no memory |
| left out | as the agent's own settings say |

```mermaid
sequenceDiagram
  participant O as orchestrator, knows the person's switches
  participant G as PersonGate (adam-person/src/gate.rs)
  participant R as si_recall and si_record (adam-llm-agent/src/si_memory.rs)
  O->>G: message, memory
  alt project and memory, or a word that is none of the three
    G-->>O: refused
  end
  G->>R: facts in the run's context
  alt none
    R--xR: no memory
  else read, and the run records
    R--xR: refused, nothing is kept
  else write
    R->>R: L1 of this agent with this person
  end
```

```mermaid
stateDiagram-v2
  [*] --> Said: a message brings the claim
  Said --> Said: the next message says it again
  Said --> ReadOnly: a schedule made with write fires
  ReadOnly --> [*]
```

- A run in a project uses [the project's memory](../memory-v1/projects.md) and never the person's own.
- A task never changes person or project. The people of one project share its chats, so a finished task of one is continued by the
  next, in a run of their own.
- A schedule made in a project fires there with no memory: nobody checks then that the person is still in it. Outside one, `write` becomes `read` there, for the same reason.

See [the settings](../environment/04-a2a-features-signing-traces-and-notifications-03.md#who-the-person-is-identityv1-roles-that-serve-a2a)
and [the checks](../../../crates/adam-person/README.md).
