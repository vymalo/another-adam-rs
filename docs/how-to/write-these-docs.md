# Writing docs

For agents: [writing-docs.md](../../.agents/docs/how-to/write-these-docs.md), with the table of which page a change updates.

`docs/` is for people and `.agents/docs/` is for agents (ADR 0079). People pages give the answer first; evidence and procedures live on the agent page at the same path.

## The rules

* **At most 400 tokens a page** (characters / 4, the whole file). Split a long page into a short index and parts in a
  folder of its name. Cut repetition and history, not commands, values, limits or reasons.
* **One mode per page.** A tutorial (`tutorials/`), how-to (`how-to/`), reference (`reference/`) or explanation
  (`explanation/`). Text of another mode moves, and a link replaces it. ADRs and dated reviews are explanation.
* **Plain language.** Lead with the answer, use the active voice, keep a sentence to 25 words. Check:
  `node .agents/skills/aa-plain-language/scripts/prose-check.mjs --strict <page>`.
* **Diagrams over prose.** A process gets a small hand-written SVG beside the page (under 20 KB, dark and light). No
  Mermaid. Every box and arrow must exist in the code.
* **Link, never copy**, not even a crate README.
* **Mark facts** about a third party, or about what was tried, *verified* (date, source) or *unverified*.
* **Same pull request:** a behaviour change updates its page ([which](../../.agents/docs/how-to/write-these-docs.md#which-page-a-change-updates)).
* **A pair links both ways:** `docs/<p>.md` and `.agents/docs/<p>.md`. The page for people wins.

More: [check and preview](write-these-docs/check-and-preview.md).
