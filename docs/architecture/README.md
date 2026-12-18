# Architecture

How adam-rs is built, in the sections of the [arc42](https://arc42.org/) template: one file per section. 

| Section | Page | Holds |
|---|---|---|
| 1 | [Introduction and goals](01-introduction-and-goals.md) | what adam-rs is, the mental model |
| 3 | [Context and scope](03-context-and-scope.md) | who calls adam-rs, what it calls |
| 5 | [Building block view](05-building-block-view.md) | the crate map, one page per crate group |
| 6 | [Runtime view](06-runtime-view.md) | a task's path, the run lifecycle, signals |
| 7 | [Deployment view](07-deployment-view.md) | where a run's files and processes live |
| 8 | [Cross-cutting concepts](08-crosscutting-concepts.md) | ports, synchronization, errors, hooks, governance, configuration |
| 9 | [Architecture decisions](09-architecture-decisions.md) | the ADRs, by topic |
| 12 | [Glossary](12-glossary.md) | each term in one line |

## What was checked

Sections 5 (pages 5, 5a, 5b, 5c) and the new parts of section 8 were checked against the code on 2026-12-09, at commit `913c0e73`. The rest moved from [the former `docs/architecture.md`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md) on 2026-12-03 without a new check. Third-party claims are *verified* or *unverified*.

Parts of that former page did not move: the model's profile, the tokens of each model call, Swagger UI and the REST binding, push notification delivery, the worker loop, compaction, signed turns, the access tier, the run store, child runs and the promotion pass. Read them at the link above.
