# Architecture

How adam-rs is built, in the sections of the [arc42](https://arc42.org/) template: one file per section. A section with
nothing true to say yet has no file.

| Section | File | What it holds |
|---|---|---|
| 1 | [Introduction and goals](01-introduction-and-goals.md) | what adam-rs is, and the mental model |
| 3 | [Context and scope](03-context-and-scope.md) | who calls adam-rs, what it calls, and what crosses each boundary |
| 5 | [Building block view](05-building-block-view.md) | the crate map. Pages: [the core](05a-core.md), [adapters](05b-adapters.md), [governance and support](05c-governance-and-support.md), [processes, roles and profiles](05d-processes-and-profiles.md) |
| 6 | [Runtime view](06-runtime-view.md) | the path of a task, the run lifecycle, signals and events between processes |
| 7 | [Deployment view](07-deployment-view.md) | where a run's files and processes live |
| 8 | [Cross-cutting concepts](08-crosscutting-concepts.md) | ports and implementations, synchronization, errors, plugins and hooks. Pages: [resource governance](08a-resource-governance.md), [configuration, secrets and telemetry](08b-configuration-secrets-and-telemetry.md) |
| 9 | [Architecture decisions](09-architecture-decisions.md) | the ADRs, by number and title |
| 12 | [Glossary](12-glossary.md) | each term in one line |

## When each section was checked

Sections 1, 6, 7 and 8 hold the text of the former [`docs/architecture.md`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md), moved on 2026-12-03 without a change.
That page said: Everything here describes the code as built; third-party claims are marked *verified* or
*unverified*. What was checked, when and against which commit is on the architecture's page for agents, now in the
maintainers' context repository. The move did not check them again. Section 3 was written on 2026-12-03 from the pages it links.
The glossary was last changed before the move.

Pages 5, 5a, 5b and 5c were checked against the code on 2026-12-09, at commit `913c0e73`. So were the new parts of section 8 (synchronization, plugins and hooks, configuration, secrets and telemetry). Page 5d and [resource governance](08a-resource-governance.md) moved from the old pages without a new check. Every crate of the workspace is named on the pages of section 5, except the test kits, which a note on [the crate map](05-building-block-view.md#the-crate-map) lists.

## The sections that left

These sections of the former page did not fit pages of 2,400 words. Read them in
[the last full version of the page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md):

- [The model's profile](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-models-profile), [the tokens of each model call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-tokens-of-each-model-call),
  [Swagger UI and the REST binding](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#swagger-ui-and-the-rest-binding) and
  [push notification delivery](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#push-notification-delivery)
- [The worker: claim, step, journal, commit](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-worker-claim-step-journal-commit),
  [compaction](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#compaction-a-long-history-is-summarised-once),
  [signed turns](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#signed-turns-each-assistant-and-tool-turn-is-signed-when-it-is-committed) and
  [the access tier](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-access-tier-which-tools-a-step-may-use)
- [Data: the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#data-the-run-store), [child runs](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#child-runs) and
  [the promotion pass](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-promotion-pass)
