# 0096. The promotion pass is a port: built in by default, and a delegate over A2A can judge it

Status: **Accepted** (2026-11-29), the owner's decision. This page decides the port, the two adapters, the wire contract
with the delegate, the configuration and the proof. It builds nothing. The evidence (the code it was checked against, the
exact wire shapes, the failure table, the lines) is in [the agent page](../../.agents/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md).

The owner said (2026-11-29):

> *"For the scheduled promotion pass, I think we need besides the built-in adapter which is internal an adapter for it that
> can delegate to another backend. Goal here would be to let a totally different system help evaluate the memory and do the
> pass. It'll give more flexibility in cloud deployments"*

Asked what the delegating adapter should speak, the owner answered: *"A2A is also a good idea to me."*

Builds on [ADR 0081](0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
(decisions 8 and 9, and its open question 6) and [ADR 0093](0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md)
(the ports and the pure rule). It changes neither: it adds one port above them.

## Context

0093 left the pieces of a promotion pass (`Evidence`, the pure rule, `Reviewer`, `Memory`) and no pass: nothing composes them
or runs them on a schedule. 0081 decision 9 has one reviewer agent per candidate. The owner wants more: a deployment
should be able to hand the *pass* to a system of its own, so that a cloud deployment can run the judgement where it has a
model, a budget or a team of its own. A2A is already how adam talks to other agents (ADR 0045), so the delegate is
any agent that speaks it.

## Decision

1. **A port, `PromotionPass`.** One pass is: send L1's changed problems to L2 as evidence, find the candidates by the pure
   rule, get a verdict for each, record the approved ones as lessons, and report. It is `async`, `Send + Sync + 'static`,
   names no driver type and fails with a class (`PassError`, `Classify`). It takes the time, the policy and a watermark
   and answers a `PassReport` (promoted, rejected, deferred, how many evidence records it sent, the next watermark). The
   report is data for the log and the caller; it is never the truth, L2 is.
2. **The same evidence twice is one lesson.** A pass is idempotent: evidence is an upsert by `PromotionId` and L1 scope,
   a candidate is never made for a lesson L2 already holds, and a lesson is recorded once by its key. A pass that is
   run twice, or by two schedulers, or after a crash, converges on the state one clean pass leaves.
3. **The watermark says what L1 resubmits, not what is judged.** Each pass resubmits the L1 problems observed since its
   watermark. It then judges every candidate the rule finds over the whole window, so a *deferred* candidate is seen again
   next time. The watermark moves forward only when the pass answers `Ok`; a failed pass moves nothing (rule 5 of
   CLAUDE.md: the store decides, a signal does not). Where it lives and who may run a pass: decision 9.
4. **The built-in adapter is the default.** `BuiltinPass` composes what exists: `evidence()` over L1, `Evidence::submit`,
   `Evidence::gather`, `candidates()`, a `Reviewer` (0093), `lesson_draft` and `Memory::record`. A reviewer error of class
   `Transient` defers the candidate; it is never a rejection (0093).
5. **The delegating adapter, `A2aPass`, sends one task to another agent.** It *proposes nothing it can write*:
   * **The local side keeps the rule.** The pass submits evidence and runs `candidates()` itself, as the built-in does.
   * **The task carries the candidates**, not the evidence store: for each, the promotion id, the audience, the scrubbed
     root cause and remedy, the counts and the score (the Wilson lower bound by default, pluggable by the 2026-11-29 amendment of ADR 0093), and the L1 scope **labels**. It also carries the policy and the
     pass id. A label is an opaque hash chosen by the pass (a keyed hash of the L1 scope key), so the delegate sees how
     many scopes agreed and never who or where. **Never sent:** a token or secret (texts are scrubbed and a text with the
     redaction marker is refused before it is stored), an L1 key, a run, conversation, caller or person id, a message, a
     tool output, a repository, path or host (0081 decision 5 keeps them out of evidence already).
   * **The answer is a structured artifact**: one `DataPart` of schema `adam.promotion.verdicts/v1`, one entry per
     candidate with `approve`, `reject` or `defer` and a reason. Free text is not parsed.
   * **The local side validates, then writes.** The whole answer is checked before anything is applied: a verdict for a
     promotion id that was not sent, a duplicate, an unknown decision, a blank or over-long reason, or an extra field the
     schema forbids refuses the *whole* answer (`Invalid`, nothing recorded). A candidate the answer omits is `deferred`. Each
     approval then goes through `lesson_draft` and `Memory::record`, which scrub and bound it. The delegate **cannot name
     text**: the lesson is the candidate's text, so it cannot write a lesson the local rule did not make a candidate, and it
     cannot write to L2 at all.
   * **A delegate that is down skips the pass.** A connect error, a timeout, a task that fails or is cancelled, or an
     answer that does not arrive in time is `Transient`: nothing is written, the watermark stays, and the next scheduled
     pass tries again. It is never half-applied: the answer is validated whole before the first write, and each write is
     idempotent, so a crash while writing is a pass that converges when it runs again.
   * **It is an extension**, `https://agents.vymalo.com/a2a/extensions/promotion/v1`. The delegate's card must declare it;
     the pass reads the card first and, if it does not, fails `Unsupported` and sends nothing. The request activates it in
     `A2A-Extensions`, as every extension here ([adam-a2a-extensions](../../.agents/skills/adam-a2a-extensions/SKILL.md)).
   * **The message id is derived from the pass id**, so a retry of one pass is one task at a delegate that deduplicates.
6. **Auth, and no token means no delegation.** The pass sends `Authorization: Bearer <token>`, the token read from the
   deployment's secret and never logged, journaled or put in a file (rule 4). A delegate with no token configured is a
   startup error, not an open call. The URL must be `https`, or loopback for a dev stack.
7. **Configuration is the deployment's, off by default.** `MEMORY_PROMOTION` is `off` (the default), `builtin` or `a2a`;
   anything else is exit 78. The pass needs L2 (`MEMORY_URL`) and L1 (`SI_MEMORY_DIR`): either missing, or `a2a` with no
   URL or token, is exit 78 rather than a silent no-op (0081 decision 12).

   | Variable | Meaning | Default |
   |---|---|---|
   | `MEMORY_PROMOTION` | `off`, `builtin`, `a2a` | `off` |
   | `MEMORY_PROMOTION_SCHEDULE` | a cron expression for the pass | `0 */6 * * *` |
   | `MEMORY_PROMOTION_URL` | the delegate's A2A endpoint (`a2a` only) | none |
   | `MEMORY_PROMOTION_TOKEN` | its bearer token, from a secret (`a2a` only) | none |
   | `MEMORY_PROMOTION_TIMEOUT` | how long a delegated pass may take | 10 minutes |

   The chart renders `config.memoryPromotion.*` (`mode`, `schedule`, `url`, `tokenSecret`, `timeout`) and nothing when
   `mode` is empty, so the default render is unchanged. The names and the default schedule are *proposed* here and fixed
   by slice P2.
8. **Where it runs.** The pass is a **scheduled run** ([ADR 0060](0060-schedules-are-parked-runs.md)): a durable timer, one open
   run per conversation, one firing per due time. That is the answer to 0081's open question 6: the **L1 half** (read
   this process's L1, submit evidence) runs in each process that holds an L1 folder, as 0081 says, and the **judge half**
   (gather, rule, verdicts, record) is idempotent, so two of them at once cost a second review and never a second
   lesson. The schedule's conversation keeps one firing open at a time for processes that share a run store.
9. **The watermark lives in the scheduled run's state**, which the run store already keeps durable and leased. A
   process with no run store has no scheduler either, and so no pass.
10. **One conformance testkit, `promotion_pass_conformance!`,** holds both adapters to the same cases (below).
11. **No new rule for the delegate to bend.** The rule, the bounds and `Memory`'s refusals are unchanged and run *after*
    the delegate. A delegate can only choose among candidates the local rule made, so a wrong or hostile delegate can
    withhold a lesson and cannot invent one.

```mermaid
flowchart LR
    subgraph proc["a process holding an L1 folder"]
        L1["SiMemory (L1)"] -->|"evidence()"| P["PromotionPass"]
    end
    subgraph l2["L2"]
        E["Evidence"]
        M["Memory"]
    end
    P -->|"submit"| E
    E -->|"gather"| P
    P -->|"candidates(): pure"| C["Candidates"]
    C -->|"builtin"| R["Reviewer"]
    C -->|"a2a: one task, DataPart in and out"| D["delegate (any A2A agent)"]
    R --> V["verdicts"]
    D --> V
    V -->|"validated here, then lesson_draft"| M
```

```mermaid
sequenceDiagram
    autonumber
    participant S as schedule (a parked run)
    participant P as A2aPass
    participant E as Evidence + Memory (L2)
    participant D as delegate (A2A)
    S->>P: run(now, policy, watermark)
    P->>E: submit evidence of L1 since the watermark
    P->>E: gather, then candidates()
    P->>D: card: does it declare promotion/v1?
    P->>D: SendMessage(candidates, policy, pass id) with the bearer token
    D-->>P: task completes, artifact: verdicts/v1
    P->>P: validate the whole answer
    P->>E: record each approved lesson (lesson_draft)
    P-->>S: PassReport and the next watermark
    Note over P,D: any failure before the writes: nothing recorded, watermark unchanged, next firing retries
```

## Conformance

`promotion_pass_conformance!` in `adam-memory-testkit` takes a factory that builds the pass over a given `Evidence`, `Memory`
and L1, and a script of what the judge says (for the built-in a scripted `Reviewer`, for the A2A adapter a fake A2A server
in the same process). Cases both adapters pass:

| Case | Holds |
|---|---|
| the same evidence twice is one lesson | two passes over the same data record one lesson |
| a rejected candidate is never served | a `reject` writes nothing, and it is not a candidate-blocking lesson |
| one L1 scope alone is never a candidate | the judge is not even asked |
| a failed judge advances nothing | the watermark is unchanged and L2 holds no lesson |
| a verdict that breaks the rule is refused | an `approve` for an id that was not a candidate writes nothing |
| a deferred candidate is judged again | the next pass asks again |
| two scopes on one store never see each other | a pass for scope A leaves scope B alone |

The A2A adapter adds cases of its own against the fake server: no token is a startup refusal, a card without
`promotion/v1` sends nothing, a timeout is `Transient`, a malformed or extra-field answer is `Invalid` and applies nothing,
and the sent message holds no secret, no L1 key and no run id.

## Slices

Each is one pull request, its proof seen failing first.

| Slice | What | Proof |
|---|---|---|
| P0 | this ADR and its pages | docs-check |
| P1 | `PromotionPass`, `PassInput`, `PassReport`, `PassError`; `BuiltinPass`; `promotion_pass_conformance!` and its doubles | a double that advances the watermark on a failure, records on a reject, or runs one L1 scope alone fails the suite |
| P2 | the schedule component, the watermark in the run's state, `MEMORY_PROMOTION*` in `adam-agent` and `adam-coder`, the chart | `off` is the default and renders unchanged; exit 78 for an unknown mode, a missing L2, or `a2a` without a URL or token |
| P3 | the wire types (`adam.promotion.request/v1`, `adam.promotion.verdicts/v1`), `A2aPass`, the fake A2A server | a verdict for an unsent id applies nothing; a down delegate advances nothing; a request holds no key or id |
| P4 | the extension URI in `adam-a2a` and its mention in the skill, a sample delegate in `dev/` | the card of the sample declares it; the e2e script runs one pass |
| P5 | docs: `reference/environment.md`, `architecture.md`, the chart README | docs-check |

## Consequences

* A new port above 0093's ports; no existing trait changes, so no implementer breaks.
* A deployment can move the judgement out of the process: to another team's service, a bigger model, or a human queue
  behind an A2A agent, with no change here.
* Delegation costs a task per pass and the delegate sees the scrubbed candidates (counts, root cause, remedy, opaque
  labels). A delegate is the deployment's choice, and the deployment answers for it.
* A delegate that is slow or down means no new lessons until it is back. Nothing already learned is lost.
* The built-in adapter and the delegate share the rule, so tuning a threshold is the same everywhere.
* A2A is a young protocol: the 1.0 shapes this ADR uses are those the repository already speaks, *verified 2026-11-29 in the
  repository's own server and client*. A delegate's conformance to *promotion/v1* is its owner's.

## Alternatives rejected

* **The delegate writes L2 itself.** It would bypass the scrub, the bounds and the rule, and a wrong delegate could plant
  a lesson. The delegate proposes, the local side writes.
* **Delegating only the `Reviewer`.** It is still allowed (an A2A-backed reviewer is an adapter of 0093's port, 0081 M8).
  It does not let a system evaluate the memory as a whole, defer, or judge a batch in one task.
* **MCP.** A tool call is the wrong shape for a long judgement with a status, a cancel and an artifact; A2A is how adam
  already reaches another agent.
* **A plain webhook.** No task state, no card to check an extension on, and a second auth path to maintain.
* **A queue.** One more piece to run in every deployment for a pass that runs every few hours.
* **Sending the evidence store** to the delegate. Candidates are what it needs to judge; raw evidence adds exposure for
  nothing.
* **The delegate chooses the lesson text.** A rewritten remedy is a new input the rule never saw. It could come later as its
  own decision.
* **A shared lease for the judge half.** A second review is a cost, never a wrong lesson; a lease port is not worth it yet.

## Amended 2026-11-29: the delegate may suggest the lesson's text

Asked whether the delegate may suggest rewritten lesson text or only judge the text adam drafted, the owner answered
*"May suggest text"*. Decision 4's *"The delegate cannot name text"* and the alternative rejected *"The delegate chooses
the lesson text"* are replaced by this:

* **An approval may carry a suggested text** (a `remedy` and a `rationale`, the fields a lesson already has) in the same
  `adam.promotion.verdicts/v1` entry. A suggestion is optional; an approval without one keeps the candidate's text.
* **A suggestion is an input, never an instruction.** The local side checks it before any write, the same way it checks
  the candidate's own text: the scrubber (`lesson_draft`: a secret, a redaction marker, an id, a path or a host is
  refused), the lesson's size bounds, and the audience. It must keep the candidate's **root cause** and **promotion id**:
  the delegate can say better what the lesson does, never change which evidence it stands on, its audience or its key.
* **A suggestion that fails a check refuses that verdict only**, recorded as `rejected` with the reason
  `suggestion_refused`; the candidate is re-judged on the next pass. The other verdicts of the answer stand, because
  each was validated whole.
* **What was written and by whom is kept:** the lesson's `review` records that the text came from the delegate, with the
  pass id, so a lesson can be traced to the system that worded it.
* The conformance suite gains cases: a suggestion with a secret is refused; a suggestion that changes the root cause or
  the audience is refused; a valid suggestion is the text recall serves; a refused suggestion leaves the candidate
  re-judged next pass.

The default schedule stays every 6 hours (the owner, the same day).
