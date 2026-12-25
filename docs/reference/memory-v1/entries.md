# `memory/v1`: entries and rules

**Draft**, as [the page above it](../memory-v1.md) says.

| Field | Meaning |
|---|---|
| `id` | opaque, unique in its place |
| `tier` | `local`: one agent learned it. `shared`: it held in several places and a reviewer approved it |
| `rootCause`, `remedy`, `rationale` | the lesson; `rationale` is left out when empty |
| `sources` | the conversations the caller may open: `conversation`, `agent`, `at` |
| `conversations` | how many it came from, the others included |
| `device` | the id of the device that holds it, when only one does; never a name, the caller looks that up |
| `created`, `updated` | times |
| `canForget` | whether this caller may delete it |

Rules:

- The last changed entry comes first. A page holds 50 entries, or `limit` up to 100. `search` ignores case; `conversation`
  keeps what came from that one.
- An id, a search, a conversation or a cursor over 128 bytes is refused.
- A project the caller is not in answers like one that does not exist.
- A project's owner and managers delete any entry. A member deletes a `local` one that came from a run they started.
- A forget removes the lesson, its evidence and the entries it came from. A second one answers `false`.

`catalog_conformance!` in `adam-memory-testkit` checks these rules on any `MemoryCatalog`, except the last one's evidence: the
in-process catalog keeps none.
