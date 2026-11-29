# 0096: the evidence

For people: [0096. The promotion pass is a port](../../../docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md),
which states the decision. This page holds what it was checked against (*verified 2026-11-29 at `23505043`*, branch
`claude/adr-promotion-pass`), the wire shapes, the failure table and how to check a slice. Slice P1 is built (below); P2 to P5 are not.

## What exists, and what the pass reuses

| Piece | Where | Used as |
|---|---|---|
| `Evidence` (`submit(EvidenceDraft)`, `gather(since)`) | `crates/adam-memory/src/lib.rs:418` | the upsert that makes a resubmission idempotent; `gather` keeps `last_observed >= since` |
| `PromotionId::of(root cause, audience)` | `crates/adam-memory/src/evidence.rs:38` | the idempotency key of evidence, candidates and lessons |
| `evidence(problems, audience, l1_scope, policy, limits, now)` | `crates/adam-memory/src/promotion.rs:232` | the L1 half; only attempts observed within the window count |
| `candidates(records, lessons, policy, now)` | `crates/adam-memory/src/promotion.rs:428` | skips a `Proposed` or `Active` lesson with the same id, so a pass never remakes one; one L1 scope alone is never a candidate |
| `Reviewer`, `Verdict`, `ReviewError::Unavailable` | `crates/adam-memory/src/reviewer.rs:172`, `:30`, `:118` | the built-in's judge; an unreachable reviewer is `Transient`, never a rejection |
| `lesson_draft(candidate, verdict, reviewer)` | `crates/adam-memory/src/reviewer.rs:209` | the only step from an approval to a lesson; `None` for a rejection and for a blank reason |
| `Memory::record` | `crates/adam-memory/src/lib.rs:346` (trait) | scrubs, bounds, refuses an address or the marker, and widens no audience |
| `promotion_conformance!` | `crates/adam-memory-testkit/src/promotion.rs:1197` | the pure rule's suite; the pass's suite sits beside it |
| One open run per conversation, durable `Park` | [0060](../../../docs/decisions/0060-schedules-are-parked-runs.md) decisions 1 and 2 | the scheduler and the watermark's home |
| A2A client with a bearer interceptor, the task id committed before the poll, the message id derived from the round | `crates/adam-assembly/src/remote_session.rs:1`, `crates/adam-assembly/src/remote.rs:102` (`Authorization: Bearer`), `:168`, `:293` | the model for `A2aPass`: the same client, the same "never log the token" rule |
| An extension is a URI the card declares and a request names | `crates/adam-a2a/src/extensions.rs:51` (URIs), `crates/adam-a2a/src/card.rs:224` (`extension_entry`), `crates/adam-a2a/src/activation.rs` (header) | `promotion/v1` |
| A `DataPart` | `Part::data(json)` at `crates/adam-a2a-runtime/src/convert.rs:201` | the request and the artifact |
| `ErrorClass` | `crates/adam-error/src/lib.rs:21` | the classes in the table below |

## Names and shapes (proposed; P1 and P3 fix them)

```text
trait PromotionPass { async fn run(&self, input: &PassInput) -> Result<PassReport, PassError>; }

PassInput  { memory_scope, audience, now: Timestamp, watermark: Option<Timestamp>, policy: PromotionPolicy }
PassReport { evidence_submitted: u32,
             promoted:  Vec<PromotionId>,
             rejected:  Vec<(PromotionId, String)>,
             deferred:  Vec<(PromotionId, Deferral)>,   // Deferral: NoVerdict | Delegate(reason) | Unavailable
             next_watermark: Timestamp }
```

`PassError` carries a class (`Classify`), with the variants and classes of the table below. The caller (the schedule
component) moves the watermark to `next_watermark` only on `Ok`. The L1 handle, `Evidence`, `Memory` and the adapter's
judge are given to an adapter when it is built, not passed per run, so the trait names no store.

**The watermark and the window.** `evidence()` already counts attempts observed within `policy.window`; the pass
resubmits a problem only when it has an observation `>= watermark`. A resubmission replaces the record's totals
(`Evidence` upsert), so skipping a stale problem keeps the record already in L2. The judge half never uses the watermark:
it gathers `since = now - window`. Using the watermark there would hide a *deferred* candidate forever. A first pass has
no watermark and resubmits everything.

**The L1 label** is `l1:` and the first 16 hex digits of an HMAC-SHA-256 of the L1 scope key under a deployment secret
(`MEMORY_PROMOTION_LABEL_KEY`, or one derived from the token's secret and named in P2), so a delegate sees distinct
scopes and no key. A label that holds the redaction marker is refused by `evidence()` (`promotion.rs`). *Unverified*: the
variable's name and where the secret comes from; P2 decides.

## The wire (extension `https://agents.vymalo.com/a2a/extensions/promotion/v1`)

The card declares it like any extension (`extension_entry`, `crates/adam-a2a/src/card.rs:224`). The pass reads the card
first and sends only if the URI is there (as the skill says for every extension: send what the card declares).

**Request**: a user `Message` with `extensions: [promotion/v1]` and one `DataPart`, media type
`application/vnd.adam.promotion+json`, and a message id of `promo:<pass id>` where the pass id is a hash of
(memory scope, `now` truncated to the schedule's period):

```json
{
  "schema": "adam.promotion.request/v1",
  "pass_id": "...",
  "policy": { "window_seconds": 2592000, "min_successes": 5, "min_runs": 5, "min_conversations": 3,
              "min_l1_scopes": 2, "min_score": 0.6, "recent_failures_window": 3 },
  "candidates": [ {
      "promotion_id": "<64 hex>", "audience": "...",
      "root_cause": "...", "remedy": "...",
      "successes": 6, "failures": 0, "runs": 6, "conversations": 4,
      "l1_scopes": ["l1:ab12...", "l1:cd34..."], "score": 0.6097 } ]
}
```

**Answer**: the task completes with one artifact holding one `DataPart`:

```json
{ "schema": "adam.promotion.verdicts/v1", "pass_id": "...",
  "verdicts": [ { "promotion_id": "<64 hex>", "decision": "approve" | "reject" | "defer", "reason": "..." } ] }
```

Parsing is `deny_unknown_fields`. Limits (proposed): 64 candidates a pass, 1 KiB a text, 1 KiB a reason
(`MAX_REASON_BYTES` of `reviewer.rs`), 256 KiB a request.

**Validation, before the first write** (all or nothing): the artifact is one `DataPart` of the right `schema` and
`pass_id`; every `promotion_id` was sent, once; every `decision` is one of the three; every `reason` passes
`Verdict::validate`. Any failure is `PassError::Answer` (class `Invalid`) and the pass writes nothing. A candidate with no
entry is deferred (`NoVerdict`). Then each `approve` becomes `lesson_draft(..)` and `Memory::record`; a refusal by
`record` (a bound, an address) is that candidate's `deferred` with the error, not a failure of the pass, because the delegate
did not choose the text.

## Failure table

| What happened | `PassError` | Class | Watermark | Written |
|---|---|---|---|---|
| no token, no URL, or `http` off loopback, at startup | (startup) | exit 78 | none | none |
| the card cannot be read, or the connection fails | `Delegate` | `Transient` | unchanged | none |
| the card lacks `promotion/v1` | `NotSupported` | `Unsupported` | unchanged | none |
| 401 or 403 | `Delegate` | `Unauthenticated` | unchanged | none |
| the task fails, is rejected or is cancelled | `Delegate` | `Transient` (`Rejected` for a rejection) | unchanged | none |
| no answer within `MEMORY_PROMOTION_TIMEOUT` | `Timeout` | `Transient` (the task is cancelled, best effort) | unchanged | none |
| the answer is not valid, names an unsent id, repeats one, or has an unknown field | `Answer` | `Invalid` | unchanged | none |
| the process dies while recording approvals | | | unchanged | the writes made, each idempotent; the rerun records the rest |
| L2 is unreachable | `Memory` | its class | unchanged | none |

`Unauthenticated` and `Unsupported` are not retried by the schedule within the same firing; the next firing tries again, so
a fixed secret heals itself.

## Testkit shape (P1, P3)

`promotion_pass_conformance!(make)` where `make(PassFixture, Script) -> impl PromotionPass`. `PassFixture` holds an
`InProcessEvidence`, an in-process `Memory`, an L1 with scripted problems and a clock; `Script` maps a promotion id to
`approve`, `reject`, `defer`, `fail` or `silent`. For the built-in the script drives a scripted `Reviewer` (the testkit's
`ApproveAll` and `RejectAll` are too coarse); for the A2A adapter it drives the fake server, an in-process `axum` router
implementing the card, `SendMessage` and `GetTask`, as `crates/adam-a2a/tests/support/mod.rs` already does for the server
side. The doubles that must fail it, to be written first: `WatermarkAlwaysAdvances`, `RecordsOnReject`,
`TrustsAnyIdFromTheJudge`, `AsksWithOneScope`. The A2A-only cases are plain tests in the adapter's crate.

## Checks for a slice

* `crates/adam-memory/README.md` and the testkit's README name the new port and macro (CLAUDE.md rule 1).
* No driver type and no A2A type in `PromotionPass`'s signature (rule 2); `A2aPass` lives in a crate that already depends
  on the A2A client, not in `adam-memory`.
* `grep -rn "token" ` of the pass's logs and journal entries finds no value (rule 4); the token is `SecretString`.
* The default render of `deploy/coder` equals `tests/golden/combined.yaml` (the chart is read by another repository: say so
  in the pull request if a rendered value changes).
* Third-party facts: the A2A 1.0 surfaces used (`SendMessage`, `GetTask`, `DataPart`, the card's extension list,
  `A2A-Extensions`) were *verified 2026-11-29* only as far as this repository's server and client implement and test them
  (paths above); the wording of the A2A specification itself was **not re-read** for this ADR (*unverified*).

## Open and not decided

* The delegate's cost bound (candidates a pass, tokens) is the delegate's; the pass only bounds what it sends.
* Whether a delegate may suggest rewritten text: rejected for now, a later decision.
* Whether two stores sharing one L2 need a lease for the judge half: costed, not built.

## Amended 2026-11-29: the delegate may suggest the lesson's text

The owner answered *"May suggest text"* (people page, the amendment of the same date). For P3 (the A2A adapter) and the
conformance suite: the verdict entry gains optional `remedy` and `rationale`; validation runs `lesson_draft`'s scrubber
and the size bounds on them, and refuses a suggestion whose root cause, audience or promotion id differs from the
candidate's; a refused suggestion is that verdict's `rejected` (`suggestion_refused`), not the whole answer's `Invalid`;
`Lesson.review` records the delegate as the author of the text. Mutations to see red: skip the scrubber on a
suggestion; accept a changed root cause; make a refused suggestion refuse the whole answer. The 6-hour default
schedule is confirmed.

## Slice P1 built (2026-11-29)

`PromotionPass`, `PassInput`, `PassReport`, `PassError`, `Deferral`, `DynPromotionPass` and `BuiltinPass` are in
`crates/adam-memory/src/pass.rs` (`PromotionPass` `:187`, `BuiltinPass` `:221`, its `run` `:334`). The testkit side is
`crates/adam-memory-testkit/src/pass.rs`: `Script`, `PassFixture`, `pass_cases` (`:350`), `promotion_pass_conformance!`
(`:666`), `pass_doubles` (`:717`); the doubles are proven failing in `pass_tests` (`crates/adam-memory-testkit/src/lib.rs:3093`);
the real adapter runs the suite in `crates/adam-memory/tests/pass.rs`. The cases of the ADR's table are all there, plus
`the_watermark_selects_what_l1_resubmits`.

**Deviations from the shapes above (decided in P1):**

* `PassInput` has no `memory_scope`: the L2 scope is the `Evidence` and `Memory` the adapter is built with (they are
  already configured with one), so the input cannot name a scope the adapter does not hold. It is `{ audience, now,
  watermark, policy }`, `#[non_exhaustive]` with `new` and setters, so P3 can add fields.
* `Deferral` has a fourth variant, `Refused(String)`, for a verdict with a bad reason or a lesson `Memory::record`
  refuses (not the judge saying no). `PassError` is `Memory`, `Judge` and `Adapter { class, source }` (P3's delegate
  errors map onto `Adapter` or get variants; the enum is `#[non_exhaustive]`).
* Decision 4 says a `Transient` reviewer error defers the candidate; the conformance case says a failed judge advances
  nothing. Reconciled: one candidate's error defers it; a reviewer that answers **none** of the candidates (at least one
  asked) fails the pass with `PassError::Judge`, class of its first error. All reviews run before the first write.
* A retryable `Memory::record` error fails the pass (earlier writes stay, idempotent); a refusal defers the candidate.
* The judge half recalls the lessons of every audience the gathered evidence holds; `PassInput::audience` is the L1 half's.
* `next_watermark` is `max(input.watermark, input.now)`. L1 resubmits every problem sharing a promotion id with one
  observed at or after the watermark, so a record is never made of half a problem.
* The L1 label is a constructor argument (`BuiltinPass::new`); the keyed hash of ADR 0096 is P2's.

**Mutations seen red** (on `pass.rs`, `cargo nextest run -p adam-memory --test pass`): the judge reading `since =
watermark` fails `a_deferred_candidate_is_judged_again`; swallowing the judge failure as `Ok` fails
`a_failed_judge_advances_nothing`; recording the lesson of a rejection fails `a_rejected_candidate_is_never_served`;
ignoring the watermark in `select` fails `the_watermark_selects_what_l1_resubmits` and `a_deferred_candidate_is_judged_again`;
dropping the held lessons from the rule fails `the_same_evidence_twice_is_one_lesson` and the deferred case.
