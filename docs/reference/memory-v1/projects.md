# `memory/v1`: a project's memory

**Draft**, as [the page above it](../memory-v1.md) says.

A project has a memory of its own. The agent never asks who is in a project: the [`project` claim](../extensions/identity.md) of
each message says it, signed and good for that message alone. So a person who was taken out is out at the next message.

```mermaid
sequenceDiagram
  participant O as orchestrator, knows the members
  participant G as PersonGate (adam-person/src/gate.rs)
  participant R as run, si_recall and si_record (adam-llm-agent/src/si_memory.rs)
  participant S as PersonScope (adam-memory/src/resolver.rs)
  participant P as promotion pass (adam-memory-a2a/src/build.rs)
  O->>G: message, project {id, role, memory}
  G->>R: facts in the run's context
  R->>S: person, project, memory
  alt memory is left out
    S--xR: no memory, the person's own is not used
  else memory is read, and the run records
    S--xR: refused, nothing is kept
  else memory is write
    S-->>R: L1 of this agent in the project, L2 of the project
  end
  P->>P: three chats agree and the reviewer approves
  Note over P: the lesson is every agent's in the project
```

```mermaid
stateDiagram-v2
  [*] --> Local: an agent records it in a chat every member reads
  Local --> Shared: promoted, every agent of the project recalls it
  Local --> Gone: its author, a manager or the owner forgets it
  Shared --> Gone: a manager or the owner forgets it
  Shared --> Shared: a member's forget is refused
  Gone --> [*]
```

| | Where |
|---|---|
| L1 | what one agent learned in the project. Each entry says which person's run made it |
| L2 | what the project knows. Every agent of the project recalls it, and no other chat does |

- **A chat of one person** reads the memory and adds nothing, so no member learns from it what they may not read.
- **An agent that leaves** the project leaves its lessons. So does a person.
- **A member** deletes a `local` entry that only their own runs made. Once another agent met the same problem, it is not theirs alone.
- **One agent, one L1.** An agent lists and forgets its own L1 and the shared L2. A client that shows the whole project asks each of
  its agents, takes a `shared` entry once, by its `id`, and sends a forget to each of them.
- **A deleted project**: before it is gone, the orchestrator sends `forgetAll` for it to each of its agents, with a claim whose
  `role` is `owner`. An agent that did not answer is asked again. A tombstone stays: a hash, and no text.
- `places` names the one project of the call, with its id and no name.
