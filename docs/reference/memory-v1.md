# `memory/v1`: places, list and forget

**Draft.** An agent serves it with `A2A_MEMORY=true`, off by default: [how, and what it refuses](extensions/memory.md). The types and the
port are in [`adam-memory`](https://github.com/vymalo/another-adam-rs/blob/main/crates/adam-memory/README.md); build a client against
`InProcessCatalog`.

A person sees and deletes what agents learned. The agent takes the person from the statement it verified. A request that names a
person is refused.

| `op` | Takes | Data part of the answer |
|---|---|---|
| `places` | `agents`: ids to look at besides those the agent knows of itself, up to 100 | `{"places": [{"place": {..}, "name": "..", "count": 3}]}` |
| `list` | `place`; `tier`, `search`, `conversation`, `cursor`, `limit` | `{"entries": [..], "devices": [{"device": "..", "seenAt": ".."}], "next": "<cursor>"}` |
| `forget` | `place`, `id` | `{"forgotten": true}`, or `false` when there was none |
| `forgetAll` | `place` | `{"forgotten": 3}`: how many went |

| `place` | Whose memory |
|---|---|
| `{"kind": "person"}` | the caller's own, for all their agents |
| `{"kind": "project", "id": ".."}` | [the project's](memory-v1/projects.md); every member reads it |
| `{"kind": "agent", "id": ".."}` | what one agent learned with the caller, and with nobody else |

An entry never moves to another place. Its fields, limits and rules: [entries and rules](memory-v1/entries.md). How a project's
memory is kept apart: [projects](memory-v1/projects.md).
