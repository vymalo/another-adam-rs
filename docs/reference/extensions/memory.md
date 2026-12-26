# The memory entry

A message that activates `memory/v1` carries `metadata[URI] = {"op": "places" | "list" | "forget" | "forgetAll", ...}` and
starts no run. The answer is a `completed` task with a `memory` artifact. The operations: [`memory/v1`](../memory-v1.md).

```mermaid
sequenceDiagram
  participant C as client, for a person
  participant B as submit (adam-a2a-runtime/src/backend.rs)
  participant G as PersonGate (src/verified_person.rs)
  participant M as MemoryPages (src/memory.rs)
  participant S as StoreCatalog (adam-memory/src/catalog_store.rs)
  C->>B: message, metadata[memory/v1] and metadata[identity/v1]
  alt A2A_MEMORY is off
    B-->>C: invalid params
  end
  B->>G: the assertion of this message
  alt bad or replayed assertion
    G-->>C: invalid params
  end
  G->>M: the verified person, or nobody
  alt nobody
    M-->>C: invalid params
  end
  M->>S: Reader::new(sub), place, query
  S->>S: is the reader in this place now?
  S-->>M: a page, or a refusal
  M-->>C: completed task, artifact "memory"
```

```mermaid
stateDiagram-v2
  [*] --> Off
  Off --> Refused_at_start: A2A_MEMORY=true and PERSON_MODE=off, exit 78
  Off --> Starting: A2A_MEMORY=true and PERSON_MODE on
  Starting --> Served: L1 opens, and MEMORY_URL is unset or all of its stores answer
  Starting --> Not_served: a part of the memory is out of reach, one error line
  Not_served --> Served: restart
  Served --> [*]
```

- **Only a verified person.** With `PERSON_MODE=optional`, a call with no assertion is refused. Nothing of an earlier call is
  kept: the person and their role are read at every call.
- **All of the memory or none.** A process that can't reach the L2 lessons or their evidence does not list the extension. A
  forget there would leave a lesson behind and say it was gone.
- **One process.** A process with `ROLE=control-plane` holds no L1, so it does not serve it. Run `ROLE=all`.
- `params.ops` on the card names what may be called. `params.agent` is the id of the agent's own `agent` place: a client knows
  the agent by an id of its own.
- Refused with `invalid params`: an unknown member, one that names a person included, a place the person can't see, and what the
  [rules](../memory-v1/entries.md) bound. Refused with `unsupported operation`: an entry the person sees and may not delete. A
  store that fails is an internal error to try again; its own words stay in the process.
- `sources[].conversation` is the context id the client used. A conversation that no A2A client started is counted, not named.
- **A project** is served to who the call's own assertion says is in it, with their role ([how](../memory-v1/projects.md)). Without
  that claim, or for another project, the answer is the one for a project that does not exist.
- The id of an `agent` place is the agent's own `name`, from its folder.
