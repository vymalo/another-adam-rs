# 0100. Docs follow Diátaxis, plain language and a context budget

Status: **Proposed** (2026-11-29). A person accepts or rejects it. The change that proposes it applies it, so the
change is reverted if the ADR is rejected.

## Context

[ADR 0079](0079-docs-for-people-and-docs-for-agents-live-apart.md) split the docs by reader: `docs/` for people,
`.agents/docs/` for agents. It did not say how a page inside either tree is shaped. Three problems remain:

- **Modes are mixed.** `docs/guides/` held a tutorial beside twelve how-to guides, and the other tutorial sat at the root of `docs/`. `releases.md` mixed the
  names of the artifacts (reference), the reasons and diagrams of the pipeline (explanation) and the steps to pin and
  check one (how-to). `concepts.md` carried a glossary. The seven sections of the site already follow the modes, but
  the folders did not.
- **The prose is dense.** Before this change `prose-check` finds 7,625 sentences over 25 words or banned words in the
  240 pages that people and agents read. Most sit in the large reference pages and crate READMEs.
- **The agent guide is long.** `CLAUDE.md` loads on every turn and held 1,342 words. It had a layout table, a skills
  table, the commands of eight tools and the status of the roadmap. The `aa-context-budget` skill sets 400 words. A 2026
  study (*verified 2026-11-29*, arXiv 2602.11988) found that long generated context files lower task success.

The AA-SSDLC skills `aa-diataxis`, `aa-plain-language`, `aa-context-budget`, `aa-arc42`, `aa-c4` and `aa-madr`
describe the target. This repository's rules win where `CLAUDE.md` says so: ADRs keep this format, and architecture
stays in `docs/architecture.md` rather than an arc42 folder.

## Decision

1. **Every page has one Diátaxis mode**, and its folder says which: `docs/tutorials/`, `docs/how-to/`,
   `docs/reference/`, `docs/explanation/`. ADRs (`docs/decisions/`) and dated reviews (`docs/reviews/`) are explanation
   and stay where they are. The generated API pages stay in `docs/api/`.
2. **Agent pages mirror the people pages** at the same relative path under `.agents/docs/` (ADR 0079), so
   `docs/how-to/releases.md` pairs with `.agents/docs/how-to/releases.md`. An agent page that holds only evidence keeps
   the path of the page it backs.
3. **Prose follows `aa-plain-language`.** A page that is created, moved, split or edited for its content passes
   `prose-check --strict`. Pages nobody touches keep their findings until someone does; a strict check over all pages is
   not added yet.
4. **`CLAUDE.md` stays within the `aa-context-budget` limit** of 400 words, and CI checks it. The layout, the skills
   table and the procedures moved to [Repository layout](../reference/repository-layout.md) and
   [Skills](../../.agents/docs/how-to/install-the-adam-skills.md).
5. **Diagrams:** a process gets a sequence and state pair (already the rule), and structure uses the C4 levels. This
   change draws no new diagram.

What this change moved, split or created:

| From | To | Mode |
|---|---|---|
| `docs/tutorials/getting-started.md`, `docs/tutorials/try-the-agents.md` | `docs/tutorials/` | tutorial |
| the other twelve `docs/guides/` pages, `docs/how-to/contribute.md`, `docs/how-to/install-the-adam-skills.md`, `docs/how-to/write-these-docs.md` | `docs/how-to/` (`install-the-adam-skills.md`, `write-these-docs.md`, `contribute.md`) | how-to |
| `docs/explanation/concepts.md` | `docs/explanation/concepts.md`, with its glossary in `docs/reference/glossary.md` | explanation, reference |
| `docs/reference/roadmap.md` | `docs/reference/roadmap.md` | reference |
| `docs/how-to/releases.md` | `docs/how-to/releases.md` (pin and check), `docs/explanation/how-a-release-happens.md`, `docs/reference/release-artifacts.md` | how-to, explanation, reference |
| the layout table of `CLAUDE.md` | `docs/reference/repository-layout.md` | reference |

## Options considered

* **Keep the layout and only trim `CLAUDE.md`.** This is the cheapest option. It leaves tutorials in `guides/` and the
  mixed pages as they are, and the other thirteen repositories would not learn what a full pass costs.
* **Rename `guides/` to `how-to/` and move the pages that are not how-to guides (chosen).** One folder rename, a few
  moves and two splits, every link rewritten by a script. The published URLs of 19 pages change.
* **Split `docs/architecture.md` into the twelve arc42 sections.** Rejected for now. The page is 15,000 words, and 49
  files link to its anchors. Three of the twelve sections (constraints, quality requirements, risks) have no text of
  their own to hold. `aa-arc42` says to leave such a section out rather than fill it with a placeholder. A later
  change can split the page by mode instead. The mental model, the path of a task and the lifecycle are explanation. The
  crate map, the ports and the run-store schema are reference.

## Consequences

* **Good.** A reader finds a page by what they need. A new page has an obvious home. `CLAUDE.md` is a quarter of its
  size, so every agent turn reads less.
* **Bad.** The paths of 19 pages changed, and a link to an old path breaks. That covers the site's URLs, an installed
  copy of an `adam-*` skill that cites a moved page, and any outside link. The skills in this repository are updated, and
  installed copies get the new paths on `npx skills update`. This amends the consequence of ADR 0079 that page paths do
  not change (a dated note there says so).
* **Still mixed.** `docs/architecture.md`, the large reference pages (`agent-files.md`, `a2a-server.md`,
  `coder-agent.md`, `child-runs.md`, `parity.md`), `deploy-the-coder.md`, `embed-in-an-app.md`, `testing.md` and the
  crate READMEs mix modes, or still hold the long sentences. They are split one at a time, with the same method.
* **No page deleted a fact.** Each split moved text; the agent pages keep the evidence.

## Confirmation

* `node tools/docs-check/check-docs.mjs` fails on a broken link or anchor and on a pair that does not link both ways.
  Since this change it also fails on a `CLAUDE.md` over the context budget (it runs `aa-context-budget --strict`).
* `node .agents/skills/aa-plain-language/scripts/prose-check.mjs --strict` over the pages of the change exits 0.
* `npm --prefix docs run build` and `npm --prefix docs run check-links` build the site and check its links.
