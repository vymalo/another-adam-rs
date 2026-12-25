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

A place in the answer of `places`, and a device in the answer of `list`:

| Field | Meaning |
|---|---|
| `place` | what `list` takes |
| `name` | what the place is called; left out when the agent knows the id alone, and the caller looks it up |
| `count` | how many entries `list` holds with no filter, over all pages |
| `devices` | the caller's own devices that keep a copy of the place: the id, and when it was last heard from. Empty when the agent hears from none |

Rules:

- `places` leaves out a place that holds nothing. It names the caller's own first, then projects, then agents.

- The last changed entry comes first. A page holds 50 entries, or `limit` up to 100. `search` ignores case; `conversation`
  keeps what came from that one.
- An id, a search, a conversation or a cursor over 128 bytes is refused.
- A project the caller is not in answers like one that does not exist.
- A project's owner and managers delete any entry. A member deletes a `local` one that came from a run they started.
- A forget removes the lesson, its evidence and the entries it came from. A second one answers `false`.
- `forgetAll` does the same to every entry of one place that the caller may delete. In a project a member's call leaves the
  rest, and `forgotten` does not count it.

- A lesson and the problem an agent learned it from are one entry, with one `id` before and after the promotion.
- `list` holds what an agent would recall. A retired lesson is not listed.

`catalog_conformance!` in `adam-memory-testkit` checks these rules on any `MemoryCatalog`, and `store_catalog_conformance!`
checks the forget on the real stores.
