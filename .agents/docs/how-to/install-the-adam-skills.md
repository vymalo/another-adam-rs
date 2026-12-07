# Skills: what this repository provides and how they are kept

For people: [Agent skills](../../../docs/how-to/install-the-adam-skills.md). For agents, this page. The table of which skill to use when is [below](#which-skill-when); the first-party skills
themselves are in `.agents/skills/adam-*`.

## Skills this repo provides

Other repositories install the six public ones (`adam-agent-folder`, `adam-embed`, `adam-store-adapter`,
`adam-a2a-extensions`, `adam-coder-deploy`, `adam-upgrade`) with the CLI:

```sh
npx skills add vymalo/another-adam-rs --list
npx skills add vymalo/another-adam-rs --skill adam-agent-folder --skill adam-upgrade -a claude-code -y
npx skills update -p -y                   # later, in the consumer
```

The consumer's `skills-lock.json` pins them and each skill says to read adam-rs files at the pinned revision.
`update-vendored-skills` is `metadata.internal: true` and not listed. The CLI hides internal skills and those in
this repository's own `skills-lock.json` (*verified 2026-10-03* in `skills@1.7.0`, `dist/cli.mjs`
`discoverSkills`). Never list a first-party skill there.

## Which skill when

Skills live in `.agents/skills/`. **Precedence:** the *Rules* of [`CLAUDE.md`](../../../CLAUDE.md) → first-party skills (`adam-*`) → `aa-*` skills → vendored skills. Start with `using-agent-skills` if unsure.

| When you are… | Use |
|---|---|
| Starting any change; the gates, risk tiers and change records | **`aa-ssdlc`** (it routes to the other `aa-*` skills) |
| Writing or changing an agent that is only a folder | **`adam-agent-folder`** |
| Hosting adam agents in a Rust program, adding a `#[tool]` | **`adam-embed`** |
| Implementing or changing a `Store` or `Notifier` | **`adam-store-adapter`** |
| Touching A2A extensions (the card, activation) | **`adam-a2a-extensions`** |
| Changing the image or the chart, releasing | **`adam-coder-deploy`** |
| Moving a consumer between adam-rs revisions | **`adam-upgrade`** |
| Updating the vendored skills | **`update-vendored-skills`** (internal) |
| A decision, a vague request, a claim to check | `documentation-and-adrs` (format: Rule 7), `idea-refine`, `spec-driven-development`, `planning-and-task-breakdown`, `source-driven-development` |
| Designing a trait, port or public API | `api-and-interface-design`, `m04-zero-cost`, `m05-type-driven` |
| Implementing; something broke | `incremental-implementation`, `test-driven-development`; `debugging-and-error-recovery` |
| Rust | `rust-router` (dispatches to `m01`…`m15`), `rust-skills`, `coding-guidelines`; `m06-error-handling`, `m07-concurrency`, `m11-ecosystem` |
| HTTP, A2A, MCP; containers; CI; logs | `domain-web`, `security-and-hardening`; `domain-cloud-native`, `docker-*`; `ci-cd-and-automation`; `observability-and-instrumentation` |
| Before a pull request; editing `CLAUDE.md` | `code-review-and-quality`, `code-simplification`, `git-workflow-and-versioning`; `context-engineering` |

Off-domain here: `domain-cli`, `domain-embedded`, `domain-fintech`, `domain-iot`, `domain-ml`. Not for direct
use: the `core-*` helpers, `meta-cognition-parallel`, `rust-skill-creator`, `rust-daily`, `m14-mental-model`.

## Writing a first-party skill

* Write it for a reader outside this repository: no relative links, adam-rs paths as code spans plus an absolute
  GitHub URL.
* A skill may cite a page of `docs/` (for people) or of `.agents/docs/` (for agents); cite the one whose reader the
  skill is sending there.
* When a doc moves, update every skill that cites it. docs-check fails on a cited path that does not exist.
  It also checks the frontmatter and the mirrors ([the checks](write-these-docs.md#the-checks)).

## Vendored skills

The vendored ones (`addyosmani/agent-skills`, `actionbook/rust-skills`, `leonardomso/rust-skills`, `docker/skills`)
are pinned in `skills-lock.json`: update them with the skills CLI through `update-vendored-skills`, never by hand
(licences: [`third-party-notices.md`](../../../third-party-notices.md)).
