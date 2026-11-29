# 0093. The seam between L1 and L2 is four ports: memory, evidence, review and the pure rule between them

Status: **Accepted** (2026-11-28), the owner's request for "the seam": the traits and the contracts between the two
memory tiers. This page decides the ports. It builds no adapter and no promotion behaviour. The evidence (the
signatures it changes, who breaks, the lines checked) is in [the agent page](../../.agents/docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md).

**Amended 2026-11-28: S1 is built.** `SiMemory` and `Memory` are async (`#[async_trait]`, like `Store`), `observe` is
keyed by the attempt, and every adapter, tool and suite in this repository has moved; the PostgreSQL adapter no longer owns
a runtime. An implementer of either port outside this repository must change too (the crate READMEs say how). S2 to S4 are
not built.

**Amended 2026-11-29: S2 is built.** `Evidence` exists beside `Memory`, with `InProcessEvidence` and `evidence_conformance!`;
nothing in it is served to an agent, `Memory` did not change, and no binary or database adapter uses it yet. A caller submits
an `EvidenceDraft` and the adapter stamps the promotion id itself, so two writers cannot disagree on it. S3 and S4 are not built.

**Amended 2026-11-29: S3 is built.** The rule is two pure functions in `adam-memory`, `evidence` and `candidates`, with
`PromotionPolicy` (the defaults are 0081's numbers) and a tested Wilson helper; `promotion_conformance!` holds any
implementation to the same cases, with no adapter. Nothing calls it yet: no reviewer, no pass and no wiring (S4 and 0081's
M7 and M8). Mind the defaults together: five clean successes score 0.5655, under the 0.6 bound, so six are the least that
promote. S4 is not built.

**Amended 2026-11-29: the score is pluggable.** The owner decided (the owner, 2026-11-29: "Keep 6. I hope that we can easily swap the algo used here (Wilson lower bound) so that another developer can choose something else.") The success score is now a strategy: the
`SuccessScore` trait, held by `PromotionPolicy` (`score`, compared with `min_score`), with `WilsonLowerBound` (z = 1.96) as the
default and `PlainRate` as a second one. The defaults are unchanged, so six clean successes stay the effective minimum. A
scorer replaces only the confidence test: one L1 scope alone is never a candidate, a recent failure and an active lesson
still block, and the thresholds on successes, runs and conversations still hold; a score that is NaN or outside 0 to 1 is not
a candidate. `PromotionPolicy` is no longer `PartialEq` (a trait object cannot be compared). Nothing was in production.

**Amended 2026-11-29: S4 is built.** The seam (S1 to S4) is complete: a `Reviewer` port answers a closed `Verdict` for a
`Candidate`, an unreachable reviewer is an error of class `Transient` and never a rejection, and `lesson_draft` is the only step
from an approval to a lesson (a rejection yields nothing). What remains is 0081's: the M5 observer, the M7 and M8 pass and the
agent-backed reviewer, and the `Evidence` adapters.

Amends [ADR 0081](0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md):
it changes the two ports 0081 built and gives decisions 7 to 9 the ports they need. It does not change what 0081 decided
about the tiers, the scopes, the bounds or the states.

## Context

0081 names a promotion pass that "sends each problem's evidence to L2", a pure rule "judged over the evidence of every L1
scope in L2", and a reviewer that approves each candidate. Today:

* L2 holds lessons only. There is nowhere to put evidence.
* There is no rule, no reviewer port, and nothing calls `SiMemory::observe`.
* `observe` needs the problem's root cause. An observer that sees a tool event knows the run and the call id, not the root cause.
* Both ports are synchronous in an async stack. The PostgreSQL adapter owns a runtime and blocks a thread to serve one;
  the folder adapter does file work on the executor.

One binary calls the ports today, so the break is cheapest now.

## Decision

1. **The two ports become async.** `SiMemory` and `Memory` use `#[async_trait]` like `adam_core::Store`, stay
   `Send + Sync + 'static`, name no driver type, and fail with `MemoryError` and its class. This breaks every implementer
   (CLAUDE.md rule 2). The folder adapter does its file work on a blocking thread: that is the adapter's business, not
   the port's.
2. **`observe` is keyed by the attempt.** `observe(scope, &AttemptId, Observation)`. The adapter finds the problem that
   holds the attempt. An observer builds the id with `AttemptId::for_call(run, call_id)`. The first observation still
   wins. This break ships with decision 1: one break, not two.
3. **L2 gets an evidence port of its own, `Evidence`**, beside `Memory`. A store may implement one without the other,
   and `Memory`'s implementers are not broken twice. It takes the same `MemoryScope`.
   * `EvidenceRecord`: a promotion id (a hash of the normalised root cause and the audience), an opaque L1 scope label,
     the counts the rule needs (successes, failures, distinct runs, distinct conversations, the outcomes of the last
     attempts, first and last observation), the scrubbed root cause and remedy, and the audience.
   * `submit(record)` upserts by (promotion id, L1 scope label): the same evidence twice is one record.
   * `gather(since)` returns every L1 scope's evidence in this `MemoryScope`, and no other scope's.
   * Nothing in `Evidence` is served to an agent. A record obeys a lesson's rules: scrubbed, no marker, no address.
4. **The rule is pure functions in `adam-memory`, not a port.** `evidence(problems, window, now)` turns one L1 scope's
   problems into records. `candidates(records, lessons, &PromotionPolicy, now)` makes candidates. `PromotionPolicy` holds
   the thresholds as deployment settings and defaults to 0081's draft: within 30 days, 5 successes, from 5 runs and 3
   conversations, in 2 L1 scopes, a Wilson lower bound of 0.6, none of the last 3 attempts failed. One L1 scope alone is
   never a candidate. An active lesson with the same key is not a candidate again. A lesson's audience is the
   intersection of its sources' (0081 decision 10).
5. **The reviewer is a port, `Reviewer`.** `review(&Candidate) -> Verdict`, async, errors with a class. `Verdict` is a
   closed enum: `Approve { reason }` or `Reject { reason }`. The agent-backed reviewer of 0081 decision 9 (a folder, a
   model alias, journaled) is an adapter, built later. A reviewer never writes L2: the pass records an approved candidate
   as a `Lesson` through `Memory`. `ApproveAll` and `RejectAll` doubles live in the testkit and are never a default.
6. **The outcome observer adapts the plugin seam, and is not a port.** It implements `adam-plugin`'s
   `observe(&HookEvent)` and maps events to `SiMemory::observe` with `AttemptId::for_call`. This page fixes the mapping
   contract only (the agent page lists it). Building it stays slice M5 of 0081.
7. **The testkits grow with the ports.** `evidence_conformance!`, `promotion_conformance!` for the pure rule, and the
   reviewer doubles. The existing suites move to async.
8. **No wire protocol.** L2 is reached through adapters. 0081's finding stands: no adopted memory protocol (*verified
   2026-11-27*). A protocol that matures is one more adapter of `Memory` and `Evidence`. Serving memory to other agents
   (an MCP server or an A2A extension) is out of scope and would be its own decision.

```mermaid
flowchart LR
    subgraph l1["L1: next to the agent"]
        S["SiMemory (async)"]
    end
    subgraph l2["L2: over the network, one MemoryScope"]
        E["Evidence"]
        M["Memory (async)"]
    end
    O["outcome observer (adapter of the plugin seam)"] -->|"observe by attempt"| S
    S -->|"problems"| F["evidence(): pure"]
    F -->|"submit"| E
    E -->|"gather"| R["candidates(): pure"]
    M -->|"active lessons"| R
    R -->|"Candidate"| V["Reviewer"]
    V -->|"Approve: record a Lesson"| M
```

```mermaid
sequenceDiagram
    autonumber
    participant P as promotion pass (later)
    participant S as SiMemory L1
    participant E as Evidence L2
    participant M as Memory L2
    participant V as Reviewer
    P->>S: recall the scope's problems
    P->>P: evidence(problems, window, now)
    P->>E: submit each record, once
    P->>E: gather(since)
    P->>M: recall the active lessons
    P->>P: candidates(records, lessons, policy, now)
    loop each candidate
        P->>V: review(candidate)
        V-->>P: Approve or Reject, with a reason
        P->>M: record the Lesson, when approved
    end
```

## Slices

Each is one pull request, its proof seen failing first.

| Slice | What | Proof |
|---|---|---|
| S1 | the async ports and the attempt-keyed `observe`; every in-repo adapter, the tools and the suites move | a double that finds no problem for an attempt, or stamps twice, fails `si_memory_conformance!`; the PostgreSQL adapter no longer owns a runtime |
| S2 | `Evidence`, `EvidenceRecord`, `InProcessEvidence`, `evidence_conformance!` | two `MemoryScope`s on one store never see each other's evidence; the same evidence twice is one record; a secret or an address is refused |
| S3 | the pure rule, `PromotionPolicy`, `promotion_conformance!` | one L1 scope alone is never a candidate; the same evidence twice is one candidate; a failure among the last three blocks it; a lesson never widens |
| S4 | `Reviewer`, `Verdict`, `Candidate`, `ApproveAll`, `RejectAll` | a rejected candidate is never recorded; a reviewer error carries a class |

The adapters of `Evidence` (PostgreSQL, MongoDB, Redis), the agent-backed reviewer, the scheduled pass and the observer are
0081's M5, M7 and M8, not this decision's.

## Consequences

* Breaking for every implementer of `SiMemory` and `Memory`, in this repository and outside it. The pull request of S1
  and the crate READMEs say so.
* `Memory` gains no method, so S2 breaks nobody.
* Each future adapter of `Evidence` is a second trait to prove per store. A store that cannot gather by scope does not
  claim it.
* The rule is a function: it is tested without a database and a deployment tunes it without a code change.
* A reviewer is a model and can be wrong; the double only exists to test around it.
* [ADR 0091](0091-the-coder-knows-six-more-languages-the-files-every-repository-has.md) names its slices L1 to L3 for
  language servers, which collided with the memory tiers. They were renamed LS1 to LS3 on 2026-11-28.

## Alternatives rejected

* **Evidence as new methods on `Memory`.** A required method breaks every implementer again, and a store would have to
  serve both.
* **The rule as a port.** It has no I/O. A port would add an adapter to prove for no gain.
* **Keeping `observe` keyed by root cause.** An observer sees a run and a call, not a root cause.
* **Two breaks, async first and `observe` later.** Every implementer pays twice.
* **A reviewer that writes L2.** It would bypass the scrub and the bounds `Memory` enforces.
* **A wire protocol for memory now.** None is adopted (0081).
