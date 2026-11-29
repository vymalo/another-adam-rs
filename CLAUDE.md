# Agent guide: another-adam-rs

`AGENTS.md` is a symlink to this file. Edit `CLAUDE.md` only. People start at `README.md`; agents also read
[`.agents/docs/`](.agents/docs/README.md).

## What this is

A Rust framework for durable AI agents (`adam-rs`): a run store behind a trait, a durable loop with a journal
and leases, A2A 1.0 servers, and agents written as Markdown folders. Two agents, `adam-coder` and `adam-agent`, ship in one
image. Folders: [repository layout](docs/reference/repository-layout.md).

## How we work

This repository follows AA-SSDLC. Load the `aa-ssdlc` skill before any change. It holds the
gates, risk tiers and documentation rules. Install the skills with
`npx skills add vaam-apps/aa-ssdlc`, pinned in `skills-lock.json`.

Rules of this repository that override the skills:

- ADRs use this repository's own format, not MADR's front matter and status values (Rule 7).
- Architecture stays in the single `docs/architecture.md`, not an arc42 folder.
- Docs sit in one folder per Diátaxis mode (ADR 0100).

## Rules

1. Every crate has a `README.md`; update it with any change to the crate's API, variables or tests.
2. Infrastructure is a trait with a testkit. No driver type in a trait signature. A new required method: say so in the PR.
3. Closed enums (`Role`, `Placement`, `ClaimScope`) stay closed: a new variant must fail to compile.
4. Fail closed: no A2A bearer token, no server. The deployment allows an MCP server kind, not the agent's files.
   No secrets in files or logs.
5. A notification is never the truth: the store decides.
6. Errors carry a class (`adam_error::Classify`): callers decide from the class, never from the variant.
7. Decisions are ADRs: `docs/decisions/NNNN-kebab-title.md`, headed `# NNNN. Title`, then `Status: **Accepted** (date)`,
   plus an index row. Change a past one with a dated *Amended* note.
8. Mark facts about third parties *verified* (date and source) or *unverified*.
9. A change that alters behaviour updates its page in the same PR ([which page](.agents/docs/how-to/write-these-docs.md)).
10. Another repository reads `deploy/coder`: say so in the PR when its render changes. Never edit
    `image.tag` in its `values.yaml`.
11. Only `tokio::sync` ([ADR 0101](docs/decisions/0101-only-tokio-sync-no-std-locks.md)): no `std::sync` lock,
    `parking_lot`, `once_cell::sync` or `lazy_static`; use `adam_cell`.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked   # features: see the commands page
node tools/docs-check/check-docs.mjs     # after `npm --prefix tools/docs-check ci`
git config core.hooksPath .githooks      # once per clone
```

All commands and the commit rules (Conventional Commits): [commands](.agents/docs/reference/commands.md).

## Skills

Skills live in `.agents/skills/`; never edit vendored ones by hand. Which skill when:
[skills](.agents/docs/how-to/install-the-adam-skills.md#which-skill-when).
