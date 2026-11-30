# 0096: the evidence

For people: [0096. The promotion pass is a port](../../../docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md),
which states the decision. This page holds what it was checked against (*verified 2026-11-29 at `23505043`*, branch
`claude/adr-promotion-pass`), the wire shapes, the failure table and how to check a slice. Slices P1, P2, P3 and P5 are built (below); P4 is not (open pull request).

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

## Slice P2 built (2026-11-29)

**The schedule component** is `crates/adam-schedule/src/promotion.rs`: `PromotionAgent` (`:175`, its `Agent` impl `:220`) is
`SchedulerAgent`'s sibling, a parked run `<agent>/adam.promotion` in the conversation `adam.promotion:<agent>` that runs the
pass in a journaled step under `tokio::time::timeout` (`:260`) and parks until the next due time (the cron is evaluated by
`ScheduleSpec::latest_due`, so a downtime runs one pass and counts `missed`). `reconcile_promotion` (`:377`) keeps an open run
with the same hash of cron and audience, cancels one with another, starts one when none is open, and reads again on
`ConversationBusy`; `promotion_until_stopped` (`:447`) is the worker component, with the retry loop of
`reconcile_until_stopped`. **The watermark** is `PromotionState::watermark` (`:96`), set in one place (`:283`), only in the
`Ok` arm, never moved back; a failed or timed-out pass is a `PassRecord` with `ok: false` and the next due time retries from the
held watermark. **The settings** are `parse_promotion` (`crates/adam-schedule/src/promotion_settings.rs:117`); **the L1 label** is
`adam_memory::l1_label` (`crates/adam-memory/src/pass.rs:315`, HMAC-SHA-256 by hand over `sha2`, checked against RFC 4231 cases 2 and
6). The bins read the variables in `bin/adam-agent/src/config.rs:148` and `bin/adam-coder/src/config.rs:1143` and refuse a
valid pass at `bin/adam-agent/src/serve.rs:41` and `bin/adam-coder/src/serve.rs:525`. The chart: `deploy/coder/values.yaml`
`config.memoryPromotion`, `templates/statefulset.yaml:310`, `templates/_validate.tpl`, `templates/_helpers.tpl`.

**Deviations and decisions (P2):**

* **Neither adapter can run yet, so a valid `builtin` or `a2a` is exit 78 ("not built yet").** The decision was made on what the
  repository holds: no store implements `Evidence` except `InProcessEvidence` (the Postgres, MongoDB and Redis adapters are
  0093's "not built"), and no `Reviewer` exists outside the testkit (0081 M8). A `builtin` over `InProcessEvidence` would forget
  its evidence at each restart and have nothing to judge with; `a2a` is P3. The gate's three refusals (an unknown mode, a missing
  L2, `a2a` without URL or token) are in the configuration; the refusal of a *valid* one is in `serve`, before anything connects, as
  `AgentError::Promotion` / a `ConfigError` (class `Invalid`). The first adapter adds `.agent(PromotionAgent::new(..))` and a
  `promotion` worker component to each binary (the README of `adam-schedule` says so). Until then the schedule is proven by tests
  with a scripted pass and by no binary.
* **Not a firing of the schedule machinery.** The pass is not a root run started by `SchedulerAgent`: that would give each pass a
  conversation and no place for the watermark. `PromotionAgent` is its own agent whose state is the watermark.
  Cost: the conversation prefix is `adam.promotion:`, not `adam.schedule:`, so ADR 0060's "retention never purges `adam.schedule`
  runs" does not cover it; a purged *open* run cannot be, and a purged finished one is started again by the next start.
* **A changed cron or audience restarts the run and drops the watermark.** The new first pass resubmits all of L1 (an upsert).
* **`MEMORY_PROMOTION_LABEL_KEY` is new** (optional). Unset, the key is derived one-way from `MEMORY_PROMOTION_TOKEN`
  (`a2a`) or a fixed tag (`builtin`). Resolves the "unverified" of the L1 label above.
* **`MEMORY_PROMOTION_TIMEOUT` uses the `after` grammar** (`30s`, `10m`, `1h30m`), not bare seconds; the default is 10 minutes
  and the timeout applies to every mode, `builtin` included.
* **Beyond the ADR's table:** a delegate variable beside `builtin` is a configuration problem (exit 78); the chart refuses the same
  and refuses `a2a` with a plain `http` URL off loopback, a url or token without the mode, a token Secret without its key, and a pass
  with no L2 or no L1 folder. The chart renders only on the workers (the control plane gets nothing).
* **Chart goldens did not move.** An empty `mode` renders nothing: the render of `origin/main` and of this branch are byte-equal
  for the four goldens' value sets (checked with one helm binary on both). The committed goldens differ from that binary's output
  by blank lines only, as they do on `origin/main`.

**Mutations seen red** (`cargo test -p adam-schedule --test promotion`): setting the watermark in the failure arm fails
`a_failed_pass_keeps_the_watermark_and_the_next_due_time_tries_again` and `a_pass_that_hangs_is_a_failed_pass`.

## Slice P3 built (2026-11-30)

**Where.** A new crate, `crates/adam-memory-a2a` (`A2aPass`, `Delegate`, the wire in `wire.rs`). Not `adam-assembly`:
that crate holds the A2A client but would bring agent manifests and templating into the memory side; the new crate
depends on the same `a2a-client-lf` and `a2a-lf` and nothing of adam's A2A server (that is a dev-dependency, for the fake).
`adam-memory` gains `PassLocal` (the L1 half and the candidate search, extracted from `BuiltinPass`, whose behaviour is
unchanged) and `PassInput::next_watermark`, both additive.

**The wire.** `adam.promotion.request/v1` (`PromotionRequest`, `WirePolicy`, `WireCandidate`) and
`adam.promotion.verdicts/v1` (`PromotionVerdicts`, `WireVerdict`, `Decision`), `deny_unknown_fields`, one `DataPart` of
`application/vnd.adam.promotion+json`. The URI constant is `adam_memory_a2a::PROMOTION_EXTENSION`; slice P4 adds the one in
`adam-a2a` and a test that holds the two equal (as `remote.rs` does for `steer`). Message id `promo:<pass id>`; the pass id is
16 bytes of SHA-256 over the scope label, the audience, the period `now` falls in (default one hour, `A2aPass::period`) **and
the sorted candidate ids**. That last input is a deviation from "scope and period": a delegate that deduplicates by message
id must not answer a second pass of the same period over other candidates with the first one's verdicts.

**Deviations and decisions (P3).**

* **The suggestion carries `root_cause` and `audience` as optional echoes**, because a flat `remedy` and `rationale` cannot
  differ in root cause. A different echo refuses the suggestion. A different **promotion id** is an unsent id, which refuses
  the whole answer (the id is the key of the entry), not a refused suggestion. A suggestion on a `reject` or `defer` is
  `Invalid` for the whole answer. A blank suggested remedy is refused.
* **Suggestions are checked with `adam_memory::prepare`** (the scrub, marker, address check, bounds) and the `LessonSettings`
  the pass is given, which must be the ones `Memory` was built with. `Memory::record` checks again, so the pass check is the
  early, whole-answer one.
* **`Lesson.provenance.review`** is `delegate`, or `delegate:<pass id>` when the text is the delegate's.
* **Errors**: the failure table's `Delegate`, `NotSupported`, `Timeout`, `Answer` are `DelegateError` inside
  `PassError::Adapter { class, .. }`. A task that is `input-required` or `auth-required` is `Rejected` and cancelled (the
  table does not name it). A JSON-RPC error `-32000` is `Unauthenticated` (HTTP 401 reaches the client as that, since adam's
  server answers it as JSON-RPC); `-32603` and transport failures are `Transient`.
* **Limits**: 64 candidates and 256 KiB a request, 256 KiB an answer; the rest of the candidates are `NoVerdict`.
* **The testkit**: `a_deferred_candidate_is_judged_again` demanded `Deferral::Unavailable`, which is the built-in reviewer's
  word; the macro takes a second argument with the deferral an adapter's judge says (`Deferral::Delegate(..)`), by variant.
  The default is unchanged and strict.
* **Not wired.** The binaries still refuse `MEMORY_PROMOTION=a2a` at startup (P2): no durable `Evidence` store exists, so a pass
  would forget its evidence at each restart. The first adapter that has one adds `A2aPass`, built from
  `MEMORY_PROMOTION_URL` and `_TOKEN`, to `serve`. No variable, chart value or key-table row changed in P3.
* **Done in P4:** the extension in `adam-a2a`, its place in the skill, a sample delegate and the e2e script (below).

**Change record (aa-ssdlc).** *Intent:* a pass can be judged by another A2A agent; users: deployments that want the
judgement elsewhere; out of scope: wiring, the sample delegate, the card. *Risk tier:* **high** (a new public wire, an outbound
call to another system with a bearer token, text from that system that can reach L2). *Decisions:* ADR 0096 and its
amendment (accepted); the crate placement and the pass-id input are reversible, recorded above. *Guardrails:* the tests below,
written before the code they cover was trusted (mutations seen red).

**Threat note.** Touches: the bearer token (a secret), L2 lessons, candidate text. Entry points: the delegate's agent card and
its answer, from another service across the network. New parts: a new crate, an outbound HTTPS call; no new third-party crate
(`a2a-client-lf`, `a2a-lf`, `reqwest`, `sha2` are in the tree already).

| Threat | Answer |
|---|---|
| S: a card or interface aimed elsewhere, so the token goes to another host | only interfaces on the configured origin are used; no redirect; URL https or loopback, no credentials (`a_pass_cannot_be_built_without_a_url_and_a_token`) |
| S: a wrong delegate is trusted | the token is the deployment's; the delegate is the deployment's choice (ADR 0096 consequences); a card without the extension is sent nothing (`a_card_without_the_extension_sends_nothing`) |
| T: the answer names a lesson the rule did not make, or changes its basis | the whole answer is validated first; an unsent id, a repeat or any extra field refuses it all (`a_verdict_for_an_unsent_id_applies_nothing`, `an_invalid_answer_is_invalid_and_applies_nothing`); a suggestion keeps the root cause and audience |
| I: the request leaks keys, ids or the token | its shape is fixed and read off the wire (`a_request_holds_no_key_or_id`); the token is a `SecretString`, in no `Debug`, error or log (`no_log_line_holds_the_token`, `assert_no_token` on every failure) |
| D: a slow or endless delegate, a huge answer | a deadline, the task cancelled, 256 KiB bound, 64 candidates (`no_answer_in_time_is_transient_and_cancels_the_task`, `a_request_holds_at_most_the_bound_and_defers_the_rest`) |
| E / AI: prompt injection in suggested text; excess agency | a suggestion is data: scrubbed, marker, address and size checks, then `Memory::record`; the delegate cannot write L2 (`a_suggestion_that_fails_a_check_is_refused_alone`) |
| R: who worded a lesson | `provenance.review` is `delegate:<pass id>` (`a_valid_suggestion_is_the_text_recall_serves`) |

**Gates, by test** (`cargo nextest run -p adam-memory-a2a`, 27 tests): *a verdict for an unsent id applies nothing*
`a_verdict_for_an_unsent_id_applies_nothing`; *a down delegate advances nothing* `a_down_delegate_advances_nothing`,
`promotion_pass_conformance::a_failed_judge_advances_nothing`; *a request holds no key or id* `a_request_holds_no_key_or_id`.
Failure rows: down `a_down_delegate_advances_nothing`; no extension `a_card_without_the_extension_sends_nothing`; 401
`a_refused_token_is_unauthenticated`; failed, cancelled, rejected, input-required `a_task_that_ends_badly_is_a_failed_pass_with_its_class`;
timeout `no_answer_in_time_is_transient_and_cancels_the_task`; invalid answers `an_invalid_answer_is_invalid_and_applies_nothing`
(twelve shapes); no URL or token `a_pass_cannot_be_built_without_a_url_and_a_token`; a retry is one message id
`a_retry_of_one_pass_is_one_message_id`. The conformance suite passes as it is (with the delegate's deferral).

**Mutations seen red** (on `crates/adam-memory-a2a/src/pass.rs`): skipping the `prepare` check of a suggestion (`.ok()?` to
`.ok()`) fails `a_suggestion_that_fails_a_check_is_refused_alone`; accepting a changed root cause fails it and
`a_refused_suggestion_leaves_the_candidate_judged_again`; making a refused suggestion fail the whole answer fails both too.
All reverted.

## Slice P4 built (2026-11-30)

**What.** `PROMOTION_EXTENSION` and `ExtensionConfig::promotion()` live in `crates/adam-a2a/src/extensions.rs` with the other
URIs (the constant moved there from `adam-memory-a2a`'s `wire`, which re-exports it, so no path changed). The skill
`adam-a2a-extensions` and both `reference/extensions.md` pages have the row (nineteen extensions now). The sample delegate is
`dev/promotion-delegate/main.rs`, the runner `dev/promotion-delegate/run_pass.rs` and the script `dev/promotion-e2e.sh`.

**The sample is a Rust example, not an agent folder and not a WireMock mapping.** A folder is served by `adam-agent`, whose
answer is a model's: it cannot return a fixed `DataPart` of `adam.promotion.verdicts/v1` that names the pass id and each promotion
id of the request, so the e2e could not know the answer. A WireMock mapping could echo ids by templating, but it would have to
play the card, `SendMessage` and `GetTask` of A2A by hand and would drift from the real wire. The example is the same
`adam-a2a` server the fake delegate of the tests uses, so its card, auth and extension activation are the real ones. It is two
`[[example]]` entries of `adam-memory-a2a` whose `path` points into `dev/`; it adds no crate and no dependency (`adam-a2a` is a
normal dependency of `adam-memory-a2a` now, without its server feature).

**The e2e runs one pass of `A2aPass`, not of `adam-agent` or `adam-coder`.** The binaries still refuse `MEMORY_PROMOTION=a2a`
(P2: no durable `Evidence` store), so a pass cannot run in them. The runner builds the pass from the parts they will use. The
first change that wires `A2aPass` into `serve` should point the script at the real binary.

**Interop finding.** A task's data crosses A2A as a protobuf `Struct`, which has only doubles: a count arrives as `6.0`, and
`serde` refuses it for a `u64`. The wire structs of `adam-memory-a2a` now read a whole double as that number (see the crate's
*Numbers on the wire*), so `PromotionRequest` can be read back on the server side. The sample still reads the request as JSON and
the counts as numbers, which a delegate in another language must do too. The skill says so.

**CI.** No e2e script is in `ci.yml`; those of `coder.yml` need the image and compose. `dev/promotion-e2e.sh` needs only cargo,
curl and jq and could be a step of the Rust job; it is not wired (the slice's gate is that the script runs one pass).

**Gates.** *The card of the sample declares it:* the script reads `.capabilities.extensions` of the card over HTTP and fails if
the URI is missing. *The e2e script runs one pass:* `ok` lines for the promoted lesson (the delegate's text, `review=delegate:`),
the rejection with the delegate's reason, no deferral, the watermark, one lesson in L2 and a wrong token that writes nothing.
The unit test `the_promotion_entry_is_the_adrs_word_for_word` holds the URI word for word.

**Change record (aa-ssdlc).** *Risk tier:* **medium** (a public constant and constructor in `adam-a2a`, additive; a dev-only
sample; no change to the pass, the wire or any deployment). Proposed, not lowered from anything. The sample takes a bearer
token (a dummy by default) and binds loopback by default.

## Slice P5 built (2026-11-30)

Docs only; no Rust and no chart render changed. Checked against the code on `origin/main` before writing, not against this ADR.

**Where.**

* `docs/reference/environment.md:232` to `:237`: the six `MEMORY_PROMOTION*` rows, each with its file key (`memory.promotion.mode`, `.schedule`, `.url`, `.token`, `.timeout`, `.label_key`, from `crates/adam-service/src/keys.rs:303` to `:327`), its exit 78 cases and what a deployment can do today.
* `docs/architecture.md:1509`, `## The promotion pass`: a flowchart and a sequence diagram, a table of the fail-closed rules, and the status.
* `deploy/coder/README.md:317` to `:319`: the chart values, the `adam.yaml` keys they render (ADR 0099 slice C4) and the limit.

**What a deployment can and cannot do (verified 2026-11-30).** `off` or unset: nothing changes. `builtin` or `a2a` with a valid configuration: both binaries refuse to start, exit 78, before anything connects (`bin/adam-agent/src/serve.rs:41`, `bin/adam-coder/src/serve.rs:525`, text from `PromotionSettings::unbuilt` in `crates/adam-schedule/src/promotion_settings.rs:96`). Reason: no `Evidence` store but `InProcessEvidence` exists (`crates/adam-memory/src/evidence_memory.rs:50`), and no `Reviewer` exists outside the testkit. `A2aPass` is built (`crates/adam-memory-a2a/src/pass.rs`) and referenced by no binary.

**Corrections made to the existing text.**

* `MEMORY_PROMOTION_TOKEN` said "read from the environment of a Secret and never from a file". Since ADR 0099 a secret key is written in the file as `${VAR}` or `${file:/path}` (`docs/reference/environment.md:5`; the generated examples say so), so the row now says that. The first sentence of a row is the schema's and the examples' description, so the four generated files (`docs/reference/adam-{coder,agent}.config.schema.json`, `config-examples/adam-{coder,agent}.full.yaml`) were edited by the same string; `cargo test -p adam-coder --test config_schema` and the agent's must still hold (not run here: no Rust).
* The `MEMORY_PROMOTION` row said the delegate "is built ... but needs the same durable evidence store"; it now says what is built and that no binary connects it.

**Found, not fixed (docs only).**

* `PromotionSettings::unbuilt` (`crates/adam-schedule/src/promotion_settings.rs:104`) still says for `a2a` "the A2A delegate is not built yet (ADR 0096 slice P3)", and the comments at `bin/adam-agent/src/serve.rs:38` and `bin/adam-coder/src/serve.rs:522` say the delegate is slice P3. P3 is built; the real reason is the missing evidence store. The `a2a` error line at `promotion_settings.rs:180` says the token is "read from a secret, never from a file", which ADR 0099 contradicts.
* The chart has no value for `MEMORY_PROMOTION_LABEL_KEY` although `deploy/coder/templates/_config.tpl:93` has a row for it.
* `deploy/coder/values.yaml:205` to `:209` still says "slices P2 to P3" for the unbuilt adapters.

**Checks.** `node tools/docs-check/check-docs.mjs` prints docs OK.
