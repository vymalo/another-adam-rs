# Groups the host defines (2)

`AttachedGroup` is the wrapper (public, with `ATTACHED_GROUP`, `ATTACHED_LOADER`, `ATTACHED_PAGE` and `ATTACHED_MAX_PAGE`). Its
loader is **searchable**: `{query?, offset?, limit?, list_only?}` finds the tools whose name and description hold the most words
of `query` (none: every tool, by name), pages them (10 by default, at most 25), and either lists the page (`list_only: true`) or
loads it. A load records the tools' **names** in the run's loaded set, never the query, and they are offered from the next call;
its schema and description are constant bytes, so the tools array does not move with what a thread attached. A call to a tool
the run did not load is refused with what to do. A tool the run loaded is kept loaded on a turn its source cannot list it (an
expired grant): it is not offered that turn, and it is not journaled as removed. An agent's own tool of the same name is never
a member. A lean agent that already has a tool named `load__group__mine` (an `mcp.json` server called `mine` with a `when`) is
refused at `model` with `Error::ReservedLoaderName`. Tests: `src/attached.rs` and `tests/attached.rs`.
