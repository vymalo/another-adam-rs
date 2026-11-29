# 0100. Docs follow Diátaxis, plain language and a context budget

Status: **Accepted** (2026-11-29), by the repository owner, `stephane-segning`.

**Decision:** every page has one Diátaxis mode and sits in that mode's folder. Edited prose
passes `prose-check`, and `CLAUDE.md` stays within 400 words.

1. **One mode per page**, by folder: `docs/tutorials/`, `how-to/`, `reference/`, `explanation/`.
   ADRs (`docs/decisions/`) and dated reviews (`docs/reviews/`) are explanation and stay. The
   generated API pages stay in `docs/api/`.
2. **Agent pages mirror people pages** at the same relative path under `.agents/docs/`
   ([ADR 0079](0079-docs-for-people-and-docs-for-agents-live-apart.md)). An agent page that holds
   only evidence keeps the path of the page it backs.
3. **Prose follows `aa-plain-language`.** A page created, moved, split or edited for content passes
   `prose-check --strict`. Untouched pages keep their findings. No strict check over all pages yet.
4. **`CLAUDE.md` stays within 400 words** (`aa-context-budget`), checked in CI. The layout moved to
   [Repository layout](../reference/repository-layout.md), the skills to
   [Skills](../../.agents/docs/how-to/install-the-adam-skills.md).
5. **Diagrams:** a process gets a sequence and state pair, structure uses the C4 levels.

The move: `guides/` became `how-to/`, the tutorials, glossary and roadmap went to their modes,
and `releases.md` split into how-to, explanation and reference. Nothing deleted a fact.

## Considered Options

| Option | Good | Bad |
|---|---|---|
| Keep the layout, trim `CLAUDE.md` | Cheapest | Mixed pages stay; no lesson for the other repositories |
| **Rename `guides/`, move and split pages** | One rename, few moves, links rewritten by script | URLs of 19 pages change |
| Split `docs/architecture.md` into arc42 files | Standard shape | Rejected for now: 15,000 words, 49 files link its anchors, three sections would be empty |

A later change can split the architecture page by mode: explanation (mental model, task path,
lifecycle) and reference (crate map, ports, run-store schema).

## Consequences

* `CLAUDE.md` is a quarter of its size; a page has an obvious home.
* Old paths break: site URLs, installed `adam-*` skill copies (fixed by `npx skills update`), outside
  links. This amends ADR 0079's consequence that page paths do not change.
* Still mixed, split one at a time: `architecture.md`, the large reference pages, `deploy-the-coder.md`,
  `embed-in-an-app.md`, `testing.md`, the crate READMEs.

## Confirmation

`node tools/docs-check/check-docs.mjs` (links, anchors, pairs, context budget) and
`prose-check --strict` over the pages of a change.
