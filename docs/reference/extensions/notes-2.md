# Extensions: what to read from it, continued

- **A conditional row is listed exactly when it is served.** The process adds the entry when its configuration makes it true
  (a locale, a profiled model, a subagent, a signed model call). A card that already lists the URI keeps its own entry.
- **Both agents list `access-tier/v1`** (`MAX_ACCESS_TIER`, default `auto`). The coder classifies tools one by one. A folder agent classifies by name. File tools that write need `edits`, a server's tool is `plan` only when its name starts with a reading word, and anything unknown needs `auto`. With the default cap, a message naming no tier changes nothing.
- **No contract page on the system's site yet:** `build/v1`, `prompt-statement/v1`, `agent-mode/v1`. Their contracts are
  adam's ADRs. The system says it reads `build/v1` and does not yet send `prompt-statement/v1` (its words on 2026-11-26,
  *unverified* here). The modes page and the composer's switch are ANR-979.
- **A model pick can ask a question.** Picking another model mid-run, or a changed gateway or wire, makes the run state the
  switch cost as a step. By default (`MODEL_SWITCH_CONFIRM=on`, [environment](../environment.md)) it waits in
  `input-required` for a yes (ADR 0097). It adds no extension.
- **Reasoning has no page** on either side: ADR 0063 is its contract, and `model-pick-v1` says how a client uses it.
- **A2UI v1.0** is the A2UI project's specification, not an adam contract (*unverified* here). What adam lists and reads:
  ADR 0056.
