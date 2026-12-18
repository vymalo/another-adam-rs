# What a read returns

**Every read that returns a record answers the same document** (ADR 0055, the contract release). `load_run`, `load_head`,
`claim_due`, `open_run_for_conversation` and `list_runs` serve the v5 **head** when the store has a current one
(`head_version == version`). And the whole `state` otherwise: a v4 run, or a head a **v4** commit did not rebuild.

- `state` is the tombstone (`null`) for a run whose head is current, so the head is the run. A tombstoned run (`state =
  null`) serves its head, the only readable document.
- A store that keeps no bodies (`keeps_bodies() == false`, the default) is not written the contract: the runtime keeps the
  whole v4 `state` and reads answer that.

`run_header` answers a run **without its state**: id, agent, conversation, parent, status, wake time, version, timestamps
and lease. That is all a cancel watch or a parent check needs. The trait defaults it to `lease_until` + `load_run`; both
adapters override it with one projected read that never touches the state. The conformance case
`run_header_matches_the_record` proves an implementation agrees with the two reads.
