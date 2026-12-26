# adam-memory: the catalog over the real stores

`StoreCatalog` is what a person sees of L1 and L2. The contract is [`memory/v1`](../../../docs/reference/memory-v1.md).

```mermaid
sequenceDiagram
  participant C as Caller, with a verified person
  participant S as StoreCatalog (catalog_store.rs)
  participant P as ProjectMembers
  participant E as Evidence (L2)
  participant M as Memory (L2)
  participant L as SiMemory (L1)
  C->>S: forget(reader, place, id)
  opt a project
    S->>P: role(reader, project), at every call
    P-->>S: no role
    S--xC: PlaceNotFound, nothing read
  end
  S->>M: recall, and the evidence and L1 with it
  alt the reader may not delete it
    S--xC: ForgetDenied, nothing deleted
  else
    S->>E: forget: the records go, a tombstone stays
    S->>M: forget: the lesson goes
    S->>L: forget: the problem goes, a tombstone tells the other copies
    S-->>C: true
  end
```

```mermaid
stateDiagram-v2
  [*] --> Local: a run records it (L1)
  Local --> Shared: a pass promotes it, the id stays
  Shared --> Listed_with_its_chats: L1 is swept, the evidence still names them
  Local --> Gone: forget
  Shared --> Gone: forget
  Listed_with_its_chats --> Gone: forget
  Gone --> Local: a run records it again
  Gone --> Shared: never, the tombstone drops the evidence
```

- **One problem is one entry.** The id is the `PromotionId` of its root cause, so an L1 problem that became a lesson is
  not listed twice.
- **The scope is the reader's.** Every store is opened through `Scope::of(reader, place)`, the scope the runs of that place
  write. A request can't name another.
- **Where a lesson came from** is in its evidence: `EvidenceSource`, at most 16 a record, the newest first. The lesson keeps
  opaque labels only. The pass over one holder's memory writes them; the pass over many callers' never does. Neither an
  agent nor a reviewer is shown them. A record from before they were kept names none.
- **L1 goes last**, so a forget that failed half way is still listed and can be repeated. A pass that is judging the
  problem at that moment can still record the lesson once: forget again, and the tombstone holds.
- `forget_all` also takes evidence that never became a lesson, which no list shows and the count leaves out.
- **In a project** each attempt says whose run made it and which agent's. A member may forget an entry that only their own
  attempts made, in chats this L1 holds: evidence of any other chat makes it more than theirs.
- **What it can't see**: a retired lesson, and an agent that nobody names. L2 can't be asked which agents a person has a
  memory with, so `StoreCatalog::agent` names the server's own, and `places` takes more.

| Builder | Default | What it gives |
|---|---|---|
| `l1` | none | the L1 of this process |
| `l2` | none | the lessons and the evidence, always together |
| `members` | `NoProjects` | who is in which project. With the default every project is a place that does not exist. `StatedMembers` takes the project the reader's own statement names (`Reader::member_of`), for a host that is told with every call |
| `agent` | none | an agent `places` always looks at |
| `open_as` | the id as it is | how a stored conversation id becomes the one a person opens; `None` counts it and names nothing |
