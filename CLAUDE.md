# Agent guide: another-adam-rs

`AGENTS.md` links here; edit `CLAUDE.md` only. [Agent docs](.agents/docs/README.md).
Load the `aa-ssdlc` skill first. ADRs: our format (Rule 7). arc42: `docs/architecture/`. Docs: a Diátaxis folder per mode (ADR 0100).

## Rules

1. Each crate has a `README.md`, updated with API, variable and test changes.
2. Ports follow the `aa-hexagonal` skill: a trait with a testkit, no driver type in a signature. New required method: say so in the PR.
3. Closed enums (`Role`, `Placement`, `ClaimScope`) stay closed: a new variant must fail to compile.
4. Fail closed: no A2A bearer token, no server. The deployment allows MCP server kinds, not the agent's files. No secrets in files or logs.
5. A notification is never the truth: the store decides.
6. Errors carry a class (`adam_error::Classify`): decide from the class, never the variant.
7. ADRs are private, headed `# NNNN. Title`, then `Status: **Accepted** (date)`. Change one with a dated *Amended* note.
8. Mark facts about third parties *verified* (date, source) or *unverified*.
9. A behaviour change updates its page in the same PR ([which](.agents/docs/how-to/write-these-docs.md)).
10. Another repository reads `deploy/coder`: say so in the PR when its render changes. Never edit `image.tag`.
11. Only `tokio::sync` (ADR 0101): no `std::sync` lock, `parking_lot`, `once_cell::sync`, `lazy_static`; use `adam_cell`.

Checks, commits, hooks: [commands](.agents/docs/reference/commands.md). Skills: `.agents/skills/` (never edit
vendored ones), [which when](.agents/docs/how-to/install-the-adam-skills.md#which-skill-when).
