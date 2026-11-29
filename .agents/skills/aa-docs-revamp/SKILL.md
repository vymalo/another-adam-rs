---
name: aa-docs-revamp
description: The procedure to revamp the documentation of an existing repository - inventory every page, map each to a Diátaxis mode and a target, record the decision, move and split pages without losing or adding a fact, fix links, trim the agent guide, apply plain language to touched paragraphs, and add CI guardrails. Load when you are asked to restructure, clean up or reorganise a repository's docs, or to bring a repository's docs in line with the aa-* skills.
license: Apache-2.0
---

# Revamp a repository's docs

A revamp moves text to where its reader looks for it. It changes structure and wording, never
the facts. Load the other aa-* skills as each step names them; this page does not repeat them.

## The steps

1. **Change record first** (`aa-change-record`). Set the KPIs (`aa-kpis`):
   - `context-budget --strict` exits 0 on the agent guide;
   - `prose-check` finds 0 problems in the paragraphs you touched;
   - the repository's own docs check exits 0;
   - no fact is lost, and the docs site still builds.

   Record the before numbers: words in the agent guide, pages, findings.
2. **Inventory** every page that readers or agents load. Make one table, one row per page.
3. **Target map.** Decide for each page: keep, move, split or merge.
4. **Decision.** Write a `proposed` ADR in the repository's own format (`aa-madr`).
5. **Restructure.** Move with `git mv`, then split.
6. **Agent guide.** Bring it within budget (`aa-context-budget`).
7. **Plain language** on the paragraphs you touched (`aa-plain-language`).
8. **Diagrams**, where a touched page describes a process or a structure (`aa-c4`).
9. **Guardrails** (`aa-guardrails`). Add the checks to the repository's docs script.
10. **The repository's own checks.** Run them all, and report each exit code.
11. **Commits.** Small Conventional Commits, one move or split each, so a reviewer sees that
    text moved.
12. **The pull request body is the change record**, with the numbers after.

## 2. The inventory

Include every Markdown page a reader or an agent opens: root `*.md`, `docs/**`,
`.agents/docs/**`, and the READMEs of crates, services, deploy and dev folders.

Exclude vendored skills, generated files, `CHANGELOG`, test fixtures and licence texts.

| Path | Words | Audience | Mode, or "mixed" | Stale? |
|---|---|---|---|---|
| `docs/setup.md` | 900 | People | Mixed: how-to, reference | Names a removed flag |

Audience is people or agents. Count words with `wc -w`. Mark a page stale when a claim in it
disagrees with the code. Do not fix the claim in this pass: list it.

## 3. The target map

Decide from the content of each page, never from its file name (`aa-diataxis`).

| Verdict | When | Result |
|---|---|---|
| Keep | One mode, in the right place | Stays, links checked |
| Move | One mode, wrong place | `git mv` to the mode's folder |
| Split | Two or more modes | One page per mode, linked both ways |
| Merge | Two pages hold one topic in one mode | One page; the old path is a redirect or removed |

Architecture pages follow `aa-arc42`. A section that is mostly one mode keeps its place, and
its foreign part moves out. Pages written for agents follow `aa-context-budget`.

List each mode that has no page as "none yet". Do not invent a tutorial to fill it.

## 5. Restructure

1. Move first, edit second. A move commit changes no text, so `git log --follow` works.
2. When you split, every fact lands on exactly one page. Check with a side-by-side diff.
3. **Add no claim the source does not state.** A new table or sentence cites its file and
   line, or it is left out.
4. Fix links in the whole repository: docs, READMEs, code comments, CI files, issue
   templates, the site navigation.
5. **Search other repositories** for the old path before you move a cited page
   (`aa-diataxis`). Keep or redirect a path that others cite.
6. Update the docs site navigation and its sidebar in the same commit as the move.

## 6 to 8. Trim, write, draw

- The agent guide keeps minimal requirements and pointers. Status, evidence and layout tables
  move to pages, and every moved fact must land on one.
- Run `prose-check.mjs --strict --diff <base>` on the files you touched. Fix findings in
  touched paragraphs only.
- Draw a sequence and a state diagram for a process. Draw a C4 diagram for a structure.
  Do it only on a page you touch that describes one.

## 9. Guardrails

Put these in the repository's docs script, which CI calls, never only in a workflow file:

```sh
node <skills>/aa-context-budget/scripts/context-budget.mjs --strict
node <skills>/aa-plain-language/scripts/prose-check.mjs --strict --diff origin/main <changed .md files>
```

Do not run `prose-check --strict` over every page: that fails on pages nobody touched. If
the repository cites ids of its own (`PEP-8`), exempt them with `--allow-prefix`.

## Defer a page when the cost is out of proportion

A page may cost more to fix than it returns. One example is a 3,000-word mixed page that five
other repositories cite. Another is a page whose facts nobody can verify. Defer it. Say so in the decision, with
its path, its size and the reason, so the next pass can pick it up. A deferred page is a
recorded decision, not a failure.

## 12. The report

State, before and after: words in the agent guide, pages by mode, findings on touched
paragraphs, exit codes of every check. List the deferred pages and why, the paths that
other repositories cite, and the stale claims you found but did not fix.

## Mistakes seen in a first revamp

- A strict-on-edit rule made big pages untouchable. Use `--diff`.
- Architecture section 2 held a checklist. Move it to a how-to.
- A presenter's script had no mode. It is a how-to guide.
- An agent invented a table and a claim while it moved text. Cite or cut.
- A moved page was linked from another repository. Search before you move.
