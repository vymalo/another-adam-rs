# adam-memory

The two memories of adam-rs. **L1** is the self-improvement memory next to the agent: the problems
it met, the attempts it made, and what it observed; its only adapter is a folder of plain files the
deployment gives the agent. **L2** is `Memory`: the lessons that held across L1 scopes, shared across
sessions and reached over the network, keyed within the adapter's configured scope by audience.

[ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
decisions 2 to 5 and 10; slices M1 and M2a (the L2 port and its kit; the L2 adapters are M2b). The `Evidence`
port is slice S2, and the pure promotion rule slice S3, and the `Reviewer` port slice S4, of [ADR 0093](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md).

## Bounds

`Limits::default()` is the ADR's: 64 problems per scope, 16 attempts per problem, 1 KiB a text
field, 200 characters a root cause, and 16 anchors an attempt (the ADR bounds every list but names
no anchor count; this slice's value is 16).

A write that would break a bound is **refused**, not evicted, so the caller sees it. A sweep removes
the attempts recorded before its cutoff and the problems it leaves empty, which frees the room
again. Recall serves the freshest problem first.

`LessonLimits::default()` gives L2 128 lessons an audience, 1 KiB a text field, 200 characters a
root cause, and 16 anchors and 16 sources an entry. The lesson and field bounds are the ADR's; the
anchor and source counts are not — the ADR bounds every list but names no count, so this slice's
value is 16 each. The bound counts the lessons an audience **serves**; a retired lesson is kept and
does not count, so retiring frees a slot, and a write that would make the audience serve more than
the limit is refused. There is no time-based sweep at L2: a lesson's evidence turns and it is
retired, not deleted.

## Forgetting

`SiMemory::forget(scope, root_cause)` and `Memory::forget(audience, root_cause)` delete one entry
and answer whether there was one (`Ok(false)` for an entry that is not there, so a retry lands
once). They are deletions, not retirements: nothing of the entry stays in the adapter, an L2 lesson is
forgotten whatever its state, and a served lesson frees its place under the limit. Both take the
stored, scrubbed root cause, as `retire` does, and reach only the scope (L1) or the configured scope
and audience (L2) they are given. A later `record` of the same root cause writes a new entry. Both
are **new required methods**: every implementer of `SiMemory` and `Memory` must add one. `Evidence::forget(audience, root_cause)` deletes the problem's records from every L1 scope and
leaves a **tombstone** for its promotion id: afterwards `gather` never returns it and a `submit` for it is
accepted and dropped, so a pass never fails over it and the problem never becomes a candidate again. It is
a new required method too. `forget_lesson(memory, evidence, audience, root_cause)` does both halves, the
tombstone first. A pass already judging the problem when the forget ran can still record the lesson once;
forgetting again deletes it and the tombstone then holds. The tombstone is permanent.

`EvidenceLimits::default()` gives 4096 records per `MemoryScope` (the ADR names no count: this slice's
value, since every L1 scope of the deployment's scope files one record per problem), the lesson text
caps (1 KiB a field, 200 characters a root cause) and 3 last outcomes. A write over a bound is refused
(`EvidenceFull`, `TooManyOutcomes`, the byte and character errors), never evicted or truncated;
replacing a stored record is allowed when the scope is full. There is no sweep yet: the promotion pass
(slice S3 and later) decides when evidence ages out.

## Scrubbing and refusal

Every text passes through the injected `Scrubber` before it is stored. A text that still holds
`REDACTION_MARKER` after the scrub is refused (`MemoryError::Redacted`), not stored: the caller
sees the refusal, and nothing is written. An **agent-scoped** text may not name a repository, a
path, a URL, a host or an e-mail address (`MemoryError::NamesAddress`); a repository-scoped one
may. The detector knows these shapes: a scheme (`://`), an address with an `@` and a dotted domain,
a host with a dotted name or `localhost` (with or without a port), an absolute or relative path,
a drive letter, a token with two or more slashes, and a token with a code extension. It is
conservative: a false positive refuses a write, which decision 12 makes the safe side.

An evidence record obeys the same text rules as a lesson, through the same helpers `prepare` uses: its
root cause and remedy are scrubbed, refused with the marker (`Redacted`) and refused when they name an
address (`NamesAddress`), whatever the audience.

An L2 lesson's own text (its root cause, remedy, rationale and anchors) may not name any of those
shapes **whatever its audience** (decision 5). The audience is a key, validated and bounded, never
scrubbed: `recall`, `retire` and `forget` look it up by the same text, so a scrub would break the lookup. The
provenance labels are scrubbed and bounded; nothing looks them up, so they may name a tool or a
model.

`adam-memory` does **not** depend on `adam-llm-agent`: `adam-llm-agent` will depend on this crate
(the `si_recall`/`si_record` tools), and a dependency back would be a cycle. The marker is a
constant here, and a test in `adam-llm-agent` asserts it equals `adam_llm_agent::REDACTED_MARKER`,
so the two cannot drift.

## Errors

`MemoryError` implements `adam_error::Classify`; a caller decides from the class, never from the
variant. A refused text, a bound, an empty field, an address, or contradictory evidence is `Invalid`; a
full scope, problem, audience or evidence scope is `Rejected`; an unknown problem, attempt or lesson is `NotFound`; a file that does not
parse is `Corrupt`; a folder another process holds (`Locked`) is `Invalid`; a storage failure is `Transient` (ADR 0081 decision 12: an unreachable memory is
a transient tool error). `MemoryError::backend` is public **for adapters**: a driver failure maps to
`Backend`, whose class is `Transient`.

## Environment

None. The deployment chooses the folder and injects the scrubber; this crate reads no environment
variable.

## Tests

`cargo test -p adam-memory` (the cases are `#[tokio::test]`s) runs the conformance suite
[`si_memory_conformance!`](../adam-memory-testkit/README.md) against `InProcessSiMemory` and against
`FolderSiMemory`, plus the folder's own cases:

* `a_restart_on_the_same_folder_reads_what_was_written`, and `a_fresh_folder_reads_nothing`;
* `the_folder_holds_plain_json_files`;
* `a_second_open_of_one_folder_is_refused_until_the_first_is_dropped` (`MemoryError::Locked`, then the open succeeds once the first memory is dropped);
* `two_scopes_share_a_folder_and_a_restart_keeps_them_apart`;
* `a_corrupt_file_is_reported_not_served`.

`cargo test -p adam-memory --test lesson` runs
[`memory_conformance!`](../adam-memory-testkit/README.md) against `InProcessMemory`, over one shared
store so two configured scopes are two scopes on one store. The same suite runs against the
PostgreSQL adapter in [`adam-store-postgres`](../adam-store-postgres/README.md) (`tests/memory.rs`,
feature `memory`).

`cargo test -p adam-memory --test evidence` runs
[`evidence_conformance!`](../adam-memory-testkit/README.md) against `InProcessEvidence`, over one shared
store, likewise.

`cargo test -p adam-memory --test promotion --test promotion_wrapped` runs
[`promotion_conformance!`](../adam-memory-testkit/README.md) against the reference rule, once directly and once
through an explicit `Rule` (how a host's wrapper is held to the cases). No database or adapter is involved.

`cargo test -p adam-memory --test reviewer` runs
[`reviewer_conformance!`](../adam-memory-testkit/README.md) against the test reviewers. The unit tests of
`reviewer.rs` prove that a rejected candidate never yields a draft, that an approved one's draft is recorded
as one active lesson (also after a retried pass), and the `ReviewError` class table.

`cargo test -p adam-memory --test pass` runs
[`promotion_pass_conformance!`](../adam-memory-testkit/README.md) against `BuiltinPass` (a scripted reviewer over
in-process L1, evidence and lessons).

The unit tests cover the class table, the promotion id (normalisation, the audience, the hash), the marker, the address detector, the slug and the digest, and the Wilson bound and `WilsonLowerBound` against hand-computed values (5 of 5 is 0.5655, 6 of 6 is 0.6097, 10 of 10 is 0.7225, 8 of 10 is 0.4902 at z = 1.96; no success and no trial are 0).

## Tests: the stronger suites (ADR 0095, T6)

Feature `stronger`: `tests/stronger_properties.rs` plays random sequences of `FolderSiMemory` against the reference model of `SiMemory`, and
`tests/stronger_races.rs` starts 32 writers on one folder (the scope limit, the attempt limit, a retried record, one observation, two scopes).
**A folder belongs to one process** (an agent is a single main process): its gate is the adapter's own, so two `FolderSiMemory` over one directory could
exceed `problems_per_scope` (9 problems against 8) and lose one writer's attempt to another's. `FolderSiMemory::open` therefore takes an exclusive advisory
lock on `<root>/.lock` and holds it until the memory is dropped; a second open, in another process or this one, fails with `MemoryError::Locked` (class
`Invalid`; the binaries exit 78). The races use one adapter. `sh tools/stronger-tests.sh --only memory` runs them.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md):

- [What is in it](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md#what-is-in-it)
- [The key](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md#the-key)
- [A new required method](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md#a-new-required-method)
