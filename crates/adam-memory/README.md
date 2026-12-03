# adam-memory

The two memories of adam-rs. **L1** is the self-improvement memory next to the agent: the problems
it met, the attempts it made, and what it observed; its only adapter is a folder of plain files the
deployment gives the agent. **L2** is `Memory`: the lessons that held across L1 scopes, shared across
sessions and reached over the network, keyed within the adapter's configured scope by audience.

[ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)
decisions 2 to 5 and 10; slices M1 and M2a (the L2 port and its kit; the L2 adapters are M2b). The `Evidence`
port is slice S2, and the pure promotion rule slice S3, and the `Reviewer` port slice S4, of [ADR 0093](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md).

## What is in it

| Item | Purpose |
|---|---|
| `SiMemory` | The L1 port, `#[async_trait]` like `adam_core::Store`: `record`, `observe(scope, attempt, observation)`, `recall`, `sweep`, every method async. `Send + Sync + 'static`; no driver type, no path, no client in a signature. `observe` is keyed by the attempt: the adapter finds the problem of the scope that holds it, and answers `AttemptNotFound` (class `NotFound`) when none does. |
| `DynSiMemory` | `Arc<dyn SiMemory>`, what a host or a tool is given. |
| `Scope` | The key: `deployment`, `caller`, `agent` and `Kind`. No entry crosses a caller. |
| `Kind` | `Agent`, or `Repository(Repository)`. A closed set: a new kind must fail to compile everywhere. |
| `Repository` | `host`, `owner`, `name`; `key()` is `repository:<host>/<owner>/<name>` — the key and the audience a repository-scoped lesson is served to. |
| `Problem` | A short root cause, its attempts, `created` and `updated`. The root cause is the problem's identity inside the scope. |
| `Attempt` | The remedy, the rationale, the prediction written before the outcome, the observation stamped after it, provenance, anchors as text, and `recorded`. A failed attempt is kept. |
| `AttemptDraft` | What a caller writes; the adapter scrubs it, checks it and stamps it. |
| `AttemptId` | The idempotency key, `<run>/tool:<call id>`: a record with an id the problem holds is a no-op. `AttemptId::for_call(run, call_id)` builds it, so every writer and the outcome observer agree; the run is in it because providers reuse call ids across runs. |
| `Observation`, `Outcome` | What an observer saw (`Success` or `Failure`) and a short account. The first observation is the record. |
| `Provenance` | The run and conversation that wrote the attempt. |
| `Settings`, `Limits`, `Scrubber` | The injected scrub and the bounds an adapter is built with. |
| `FolderSiMemory` | L1's only adapter: one directory, a subdirectory per scope, one JSON file per problem, a temp file and a rename per write. Its file work runs on a blocking thread (`tokio::task::spawn_blocking`), so a call needs a Tokio runtime; the adapter's own `Mutex` still serialises its writers. |
| `InProcessSiMemory` | The in-process reference the suite and a test use. |
| `Memory` | The L2 port, `#[async_trait]`: `record`, `recall`, `retire`, every method async. `Send + Sync + 'static`; no driver type, no URL, no client in a signature. |
| `DynMemory` | `Arc<dyn Memory>`, what a host or a tool is given. |
| `MemoryScope` | The scope an L2 adapter is configured with; every key and query carries it. Two scopes on one store never see each other's lessons. `validate` refuses an empty one before an adapter builds a key or opens a connection. |
| `Audience` | Who a lesson is served to inside its scope; the promotion pass computes it, the port keeps it opaque. `validate` refuses an empty one, for an adapter's `recall` and `retire`. |
| `Lesson` | A root cause, its remedy and rationale, anchors as text, provenance, `state`, `created`, `updated` and `retired_at`. |
| `LessonDraft` | What a caller writes; the adapter scrubs it, checks it and stamps it. |
| `LessonProvenance` | The L1 scopes (opaque labels) whose evidence made the lesson, and the review that approved it. |
| `LessonState` | `Proposed`, `Active`, `Retired`. A closed set; a recall serves `Active` only. |
| `LessonSettings`, `LessonLimits` | The injected scrub and the bounds an L2 adapter is built with. `prepare` is the adapter-facing half of `record`: the scope validation, the scrub, the marker, the address check and the bounds, so a database adapter enforces the same rules as the reference. `sort_lessons_newest_first` is the order a recall serves, exported for an adapter too. |
| `InProcessMemory` | The in-process L2 reference the suite and a test use. |
| `InProcessLessonStore` | The storage several `InProcessMemory` adapters share, so a test can put two scopes on one store. |
| `Evidence` | The L2 evidence port, beside `Memory` and not part of it (a store may implement one without the other): `submit(EvidenceDraft) -> EvidenceRecord` and `gather(since) -> Vec<EvidenceRecord>`, both async. `Send + Sync + 'static`. **Nothing in it is ever served to an agent**; the promotion rule reads it, and only an approved `Lesson` reaches an agent. |
| `DynEvidence` | `Arc<dyn Evidence>`, what a host or the promotion pass is given. |
| `EvidenceDraft` | What a caller writes: one L1 scope's current evidence about one problem (audience, opaque L1 scope label, root cause, remedy, successes, failures, distinct runs, distinct conversations, the last outcomes newest first, first and last observation). Builder: `EvidenceDraft::new(..).remedy(..).counts(..).last_outcomes(..)`. |
| `EvidenceRecord` | The draft as stored: scrubbed root cause and remedy, the `PromotionId` the adapter computed, and `submitted`. Keyed inside the `MemoryScope` by `(promotion_id, l1_scope)`. |
| `PromotionId` | The full SHA-256, as 64 lowercase hex digits, of the *normalised* root cause (trimmed, whitespace collapsed to one space, lowercased), U+001F, and the audience: `PromotionId::of(root_cause, &audience)`. Every writer computes the same id. |
| `EvidenceSettings`, `EvidenceLimits` | The injected scrub and the bounds: the text caps of `LessonLimits` (1 KiB a field, 200 characters a root cause), 3 last outcomes (the rule's "none of the last 3 failed") and 4096 records per `MemoryScope` (this slice's value: the ADR names none). `prepare_evidence` is the adapter-facing half of `submit`, and `sort_evidence_freshest_first` is the order of a gather. |
| `InProcessEvidence` | The in-process evidence reference the suite and a test use. |
| `InProcessEvidenceStore` | The storage several `InProcessEvidence` adapters share, so a test can put two scopes on one store. A store of its own, not a table of `InProcessLessonStore`: `Evidence` and `Memory` hold different values under different keys and one may be implemented without the other. |
| `PromotionPolicy` | The rule's thresholds, deployment settings; `Default` is ADR 0081's draft: `window` 30 days, `min_successes` 5, `min_runs` 5, `min_conversations` 3, `min_l1_scopes` 2 (a value below 2 is read as 2), `min_score` 0.6 of `score`, a `WilsonLowerBound` at z 1.96 (95%), `recent_failures_window` 3. `#[non_exhaustive]`: set a field, or chain `.window(..)`, `.min_runs(..)`, `.min_score(..)`, `.score(..)` and so on. `Clone` and `Debug` (the scorer is an `Arc<dyn SuccessScore>`); **not `PartialEq`**, as two scorers cannot be compared: compare the fields you mean. |
| `SuccessScore` | The swappable confidence test (ADR 0093, amended 2026-11-29): `fn score(&self, successes: u64, total: u64) -> f64`, `Send + Sync + Debug`, in `0.0..=1.0`, compared with `min_score`. **Fail closed**: NaN or out of range is not a candidate. It replaces only that test; one L1 scope alone, the last-outcomes failure rule, lessons and the count thresholds still hold. Plug one in with `PromotionPolicy::score(..)` (example below). |
| `WilsonLowerBound { z }` | The default scorer: the Wilson lower bound at `z` (default 1.96); 6 clean successes are the least that pass 0.6. |
| `PlainRate` | A second scorer, `successes / total` (0 for no attempt), no allowance for a small sample: the count thresholds then decide how much evidence is enough. |
| `evidence(problems, audience, l1_scope, &policy, &limits, now)` | Pure: one L1 scope's problems to `Vec<EvidenceDraft>` (counts of the attempts *observed* within the window), what the pass `submit`s. Never a draft `submit` refuses. |
| `candidates(records, lessons, &policy, now)` | Pure: every L1 scope's evidence and L2's lessons to `Vec<Candidate>`, in promotion id order. |
| `Candidate` | A value, not a stored record: promotion id, the one audience, root cause and remedy, summed successes, failures, runs and conversations, the sorted labels of the L1 scopes that contributed, and `score`, the policy's `SuccessScore` of the group (the Wilson lower bound by default). |
| `Reviewer` | The reviewer port, `#[async_trait]`: `review(&Candidate) -> Result<Verdict, ReviewError>`. `Send + Sync + 'static`. It answers a verdict or an error and **never writes L2**; it needs no state between two reviews. No agent-backed implementation yet (0081's M8): the test reviewers are in `adam-memory-testkit`. |
| `DynReviewer` | `Arc<dyn Reviewer>`, what the promotion pass is given. |
| `Verdict` | **Closed** (CLAUDE.md rule 3): `Approve { reason }` or `Reject { reason }`, with `is_approved()` and `reason()`. Build it with `Verdict::approve(reason)` or `Verdict::reject(reason)`, which check the reason (non-blank, at most `MAX_REASON_BYTES` = 1024 = a lesson field's bound) and return `ReviewError` otherwise; a value built by hand is checked with `validate()`. |
| `ReviewError` | `Unavailable` (the reviewer could not answer: `Transient`), `EmptyReason`, `ReasonTooLong` and `Malformed` (it answered badly: `Invalid`); `#[non_exhaustive]`, `Classify`. **A reviewer that cannot answer is an error, never a `Reject`**: a rejection is recorded as a decision, an error is retried. `ReviewError::unavailable(err)` wraps a reviewer's own error. |
| `lesson_draft(&candidate, &verdict, reviewer)` | Pure: `Some(LessonDraft)` for an `Approve` whose reason passes `validate()`, `None` for a `Reject`. The draft carries the candidate's audience, root cause and remedy (rationale empty), the candidate's L1 scope labels as sources and `reviewer` alone as the review label. The pass records it with `Memory::record`; the lesson is then `Active`. |
| `l1_label(key, &scope)` | Pure: the opaque label an L1 scope is filed under in evidence (`BuiltinPass::new`'s `l1_label`): `l1:` and 16 hex digits of HMAC-SHA-256 of the scope's serialised key under `key` (ADR 0096 decision 5). Stable for one key and scope, so a resubmission is an upsert; it holds no text of the scope, so a delegate sees how many scopes agreed and never which. `adam-schedule`'s `PromotionSettings::label_key` gives the deployment's key. |
| `wilson_lower_bound(successes, total, z)` | The lower end of the Wilson score interval, what `WilsonLowerBound` calls; 0 for no trial, no success or a bad `z`. |
| `MemoryError::backend` | What an adapter wraps its storage failures in: class `Transient` (ADR 0081 decision 12). |

The crate is the two ports, the values, L1's in-folder adapter and the two in-process references.
The PostgreSQL adapter is `adam-store-postgres`'s `memory` feature (M2b, ANR-1292), the MongoDB
one is `adam-store-mongodb`'s `memory` feature (ANR-1293) and the Redis one is
[`adam-memory-redis`](../adam-memory-redis/README.md) (ANR-1294); all three are built. A store
reached over the network is L2 (ADR 0081 decision 2). Adapters in other crates use this crate's
public write-path pieces: `prepare`, `sort_lessons_newest_first`, `MemoryScope::validate`,
`Audience::validate` and `MemoryError::backend`.

The ports are async, so the examples run on a Tokio runtime:

```rust
use adam_core::RunId;
use adam_memory::{
    AttemptDraft, AttemptId, InProcessSiMemory, Observation, Outcome, Provenance, Scope, Scrubber,
    Settings, SiMemory,
};

#[tokio::main]
async fn main() {
    let memory = InProcessSiMemory::new(Settings::new(Scrubber::new(|text| text.to_owned())));
    let scope = Scope::agent("deployment", "caller", "adam-coder");
    memory
        .record(
            &scope,
            AttemptDraft::new(
                "the lockfile was stale",
                AttemptId::new("run-1/tool:call-1"),
                Provenance::new(RunId::new(), "conversation-1"),
            )
            .remedy("regenerate the lockfile")
            .predicted("the build resolves its dependencies"),
        )
        .await
        .expect("a valid write");
    assert_eq!(memory.recall(&scope).await.expect("a readable memory").len(), 1);
    // An observer knows the attempt, not the problem's root cause.
    memory
        .observe(
            &scope,
            &AttemptId::new("run-1/tool:call-1"),
            Observation::new(Outcome::Success, "the build passed"),
        )
        .await
        .expect("the attempt is there");
}
```

```rust
use adam_memory::{
    Audience, InProcessMemory, LessonDraft, LessonProvenance, LessonSettings, Memory, MemoryScope,
    Scrubber,
};

#[tokio::main]
async fn main() {
    let memory = InProcessMemory::new(
        LessonSettings::new(Scrubber::new(|text| text.to_owned())),
        MemoryScope::new("release-1"),
    );
    let audience = Audience::new("adam-coder");
    memory
        .record(
            LessonDraft::new(
                audience.clone(),
                "the lockfile was stale",
                LessonProvenance::new(["scope-a", "scope-b"], "the reviewer"),
            )
            .remedy("regenerate the lockfile"),
        )
        .await
        .expect("a valid write");
    assert_eq!(memory.recall(&audience).await.expect("a readable memory").len(), 1);
    memory
        .retire(&audience, "the lockfile was stale")
        .await
        .expect("the lesson is there");
    assert!(memory.recall(&audience).await.expect("a readable memory").is_empty());
}
```

```rust
use adam_core::Timestamp;
use adam_memory::{
    Audience, Evidence, EvidenceDraft, EvidenceSettings, InProcessEvidence, MemoryScope, Outcome,
    Scrubber,
};

#[tokio::main]
async fn main() {
    let evidence = InProcessEvidence::new(
        EvidenceSettings::new(Scrubber::new(|text| text.to_owned())),
        MemoryScope::new("release-1"),
    );
    let now = Timestamp::now();
    // One L1 scope's current evidence about one problem: totals over its window, not a delta.
    let draft = EvidenceDraft::new(
        Audience::new("adam-coder"),
        "l1-scope-a",
        "the lockfile was stale",
        now,
        now,
    )
    .remedy("regenerate the lockfile")
    .counts(5, 0, 5, 3)
    .last_outcomes([Outcome::Success; 3]);
    evidence.submit(draft.clone()).await.expect("a valid write");
    // A retried submission replaces the first: one record.
    evidence.submit(draft).await.expect("a valid write");
    assert_eq!(evidence.gather(now).await.expect("a readable store").len(), 1);
}
```

The rule, over evidence records (what `Evidence::gather` answers):

```rust
use adam_core::Timestamp;
use adam_memory::{
    Audience, EvidenceDraft, EvidenceSettings, MemoryScope, Outcome, PromotionPolicy, Scrubber,
    candidates, prepare_evidence,
};

fn main() {
    let now = Timestamp::now();
    let settings = EvidenceSettings::new(Scrubber::new(|text| text.to_owned()));
    let scope = MemoryScope::new("release-1");
    let audience = Audience::new("adam-coder");
    let record = |l1_scope: &str, (successes, failures, runs, conversations)| {
        let draft = EvidenceDraft::new(audience.clone(), l1_scope, "the lockfile was stale", now, now)
            .remedy("regenerate the lockfile")
            .counts(successes, failures, runs, conversations)
            .last_outcomes([Outcome::Success; 3]);
        prepare_evidence(&scope, draft, &settings, now).expect("a consistent record")
    };
    let policy = PromotionPolicy::default();
    // One L1 scope alone, whatever it saw, is not a candidate.
    assert!(candidates(&[record("l1-a", (100, 0, 100, 100))], &[], &policy, now).is_empty());
    // Two scopes with 5 runs, 3 conversations and 6 clean successes are.
    let both = [record("l1-a", (3, 0, 3, 2)), record("l1-b", (3, 0, 2, 1))];
    assert_eq!(candidates(&both, &[], &policy, now).len(), 1);
}
```

## The key

`Scope` is `deployment`, `caller`, `agent` and `Kind`; the key does not name a worker. Two workers
that mount one folder are one L1; two workers with two folders are two, as two cores have two
caches. A repository-scoped entry is served only to a run that prepared that repository (the tool
layer, M3, chooses the scope; this crate stores it).

The in-folder layout is `<root>/<slug>-<digest of the key>/<slug>-<digest of the root cause>.json`.
The digest is the first 16 hexadecimal digits of SHA-256, so a rebuild computes the same names; the
slug is only for a person reading the folder. Every file carries its scope, and a file that belongs
to another scope is `Corrupt` rather than served.

### The L2 key

An L2 adapter is configured with one `MemoryScope`; the deployment chooses it (one store several
deployments share, or one per `adam-coder`). Every key and every query carries it, so two adapters
over one database with two scopes never see each other's lessons. Inside the scope a lesson is keyed
by its `Audience` and its root cause; a second record for the same key updates the lesson rather
than opening another, and a record for a retired lesson serves it again when a free slot remains.
The port keeps the audience opaque: the promotion pass computes it, and a lesson never widens inside
an adapter.

### The evidence key

An `Evidence` adapter is configured with one `MemoryScope`, like a `Memory` one, and every key and
query carries it: two scopes on one store never see each other's evidence. Inside the scope a record
is keyed by `(promotion_id, l1_scope)`. The L1 scope label is opaque and is never an L1 key (a key
could name a repository, ADR 0081 decision 5); like the audience it is a key, so it is validated and
bounded and **never scrubbed** (one that holds the redaction marker is refused).

`submit` is an **upsert**, and a submission is that L1 scope's *current* evidence: totals over its
window, not an increment. A second submission for the same key replaces the first, counts included, so
a retried promotion pass leaves one record and a newer pass wins. Two spellings of one root cause
(`" The Lockfile  was stale"`, `"the lockfile was stale"`) have one `PromotionId`, so evidence from
many L1 scopes meets under it. The adapter computes the id itself, from the *scrubbed* root cause, so
a caller cannot file evidence under another problem's id.

`gather(since)` returns the scope's records whose `last_observed` is at or after `since` (the boundary
is inclusive), the freshest last observation first, then by promotion id, then by L1 scope label. It
returns no other `MemoryScope`'s. A write is refused when its counts contradict each other: no
observed attempt, more distinct runs or conversations than attempts, no run or conversation, more last
outcomes than attempts, or a last observation before the first.

### The promotion rule

`evidence` and `candidates` are functions, not a port: they have no I/O, take the time as an argument and
need no adapter, so a test needs no database and a deployment tunes the thresholds without a code change.
[`adam-memory-testkit`](../adam-memory-testkit/README.md)'s `promotion_conformance!` holds any
implementation of them to the same cases. A group of records (one promotion id) is a candidate when, with
`since = now - window`:

1. only live records count (`last_observed >= since`), and of two records of one L1 scope only the newest
   submission, so the same evidence twice is one record;
2. at least `max(min_l1_scopes, 2)` distinct L1 scopes **with a success** contributed: one L1 scope alone is
   never a candidate, and a scope that only failed is not a second one;
3. the successes sum to `min_successes`, and the runs and conversations of those scopes sum to `min_runs` and
   `min_conversations` (each L1 scope is keyed by caller, so a run lives in one);
4. the policy's `SuccessScore` of `successes` out of `successes + failures` (the Wilson lower bound at
   z = 1.96 by default) is in `0.0..=1.0` and at least `min_score`; a NaN or out-of-range answer fails;
5. none of the newest `recent_failures_window` outcomes of **any** live record is a failure. A record does
   not date its outcomes, so two scopes' outcomes cannot be ordered: one scope's recent failure blocks the
   problem, whatever the others did;
6. no `Active` or `Proposed` lesson has the same promotion id (the audience and the root cause after the
   normaliser, so a re-spelling of a served lesson is blocked too). A `Retired` lesson does not block.

A lesson never widens (ADR 0081 decision 10): the promotion id hashes the audience, and `candidates` also
groups by audience, so evidence for two audiences never makes one candidate and a candidate has exactly its
records' audience. A scorer replaces only rule 4, never the others. Mind the defaults together: 5 clean successes have a Wilson lower bound of 0.5655, under
0.6; **6 clean successes** (0.6097) are the least that pass. `evidence` keeps a problem whose root cause or
remedy names an address or holds the redaction marker in L1 (no draft), cuts the remedy to the byte bound,
and takes the remedy of the latest successful attempt (the latest attempt when none succeeded).

To plug in another score (the doctest of `SuccessScore` runs this):

```rust
use adam_memory::{PromotionPolicy, SuccessScore};

#[derive(Debug)]
struct Laplace; // (successes + 1) / (total + 2)

impl SuccessScore for Laplace {
    fn score(&self, successes: u64, total: u64) -> f64 {
        (successes.min(total) as f64 + 1.0) / (total as f64 + 2.0)
    }
}

let policy = PromotionPolicy::default().score(Laplace).min_score(0.8);
```

### The reviewer

A `Reviewer` judges one `Candidate` and answers a `Verdict`; `lesson_draft` is the only step from a verdict to
L2, and it is a pure function: the reviewer never writes. Where a reason is checked: **the reviewer's side**,
by `Verdict::approve`/`reject` (a blank or over-long reason is a `ReviewError`, not a verdict), and again, fail
closed, by `lesson_draft`, which yields nothing for a hand-built approval that fails `validate()`. The review
label of the provenance is the reviewer's name alone (0081 decision 9: "the reviewer's alias, or the run"), so a
long reason can never push a lesson over its field bound; the reason is the pass's to log, and L2 does not keep
it. `Memory::record` is the approval: a recorded lesson is `Active` (`prepare` stamps it), so the pass has no
second step; `Proposed` stays a state the port never writes. A retried pass records the same root cause again,
which updates the one lesson.

```rust
use adam_memory::{Verdict, lesson_draft};
# fn demo(candidate: &adam_memory::Candidate) {
let reject = Verdict::reject("the remedy is a workaround").expect("a reason");
assert!(lesson_draft(candidate, &reject, "reviewer-1").is_none());
let approve = Verdict::approve("it holds in two scopes").expect("a reason");
let draft = lesson_draft(candidate, &approve, "reviewer-1").expect("an approval");
// `Memory::record(draft).await` stores one active lesson.
# }
```

### The promotion pass

`PromotionPass` is the port above those four (slice P1 of [ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md)):
`run(&PassInput) -> Result<PassReport, PassError>` is one turn of L1 to L2. `BuiltinPass` is its default adapter
and composes `evidence()`, `Evidence::submit` and `gather`, `candidates()`, a `Reviewer`, `lesson_draft` and
`Memory::record`. It is **idempotent** (evidence is an upsert, a held lesson is never a candidate, a lesson is keyed
once). The **watermark** (`PassInput::watermark`) selects which L1 problems are resubmitted; the judge always reads
the whole `window`, so a *deferred* candidate is asked about again. The caller moves its watermark to
`PassReport::next_watermark` only on `Ok`; a judge that answers none of the candidates is `PassError::Judge`
(`Transient` for an unreachable reviewer), so a failed pass advances nothing. A rejection writes nothing; a reviewer
error on one candidate defers it (`Deferral`, a closed enum); a backend failure of `record` fails the pass.
`PassInput`, `PassReport` and `PassError` are `#[non_exhaustive]`. No schedule, environment variable or A2A here: the
delegating adapter is [`adam-memory-a2a`](../adam-memory-a2a/README.md) (slice P3). `PassLocal` is the two local halves
every adapter shares (the L1 half that submits evidence, and the candidates the pure rule finds over the whole window),
and `PassInput::next_watermark` is the watermark a pass that answered `Ok` reports; `BuiltinPass` is built over a
`PassLocal`, so adapters cannot drift on the rule. Both are additive.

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
scrubbed: `recall` and `retire` look it up by the same text, so a scrub would break the lookup. The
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
parse is `Corrupt`; a storage failure is `Transient` (ADR 0081 decision 12: an unreachable memory is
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

## A new required method

`SiMemory`, `Memory`, `Evidence`, `Reviewer` and `PromotionPass` are ports: a new required method breaks every implementer. Say so in the
pull request and here (CLAUDE.md rule 2). The suites in `adam-memory-testkit` are what prove an
implementation.

**Slice S1 of [ADR 0093](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0093-the-seam-between-l1-and-l2-is-four-ports-memory-evidence-review-and-the-pure-rule-between-them.md)
broke both ports** (decisions 1 and 2), and every implementer must change:

* `SiMemory` and `Memory` are `#[async_trait]`: every method is `async`, so an adapter that reaches a
  database awaits its driver directly (no owned runtime, no `block_on`), and one that touches files
  moves that work to a blocking thread itself, as `FolderSiMemory` does.
* `SiMemory::observe` is keyed by the attempt: `observe(&self, scope, attempt, observation)` has no
  `root_cause` argument, and the adapter finds the problem in `scope` that holds the attempt.
  `MemoryError::AttemptNotFound` carries the attempt id alone (it carried the root cause too) and keeps
  class `NotFound`; `MemoryError::ProblemNotFound` is no longer returned by `observe`.
* `PgMemory::connect`, `PgMemory::migrate` and `MongoMemory::connect` are `async`; `PgMemory::from_pool`
  no longer returns a `Result`; `MongoMemory` takes the driver's async `Database`.
* `si_memory_conformance!` and `memory_conformance!` expand `#[tokio::test]` cases and take an `async fn`
  factory (the calling crate needs `tokio` as a dev-dependency, see
  [`adam-memory-testkit`](../adam-memory-testkit/README.md)).

**Slice S4 of the same ADR added `Reviewer`** (decision 5) and breaks nobody: a new port, `Verdict`, `ReviewError` and `lesson_draft`; no existing trait or value changed.

**Amended 2026-11-29: the score is pluggable.** `PromotionPolicy::min_wilson_lower_bound` and `wilson_z` are now `min_score` and `score` (a `SuccessScore`, `WilsonLowerBound { z: 1.96 }` by default), `Candidate::wilson_lower_bound` is `Candidate::score`, and `PromotionPolicy` is no longer `PartialEq`. Nothing was in production; defaults and behaviour are unchanged.

**Slice S3 of the same ADR added the pure rule** (`PromotionPolicy`, `evidence`, `candidates`, `Candidate`, `wilson_lower_bound`) and breaks nobody: no trait and no existing value changed.

**Slice S2 of the same ADR added `Evidence`** (decision 3) and breaks nobody: `Memory` and `SiMemory` are
unchanged, and an implementer outside this repository has nothing to change. `MemoryError` gained
`EvidenceFull`, `TooManyOutcomes` and `InconsistentEvidence` (it is `#[non_exhaustive]`). `prepare`'s
text helpers are now shared with `prepare_evidence` and its behaviour is unchanged. No database adapter
implements `Evidence` yet (those are 0081's M7 and M8) and no binary wires it.
