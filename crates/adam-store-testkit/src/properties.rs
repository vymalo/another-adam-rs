//! The property suite (ADR 0095, T1): random sequences of store operations, run against the
//! [reference model](crate::model) and against an adapter, compared after every step and at the end.
//!
//! * **Seeds.** A case is a pure function of its seed: the sequence is generated from it, and the
//!   adapter is given fresh agent names, so a case needs no cleanup. A failure prints the seed and
//!   the replay line; `ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1` replays exactly that case (case 0's
//!   seed *is* `ADAM_TEST_SEED`). A failing sequence is shrunk (proptest's value tree) before it is
//!   printed.
//! * **Counts.** `ADAM_TEST_CASES` (default 32) and `ADAM_TEST_MAX_OPS` (default 20); the main
//!   counts of the ADR are 4096 and 80.
//! * **Two properties per adapter.** The *main* property never touches what is global to a
//!   database. The *sweep* property (its test name carries `purge`, so nextest runs it in the
//!   single-thread group) adds blobs, `purge_blobs` and `purge_finished`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use adam_core::store::now as wall_now;
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, DynStore, JournalEntry,
    NewPushConfig, NewRun, PushProgress, PushState, RunId, RunQuery, RunRecord, RunStatus,
    RunUpdate, WriteKey,
};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fault::{FaultyStore, Mode as FaultMode, is_injected};
use crate::model::{Call, Caps, Fail, HeaderObs, JournalObs, Model, Ms, Obs, PushObs, RunObs};

pub mod faults;
pub mod skew;

pub use skew::Skew;

/// Which operations a property may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Everything that is private to a case's agents.
    Main,
    /// Adds blobs and the two sweeps, which are global to a database.
    Sweep,
}

/// One step of a sequence. Runs are named by index into the runs the case has created so far
/// (past the end: a run that does not exist), so a shrunk sequence stays meaningful.
#[derive(Clone, Debug)]
pub enum Op {
    Create {
        reuse: Option<u8>,
        agent: u8,
        conv: Option<u8>,
        status: u8,
        wake: Option<u8>,
        parent: Option<u8>,
        state: u8,
    },
    Commit {
        run: u8,
        ver: u8,
        status: u8,
        wake: Option<u8>,
        state: u8,
        keyed: bool,
        blobs: Vec<u8>,
        body: Option<(bool, u8)>,
    },
    Retry(u8),
    JournalPut {
        run: u8,
        seq: u8,
        pick: u8,
        name: u8,
        ok: bool,
        payload: u8,
        signed: bool,
    },
    JournalGet(u8, u8),
    JournalList(u8),
    Claim {
        agents: u8,
        worker: u8,
        pinned: bool,
        busy: Vec<u8>,
        ttl: u8,
        limit: u8,
    },
    Renew(u8, u8, u8),
    Release(u8, u8),
    ReleaseWorker(u8),
    Advance(u8),
    Load(u8),
    Head(u8),
    Header(u8),
    Until(u8),
    Open(u8, u8),
    Count(u8, u8, u8),
    List(u8, u8, u8),
    PushPut(u8, u8, u8),
    PushList(u8),
    PushDelete(u8, u8),
    PushClaim {
        agents: u8,
        worker: u8,
        ttl: u8,
        limit: u8,
    },
    PushCommit {
        run: u8,
        id: u8,
        ver: u8,
        state: u8,
        attempts: u8,
        next: u8,
    },
    BodyList(u8, u8),
    GcBody(u8, u8, bool),
    PutBlob(u8),
    GetBlob(u8),
    BlobStored(u8),
    PurgeBlobs(bool),
    PurgeFinished(u8, bool),
}

fn opt(p: f64, n: u8) -> impl Strategy<Value = Option<u8>> {
    proptest::option::weighted(p, 0..n)
}

fn op_strategy(mode: Mode, caps: Caps) -> BoxedStrategy<Op> {
    let mut all: Vec<(u32, BoxedStrategy<Op>)> = vec![
        (
            8,
            (
                opt(0.1, 8),
                0u8..2,
                opt(0.8, 3),
                0u8..4,
                opt(0.3, 4),
                opt(0.1, 8),
                0u8..4,
            )
                .prop_map(
                    |(reuse, agent, conv, status, wake, parent, state)| Op::Create {
                        reuse,
                        agent,
                        conv,
                        status,
                        wake,
                        parent,
                        state,
                    },
                )
                .boxed(),
        ),
        (
            14,
            (
                0u8..8,
                0u8..5,
                0u8..4,
                opt(0.3, 4),
                0u8..4,
                any::<bool>(),
                proptest::collection::vec(0u8..8, 0..3),
                proptest::option::weighted(0.5, (any::<bool>(), 0u8..3)),
            )
                .prop_map(
                    move |(run, ver, status, wake, state, keyed, blobs, body)| Op::Commit {
                        run,
                        ver,
                        status,
                        wake,
                        state,
                        keyed,
                        blobs: if mode == Mode::Sweep && caps.blobs {
                            blobs
                        } else {
                            Vec::new()
                        },
                        body: if caps.bodies { body } else { None },
                    },
                )
                .boxed(),
        ),
        (4, (0u8..16).prop_map(Op::Retry).boxed()),
        (
            7,
            (
                0u8..8,
                0u8..4,
                0u8..4,
                0u8..3,
                any::<bool>(),
                0u8..3,
                any::<bool>(),
            )
                .prop_map(
                    |(run, seq, pick, name, ok, payload, signed)| Op::JournalPut {
                        run,
                        seq,
                        pick,
                        name,
                        ok,
                        payload,
                        signed,
                    },
                )
                .boxed(),
        ),
        (
            2,
            (0u8..8, 0u8..4)
                .prop_map(|(a, b)| Op::JournalGet(a, b))
                .boxed(),
        ),
        (2, (0u8..8).prop_map(Op::JournalList).boxed()),
        (
            9,
            (
                0u8..3,
                0u8..3,
                any::<bool>(),
                proptest::collection::vec(0u8..8, 0..2),
                0u8..3,
                0u8..3,
            )
                .prop_map(|(agents, worker, pinned, busy, ttl, limit)| Op::Claim {
                    agents,
                    worker,
                    pinned,
                    busy,
                    ttl,
                    limit,
                })
                .boxed(),
        ),
        (
            4,
            (0u8..8, 0u8..3, 0u8..3)
                .prop_map(|(a, b, c)| Op::Renew(a, b, c))
                .boxed(),
        ),
        (
            4,
            (0u8..8, 0u8..3)
                .prop_map(|(a, b)| Op::Release(a, b))
                .boxed(),
        ),
        (
            if caps.worker_leases { 2 } else { 0 },
            (0u8..3).prop_map(Op::ReleaseWorker).boxed(),
        ),
        (7, (0u8..6).prop_map(Op::Advance).boxed()),
        (4, (0u8..8).prop_map(Op::Load).boxed()),
        (2, (0u8..8).prop_map(Op::Head).boxed()),
        (3, (0u8..8).prop_map(Op::Header).boxed()),
        (2, (0u8..8).prop_map(Op::Until).boxed()),
        (
            2,
            (0u8..2, 0u8..3).prop_map(|(a, b)| Op::Open(a, b)).boxed(),
        ),
        (
            2,
            (0u8..2, 0u8..4, 0u8..6)
                .prop_map(|(a, b, c)| Op::Count(a, b, c))
                .boxed(),
        ),
        (
            2,
            (0u8..2, 0u8..4, 0u8..6)
                .prop_map(|(a, b, c)| Op::List(a, b, c))
                .boxed(),
        ),
        (
            4,
            (0u8..8, 0u8..3, 0u8..3)
                .prop_map(|(a, b, c)| Op::PushPut(a, b, c))
                .boxed(),
        ),
        (1, (0u8..8).prop_map(Op::PushList).boxed()),
        (
            1,
            (0u8..8, 0u8..3)
                .prop_map(|(a, b)| Op::PushDelete(a, b))
                .boxed(),
        ),
        (
            3,
            (0u8..3, 0u8..3, 0u8..3, 0u8..3)
                .prop_map(|(agents, worker, ttl, limit)| Op::PushClaim {
                    agents,
                    worker,
                    ttl,
                    limit,
                })
                .boxed(),
        ),
        (
            3,
            (0u8..8, 0u8..3, 0u8..4, 0u8..3, 0u8..3, 0u8..4)
                .prop_map(|(run, id, ver, state, attempts, next)| Op::PushCommit {
                    run,
                    id,
                    ver,
                    state,
                    attempts,
                    next,
                })
                .boxed(),
        ),
        (
            if caps.bodies { 2 } else { 0 },
            (0u8..8, 0u8..3)
                .prop_map(|(a, b)| Op::BodyList(a, b))
                .boxed(),
        ),
        (
            if caps.bodies { 2 } else { 0 },
            (0u8..8, 0u8..3, any::<bool>())
                .prop_map(|(a, b, c)| Op::GcBody(a, b, c))
                .boxed(),
        ),
    ];
    if mode == Mode::Sweep && caps.blobs {
        all.push((4, (0u8..8).prop_map(Op::PutBlob).boxed()));
        all.push((2, (0u8..8).prop_map(Op::GetBlob).boxed()));
        all.push((1, (0u8..8).prop_map(Op::BlobStored).boxed()));
        all.push((3, any::<bool>().prop_map(Op::PurgeBlobs).boxed()));
    }
    if mode == Mode::Sweep {
        all.push((
            4,
            (0u8..2, any::<bool>())
                .prop_map(|(a, b)| Op::PurgeFinished(a, b))
                .boxed(),
        ));
    }
    all.retain(|(w, _)| *w > 0);
    proptest::strategy::Union::new_weighted(all).boxed()
}

// ---- the executor ----

static NONCE: AtomicU64 = AtomicU64::new(0);

fn ts(ms: Ms) -> Timestamp {
    Timestamp::from_millisecond(ms).expect("a model instant is representable")
}

fn dur(s: u64) -> Duration {
    Duration::from_secs(s)
}

struct Exec {
    store: DynStore,
    /// The wrapper around `store` that a fault sweep arms (ADR 0095, T3); `None` for the property.
    fault: Option<Arc<FaultyStore>>,
    /// What the calls cut on the wire turned out to be (ADR 0095, T3b): `(not performed, performed)`.
    landed: (u32, u32),
    /// The clocks of the three workers (ADR 0095, T3): equal by default.
    skew: Skew,
    /// Operations run so far, for a skew that changes at a step.
    step_no: usize,
    /// The cutoff the sweeps of blobs, bodies and finished runs use: the wall clock plus an hour,
    /// whatever `model.base` is, so "far" and "not far" mean the same under a skew.
    cut: Ms,
    model: Model,
    nonce: u64,
    counter: u64,
    agents: [String; 2],
    ghost: RunId,
    issued: Vec<(RunId, u64, RunUpdate)>,
    purged: Vec<RunId>,
    violations: Vec<String>,
}

#[derive(Debug)]
struct Failure {
    step: usize,
    message: String,
}

impl Exec {
    fn new(store: DynStore, caps: Caps, seed: u64) -> Self {
        Self::new_at(store, caps, seed, 0)
    }

    /// `ahead_ms` moves the model's clock later still, so that a worker whose clock runs that far
    /// behind it still reads an instant after every wall-clock stamp.
    fn new_at(store: DynStore, caps: Caps, seed: u64, ahead_ms: Ms) -> Self {
        let nonce = splitmix(
            seed ^ NONCE
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9E37_79B9)
                ^ u64::try_from(wall_now().0.as_nanosecond() & i128::from(u64::MAX)).unwrap_or(0)
                ^ u64::from(std::process::id()),
        );
        let cut = wall_now().0.as_millisecond() + 3_600_000;
        let base = cut + ahead_ms;
        let mut exec = Self {
            store,
            fault: None,
            landed: (0, 0),
            skew: Skew::none(),
            step_no: 0,
            cut,
            model: Model::new(caps, base),
            nonce,
            counter: 0,
            agents: [
                format!("prop-{nonce:016x}-a"),
                format!("prop-{nonce:016x}-b"),
            ],
            ghost: RunId(Uuid::nil()),
            issued: Vec::new(),
            purged: Vec::new(),
            violations: Vec::new(),
        };
        exec.ghost = RunId(exec.uid());
        exec
    }

    fn uid(&mut self) -> Uuid {
        self.counter += 1;
        Uuid::from_u128((u128::from(self.nonce) << 64) | u128::from(self.counter))
    }

    fn pick(&self, idx: u8) -> RunId {
        let n = self.model.order.len();
        let k = usize::from(idx) % (n + 1);
        self.model.order.get(k).copied().unwrap_or(self.ghost)
    }

    fn worker(&self, w: u8) -> String {
        format!("w{}-{:016x}", w % 3, self.nonce)
    }

    fn agents_of(&self, pick: u8) -> Vec<String> {
        match pick % 3 {
            0 => vec![self.agents[0].clone()],
            1 => vec![self.agents[1].clone()],
            _ => self.agents.to_vec(),
        }
    }

    /// The instant worker `w` believes it is: the model's, moved by the worker's skew.
    fn clock(&self, w: u8) -> Ms {
        self.model.now + self.skew.offset(usize::from(w % 3), self.step_no)
    }

    fn after(&self, offset: u8) -> Ms {
        self.model.base + [0, 5_000, 30_000, 120_000][usize::from(offset % 4)]
    }

    fn query(&self, agent: u8, scope: u8, statuses: u8) -> RunQuery {
        let scope = match scope % 4 {
            0 => ConversationScope::Prefix(String::new()),
            1 => ConversationScope::Prefix("c1".into()),
            2 => ConversationScope::Exact("c0".into()),
            _ => ConversationScope::Exact("c2".into()),
        };
        let mut q = RunQuery::new(self.agents[usize::from(agent % 2)].clone(), scope, 1000);
        q.statuses = match statuses % 6 {
            0 => None,
            5 => Some(vec![RunStatus::Runnable, RunStatus::Parked]),
            n => Some(vec![RunStatus::ALL[usize::from(n - 1)]]),
        };
        q
    }

    /// Turn an op into the calls it makes (a claim is handled apart), against the model's state.
    #[allow(clippy::too_many_lines)] // one arm per op
    fn resolve(&mut self, op: &Op) -> Option<Call> {
        Some(match op {
            Op::Create {
                reuse,
                agent,
                conv,
                status,
                wake,
                parent,
                state,
            } => {
                let id = match reuse {
                    Some(i) if !self.model.order.is_empty() => {
                        self.model.order[usize::from(*i) % self.model.order.len()]
                    }
                    _ => RunId(self.uid()),
                };
                let mut new = NewRun::new(
                    self.agents[usize::from(agent % 2)].clone(),
                    json!({"s": state}),
                )
                .with_id(id)
                .status(RunStatus::ALL[usize::from(status % 4)]);
                if let Some(c) = conv {
                    new = new.conversation(format!("c{}", c % 3));
                }
                if let Some(w) = wake {
                    new = new.wake_at(ts(self.after(*w)));
                }
                if let Some(p) = parent {
                    new = new.parent(self.pick(*p));
                }
                Call::Create(new)
            }
            Op::Commit {
                run,
                ver,
                status,
                wake,
                state,
                keyed,
                blobs,
                body,
            } => {
                let id = self.pick(*run);
                let version = self.model.run(id).map_or(1, |r| r.version);
                let expected = match ver % 5 {
                    0..=2 => version,
                    3 => version.saturating_sub(1),
                    _ => version + 1,
                };
                let status = RunStatus::ALL[usize::from(status % 4)];
                let mut update = RunUpdate::new(status, json!({"s": state}));
                if let Some(w) = wake {
                    update = update.wake_at(ts(self.after(*w)));
                }
                if *keyed {
                    update = update.write_key(WriteKey::new(format!("k{}", self.uid())));
                }
                let stored = self.model.blob_ids();
                if !blobs.is_empty() && !stored.is_empty() {
                    update = update.blobs(
                        blobs
                            .iter()
                            .map(|b| stored[usize::from(*b) % stored.len()].clone())
                            .collect(),
                    );
                }
                if let Some((compact, grow)) = body {
                    update = self.with_body(update, id, *compact, *grow, *state);
                }
                self.issued.push((id, expected, update.clone()));
                Call::Commit {
                    id,
                    expected,
                    update,
                }
            }
            Op::Retry(n) => {
                if self.issued.is_empty() {
                    return None;
                }
                let (id, expected, update) =
                    self.issued[usize::from(*n) % self.issued.len()].clone();
                // An append names "the current head" and its rows start with the transcript the
                // head holds (`BodyWrite`): resent against a stale head, or after a compaction, it
                // breaks that precondition (a question of ADR 0095's page), so it is not resent.
                if let Some(body) = update.body.as_ref().filter(|b| b.generation.is_none()) {
                    let current = self.model.transcript(id).map(|t| t.1).unwrap_or_default();
                    let rows: Vec<&Value> = body.rows.iter().map(|r| &r.message).collect();
                    let extends = rows.len() >= current.len()
                        && current.iter().zip(&rows).all(|(a, b)| a == *b);
                    if !self.model.has_head(id) || !extends {
                        return None;
                    }
                }
                Call::Commit {
                    id,
                    expected,
                    update,
                }
            }
            Op::JournalPut {
                run,
                seq,
                pick,
                name,
                ok,
                payload,
                signed,
            } => {
                let id = self.pick(*run);
                let seqs = self.model.journal_seqs(id);
                let next = seqs.last().map_or(0, |s| s + 1);
                let seq = match seq % 4 {
                    0 | 1 => next,
                    2 => seqs
                        .get(usize::from(*pick) % seqs.len().max(1))
                        .copied()
                        .unwrap_or(next),
                    _ => next + 1 + u64::from(pick % 2),
                };
                let name = ["a", "b", "c"][usize::from(name % 3)];
                let mut entry = if *ok {
                    JournalEntry::ok(seq, name, json!({"p": payload}))
                } else {
                    JournalEntry::err(seq, name, json!({"p": payload}))
                };
                if *signed {
                    entry.signature = Some(format!("sig-{payload}"));
                }
                Call::JournalPut(id, entry)
            }
            Op::JournalGet(run, seq) => {
                let id = self.pick(*run);
                let seqs = self.model.journal_seqs(id);
                let seq = seqs
                    .get(usize::from(*seq) % (seqs.len() + 1))
                    .copied()
                    .unwrap_or(99);
                Call::JournalGet(id, seq)
            }
            Op::JournalList(run) => Call::JournalList(self.pick(*run)),
            Op::Advance(i) => {
                self.model.now +=
                    [1_000, 5_000, 20_000, 60_000, 300_000, 1_800_000][usize::from(*i % 6)];
                return None;
            }
            Op::Renew(run, worker, ttl) => Call::Renew {
                id: self.pick(*run),
                worker: self.worker(*worker),
                now: self.clock(*worker),
                ttl_s: [1, 10, 60][usize::from(ttl % 3)],
            },
            Op::Release(run, worker) => Call::Release(self.pick(*run), self.worker(*worker)),
            Op::ReleaseWorker(w) => Call::ReleaseWorker(self.worker(*w)),
            Op::Load(r) => Call::Load(self.pick(*r)),
            Op::Head(r) => Call::Head(self.pick(*r)),
            Op::Header(r) => Call::Header(self.pick(*r)),
            Op::Until(r) => Call::Until(self.pick(*r)),
            Op::Open(a, c) => Call::Open {
                agent: self.agents[usize::from(a % 2)].clone(),
                conversation: format!("c{}", c % 3),
            },
            Op::Count(a, s, st) => Call::Count(self.query(*a, *s, *st)),
            Op::List(a, s, st) => Call::List(self.query(*a, *s, *st)),
            Op::PushPut(run, id, n) => {
                let run = self.pick(*run);
                let agent = self
                    .model
                    .run(run)
                    .map_or_else(|| self.agents[0].clone(), |r| r.agent.clone());
                Call::PushPut(NewPushConfig {
                    run,
                    id: format!("p{}", id % 3),
                    agent,
                    owner: "owner".into(),
                    config: json!({"c": n}),
                    cursor: json!({"s": n}),
                })
            }
            Op::PushList(r) => Call::PushList(self.pick(*r)),
            Op::PushDelete(r, id) => Call::PushDelete(self.pick(*r), format!("p{}", id % 3)),
            Op::PushCommit {
                run,
                id,
                ver,
                state,
                attempts,
                next,
            } => {
                let run = self.pick(*run);
                let id = format!("p{}", id % 3);
                let version = self.model.push_view(run, &id).map_or(1, |p| p.version);
                let expected = match ver % 4 {
                    0..=1 => version,
                    2 => version.saturating_sub(1),
                    _ => version + 1,
                };
                Call::PushCommit {
                    run,
                    id,
                    expected,
                    progress: PushProgress {
                        state: PushState::ALL[usize::from(state % 3)],
                        cursor: json!({"a": attempts}),
                        attempts: u32::from(*attempts),
                        last_error: (*attempts > 0).then(|| format!("status 50{attempts}")),
                        next_attempt_at: ts(self.after(*next)),
                    },
                }
            }
            Op::BodyList(r, g) => {
                let run = self.pick(*r);
                let known = self.model.known_generations(run);
                let generation = known
                    .get(usize::from(*g) % (known.len() + 1))
                    .copied()
                    .unwrap_or_else(Uuid::max);
                Call::BodyList(run, generation)
            }
            Op::GcBody(r, g, far) => {
                let run = self.pick(*r);
                let known = self.model.known_generations(run);
                let keep = known
                    .get(usize::from(*g) % (known.len() + 1))
                    .copied()
                    .unwrap_or_else(Uuid::max);
                Call::GcBody {
                    run,
                    keep,
                    far: *far,
                }
            }
            Op::PutBlob(b) => {
                let (id, bytes) = self.blob(*b);
                Call::PutBlob(id, bytes)
            }
            Op::GetBlob(b) => Call::GetBlob(self.blob(*b).0),
            Op::BlobStored(b) => Call::BlobStored(self.blob(*b).0),
            Op::PurgeBlobs(far) => Call::PurgeBlobs { far: *far },
            Op::PurgeFinished(a, far) => {
                let agent = self.agents[usize::from(a % 2)].clone();
                if *far {
                    let gone: Vec<RunId> = self
                        .model
                        .runs()
                        .filter(|r| r.agent == agent && r.status.is_terminal())
                        .map(|r| r.id)
                        .collect();
                    self.purged.extend(gone);
                }
                Call::PurgeFinished { agent, far: *far }
            }
            Op::Claim { .. } | Op::PushClaim { .. } => return None,
        })
    }

    fn blob(&self, b: u8) -> (BlobId, Vec<u8>) {
        use sha2::Digest as _;
        let bytes = format!("blob-{:016x}-{}", self.nonce, b % 8).into_bytes();
        let mut digest = [0_u8; 32];
        digest.copy_from_slice(&sha2::Sha256::digest(&bytes));
        (BlobId::from_sha256(&digest), bytes)
    }

    fn with_body(
        &mut self,
        update: RunUpdate,
        id: RunId,
        compact: bool,
        grow: u8,
        state: u8,
    ) -> RunUpdate {
        let tag = self.uid();
        let existing = self.model.transcript(id);
        let append = !compact && self.model.has_head(id) && existing.is_some();
        let (generation, mut transcript) = match existing {
            Some((_, rows)) if append => (None, rows),
            _ => (Some(self.uid()), Vec::new()),
        };
        let add = if append {
            usize::from(grow)
        } else {
            1 + usize::from(grow)
        };
        for _ in 0..add {
            let i = transcript.len();
            transcript.push(json!({"role": "user", "text": format!("{}-{i}", tag.as_simple())}));
        }
        let len = transcript.len();
        let rows = transcript
            .into_iter()
            .enumerate()
            .map(|(i, message)| BodyRow {
                idx: u32::try_from(i).unwrap_or(u32::MAX),
                message,
            })
            .collect();
        let head = json!({"v": 5, "agent": {"t": state}, "body": {"generation": null, "len": len}});
        let writer = self.uid();
        let mut update = update.head(head).body(BodyWrite {
            generation,
            rows,
            writer,
        });
        if state.is_multiple_of(2) {
            update.state = Value::Null;
        }
        update
    }

    fn seen(&mut self, rec: &RunRecord) {
        let created = rec.created_at.0.as_millisecond();
        let updated = rec.updated_at.0.as_millisecond();
        if let Err(e) = self.model.observe_times(rec.id, created, updated) {
            self.violations.push(e);
        }
    }

    /// The adapter's answer to a call that is not a claim.
    #[allow(clippy::too_many_lines)] // one arm per operation of the trait
    async fn real(&mut self, call: &Call) -> Result<Obs, Fail> {
        let s = self.store.clone();
        let base = self.model.base;
        let cut = self.cut;
        let res: Result<Obs, adam_core::StoreError> = async {
            Ok(match call {
                Call::Create(new) => {
                    let r = s.create_run(new.clone()).await?;
                    self.seen(&r);
                    Obs::Rec(RunObs::of(&r))
                }
                Call::Commit {
                    id,
                    expected,
                    update,
                } => {
                    let r = s.commit_run(*id, *expected, update.clone()).await?;
                    self.seen(&r);
                    Obs::Rec(RunObs::of(&r))
                }
                Call::Load(id) => {
                    let r = s.load_run(*id).await?;
                    if let Some(r) = &r {
                        self.seen(r);
                    }
                    Obs::Run(r.as_ref().map(RunObs::of))
                }
                Call::Head(id) => {
                    let r = s.load_head(*id).await?;
                    if let Some(r) = &r {
                        self.seen(r);
                    }
                    Obs::Run(r.as_ref().map(RunObs::of))
                }
                Call::Header(id) => {
                    Obs::Header(s.run_header(*id).await?.as_ref().map(HeaderObs::of))
                }
                Call::Until(id) => {
                    Obs::Until(s.lease_until(*id).await?.map(|t| t.0.as_millisecond()))
                }
                Call::Open {
                    agent,
                    conversation,
                } => {
                    let r = s.open_run_for_conversation(agent, conversation).await?;
                    if let Some(r) = &r {
                        self.seen(r);
                    }
                    Obs::Run(r.as_ref().map(RunObs::of))
                }
                Call::JournalPut(id, e) => {
                    Obs::Journal(Some(JournalObs::of(&s.journal_put(*id, e.clone()).await?)))
                }
                Call::JournalGet(id, seq) => {
                    Obs::Journal(s.journal_get(*id, *seq).await?.as_ref().map(JournalObs::of))
                }
                Call::JournalList(id) => Obs::JournalAll(
                    s.journal_list(*id)
                        .await?
                        .iter()
                        .map(JournalObs::of)
                        .collect(),
                ),
                Call::Renew {
                    id,
                    worker,
                    now,
                    ttl_s,
                } => Obs::Bool(s.renew_lease(*id, worker, ts(*now), dur(*ttl_s)).await?),
                Call::Release(id, w) => {
                    s.release_lease(*id, w).await?;
                    Obs::Unit
                }
                Call::ReleaseWorker(w) => {
                    s.release_worker_leases(w).await?;
                    Obs::Unit
                }
                Call::Count(q) => Obs::Count(s.count_runs(q).await?),
                Call::List(q) => {
                    let recs = s.list_runs(q).await?;
                    for r in &recs {
                        self.seen(r);
                    }
                    let ordered = recs
                        .windows(2)
                        .all(|w| (w[0].updated_at, w[0].id) >= (w[1].updated_at, w[1].id));
                    if !ordered {
                        self.violations.push(
                            "list_runs is not ordered by updated_at then id, descending".into(),
                        );
                    }
                    let mut runs: Vec<RunObs> = recs.iter().map(RunObs::of).collect();
                    runs.sort_by_key(|r| r.id);
                    Obs::Runs(runs)
                }
                Call::PushPut(new) => Obs::Push(PushObs::of(&s.push_put(new.clone()).await?, base)),
                Call::PushList(id) => Obs::PushAll(
                    s.push_list(*id)
                        .await?
                        .iter()
                        .map(|r| PushObs::of(r, base))
                        .collect(),
                ),
                Call::PushDelete(id, p) => Obs::Bool(s.push_delete(*id, p).await?),
                Call::PushCommit {
                    run,
                    id,
                    expected,
                    progress,
                } => Obs::Push(PushObs::of(
                    &s.push_commit(*run, id, *expected, progress.clone()).await?,
                    base,
                )),
                Call::BodyList(id, g) => Obs::Rows(
                    s.body_list(*id, *g)
                        .await?
                        .into_iter()
                        .map(|r| (r.idx, r.message))
                        .collect(),
                ),
                Call::GcBody { run, keep, far } => {
                    let before = if *far { ts(cut) } else { ts(cut - 7_200_000) };
                    Obs::Count(s.gc_body(*run, *keep, before).await?)
                }
                Call::PutBlob(id, bytes) => {
                    s.put_blob(id, bytes).await?;
                    Obs::Unit
                }
                Call::GetBlob(id) => Obs::Blob(s.get_blob(id).await?),
                Call::BlobStored(id) => Obs::Bool(s.blob_stored(id).await?),
                Call::PurgeBlobs { far } => {
                    let before = if *far { ts(cut) } else { ts(cut - 7_200_000) };
                    Obs::Count(s.purge_blobs(before).await?)
                }
                Call::PurgeFinished { agent, far } => {
                    let before = if *far { ts(cut) } else { ts(cut - 7_200_000) };
                    Obs::Count(s.purge_finished(agent, before).await?)
                }
                Call::Claim { .. } | Call::PushClaim { .. } => {
                    unreachable!("claims are checked apart")
                }
            })
        }
        .await;
        res.map_err(|e| Fail::of(&e))
    }

    /// Compare one call with the model. Under a fault sweep a call may fail on purpose: the state
    /// is then checked against the model, and the call is made again (see [`faults`]).
    async fn compare(&mut self, call: &Call) -> Result<(), String> {
        if self.fault.is_none() {
            return self.compare_raw(call).await;
        }
        let before = self.model.clone();
        let expected = self.model.apply(call);
        let actual = self.real(call).await;
        if actual != Err(Fail::Injected) {
            return self.judge(call, expected, actual);
        }
        // The call failed on purpose. Before: it was not performed, the model is as it was.
        // After: it was performed, and the model has applied it.
        let strike = self.strike()?;
        if strike.mode == FaultMode::Wire {
            // Cut on the wire: the call may or may not have landed. The state says which, and it must be
            // one of the two.
            self.which_side(before, strike).await?;
        } else {
            if strike.mode == FaultMode::Before {
                self.model = before;
            }
            self.check_runs()
                .await
                .map_err(|e| format!("right after {strike:?}, before any retry: {e}"))?;
        }
        // The next call works: the same call again answers what the model says (for a commit with
        // a write key that is the recorded record, and nothing changes: K1).
        let expected = self.model.apply(call);
        let actual = self.real(call).await;
        self.judge(call, expected, actual)
            .map_err(|e| format!("the retry after {strike:?}: {e}"))
    }

    /// A call cut on the wire was either performed or not (ADR 0095, T3b): read the state back and find
    /// which of the two states the model allows it is. `before` is the model as it was; the model now
    /// holds the call applied. The state must match one of them, whole (every run, every body generation,
    /// every blob): a third is a torn state. The model is left as the state found it.
    async fn which_side(
        &mut self,
        before: Model,
        strike: crate::fault::Strike,
    ) -> Result<(), String> {
        let after = std::mem::replace(&mut self.model, before);
        // What the call would add and the model before does not know (a run, a blob) must be absent: a check of
        // what the model knows cannot see a run it has not heard of.
        let not_before = match self.check_state().await {
            Ok(()) => match self.nothing_new_of(&after).await {
                Ok(()) => {
                    self.landed.0 += 1;
                    return Ok(());
                }
                Err(e) => e,
            },
            Err(e) => e,
        };
        self.model = after;
        self.violations.clear();
        match self.check_state().await {
            Ok(()) => {
                self.landed.1 += 1;
                Ok(())
            }
            Err(not_after) => Err(format!(
                "right after {strike:?}, before any retry: the state is neither the one before the call nor the one after\n  \
                 read as the state before: {not_before}\n  read as the state after: {not_after}"
            )),
        }
    }

    /// Every run and blob the model `after` knows and this one does not must be absent from the store.
    async fn nothing_new_of(&self, after: &Model) -> Result<(), String> {
        let known: Vec<RunId> = self.model.runs().map(|r| r.id).collect();
        for run in after.runs() {
            if known.contains(&run.id) {
                continue;
            }
            if self
                .store
                .load_run(run.id)
                .await
                .map_err(|e| format!("reading run {}: {e}", run.id))?
                .is_some()
            {
                return Err(format!(
                    "run {} is in the store, and the model before the call has not heard of it",
                    run.id
                ));
            }
        }
        if self.model.caps.blobs {
            let known = self.model.blob_ids();
            for id in after.blob_ids() {
                if !known.contains(&id)
                    && self
                        .store
                        .get_blob(&id)
                        .await
                        .map_err(|e| format!("reading blob {id:?}: {e}"))?
                        .is_some()
                {
                    return Err(format!(
                        "blob {id:?} is in the store, and the model before the call has not heard of it"
                    ));
                }
            }
        }
        Ok(())
    }

    /// [`check_runs`](Self::check_runs) and, for a store that keeps blobs, every blob the model knows.
    async fn check_state(&mut self) -> Result<(), String> {
        self.check_runs().await?;
        if self.model.caps.blobs {
            for id in self.model.blob_ids() {
                self.compare_raw(&Call::GetBlob(id)).await?;
            }
        }
        Ok(())
    }

    /// The call a [`FaultyStore`] fault has just struck.
    fn strike(&self) -> Result<crate::fault::Strike, String> {
        self.fault
            .as_ref()
            .and_then(|f| f.struck())
            .ok_or_else(|| "an injected fault that the wrapper does not remember".to_owned())
    }

    async fn compare_raw(&mut self, call: &Call) -> Result<(), String> {
        let expected = self.model.apply(call);
        let actual = self.real(call).await;
        self.judge(call, expected, actual)
    }

    fn judge(
        &mut self,
        call: &Call,
        expected: Result<Obs, Fail>,
        actual: Result<Obs, Fail>,
    ) -> Result<(), String> {
        let mut expected = expected;
        let mut actual = actual;
        if let (Ok(Obs::Runs(_)), Ok(Obs::Runs(r))) = (&expected, &mut actual) {
            r.sort_by_key(|x| x.id);
        }
        if let Ok(Obs::Runs(r)) = &mut expected {
            r.sort_by_key(|x| x.id);
        }
        if expected != actual {
            return Err(format!(
                "{call:?}\n  model:   {expected:?}\n  adapter: {actual:?}"
            ));
        }
        self.violations_to_err()
    }

    fn violations_to_err(&mut self) -> Result<(), String> {
        if self.violations.is_empty() {
            Ok(())
        } else {
            Err(std::mem::take(&mut self.violations).join("; "))
        }
    }

    #[allow(clippy::too_many_arguments)] // one claim, described by its parts
    async fn claim(
        &mut self,
        agents: Vec<String>,
        worker: String,
        scope: ClaimScope,
        busy: Vec<RunId>,
        now: Ms,
        ttl_s: u64,
        limit: usize,
    ) -> Result<(), String> {
        let cands = self
            .model
            .claim_candidates(&agents, &worker, scope, &busy, now);
        let got = match self
            .store
            .claim_due(&agents, &worker, scope, &busy, ts(now), dur(ttl_s), limit)
            .await
        {
            Ok(got) => got,
            Err(e) if is_injected(&e) => {
                self.lost_claim(&worker, scope, now, ttl_s, limit, &cands)
                    .await?;
                // The next call works.
                return Box::pin(self.claim(agents, worker, scope, busy, now, ttl_s, limit)).await;
            }
            Err(e) => return Err(format!("claim_due failed: {e}")),
        };
        let ids: Vec<RunId> = got.iter().map(|l| l.run.id).collect();
        let call = format!(
            "Claim {{ agents: {agents:?}, worker: {worker}, scope: {scope:?}, busy: {busy:?}, now: {now}, ttl_s: {ttl_s}, limit: {limit} }}"
        );
        let mut seen = std::collections::BTreeSet::new();
        for id in &ids {
            if !seen.insert(*id) {
                return Err(format!("{call}\n  adapter took {id} twice"));
            }
            if !cands.iter().any(|(c, _)| c == id) {
                return Err(format!(
                    "{call}\n  adapter took {id}, which is not claimable; candidates {cands:?}"
                ));
            }
        }
        let want = limit.min(cands.len());
        if ids.len() != want {
            return Err(format!(
                "{call}\n  adapter took {} runs, the model allows {want}; candidates {cands:?}",
                ids.len()
            ));
        }
        for (cid, ckey) in &cands {
            if ids.contains(cid) {
                continue;
            }
            for (tid, tkey) in &cands {
                if ids.contains(tid) && tkey > ckey {
                    return Err(format!(
                        "{call}\n  adapter took {tid} {tkey:?} before the earlier {cid} {ckey:?}"
                    ));
                }
            }
        }
        for lease in &got {
            self.seen(&lease.run);
            let want_obs = self.model.run(lease.run.id).map(|r| self.model.view(r));
            if lease.worker != worker
                || lease.until.0.as_millisecond() != now + i64::try_from(ttl_s).unwrap_or(0) * 1000
            {
                return Err(format!(
                    "{call}\n  lease {lease:?} has the wrong worker or end"
                ));
            }
            if want_obs.as_ref() != Some(&RunObs::of(&lease.run)) {
                return Err(format!(
                    "{call}\n  claimed record {:?} differs from the model's {want_obs:?}",
                    RunObs::of(&lease.run)
                ));
            }
        }
        self.model.claim_take(&ids, &worker, scope, now, ttl_s);
        self.violations_to_err()
    }

    /// A `claim_due` failed on purpose (ADR 0095, T3). If it was performed (a lost acknowledgement)
    /// the runs it leased are found by their headers, checked against what a claim may take, and
    /// given to the model; then every run is compared with the model.
    #[allow(clippy::too_many_arguments)] // one claim, described by its parts
    async fn lost_claim(
        &mut self,
        worker: &str,
        scope: ClaimScope,
        now: Ms,
        ttl_s: u64,
        limit: usize,
        cands: &[(RunId, crate::model::SchedKey)],
    ) -> Result<(), String> {
        let strike = self.strike()?;
        if strike.mode != FaultMode::Before {
            let until = now + i64::try_from(ttl_s).unwrap_or(0) * 1000;
            let mut taken = Vec::new();
            for id in self.model.order.clone() {
                let header = self
                    .store
                    .run_header(id)
                    .await
                    .map_err(|e| format!("reading the header of {id} after {strike:?}: {e}"))?;
                let lease = header
                    .and_then(|h| h.lease_until)
                    .map(|t| t.0.as_millisecond());
                if lease == Some(until) && self.model.lease_of(id) != lease {
                    taken.push(id);
                }
            }
            let want = limit.min(cands.len());
            // A claim cut on the wire may not have been performed at all: no run leased is then the
            // state before.
            let not_performed = strike.mode == FaultMode::Wire && taken.is_empty();
            // A claim cut on the wire may also have leased only some of the runs it would have taken: a store whose claim is
            // one command per run (MongoDB) is cut between two of them. Each run is leased or not, never half-written, and
            // the lease of one the caller never heard of runs out; so a part of the claim is a state the model allows.
            let wrong_count = if strike.mode == FaultMode::Wire {
                taken.len() > want
            } else {
                taken.len() != want
            };
            if !not_performed
                && (wrong_count || taken.iter().any(|t| !cands.iter().any(|(c, _)| c == t)))
            {
                return Err(format!(
                    "{strike:?}: the claim whose acknowledgement was lost leased {taken:?}; \
                     it may take {want} of the candidates {cands:?}"
                ));
            }
            if not_performed {
                self.landed.0 += 1;
            } else {
                if strike.mode == FaultMode::Wire {
                    self.landed.1 += 1;
                }
                self.model.claim_take(&taken, worker, scope, now, ttl_s);
            }
        }
        self.check_runs()
            .await
            .map_err(|e| format!("right after {strike:?}, before any retry: {e}"))
    }

    async fn push_claim(
        &mut self,
        agents: Vec<String>,
        worker: String,
        now: Ms,
        ttl_s: u64,
        limit: usize,
    ) -> Result<(), String> {
        let cands = self.model.push_claim_candidates(&agents, now);
        let got = match self
            .store
            .push_claim_due(&agents, &worker, ts(now), dur(ttl_s), limit)
            .await
        {
            Ok(got) => got,
            Err(e) if is_injected(&e) => {
                let strike = self.strike()?;
                let mut now = now;
                if strike.mode != FaultMode::Before {
                    // The lease of a push configuration cannot be read back, so the model cannot
                    // be told which were leased. The clock of the case moves past the longest
                    // ttl instead: whatever was leased has run out, for the store and the model.
                    self.model.now += 61_000;
                    now += 61_000;
                }
                self.check_runs()
                    .await
                    .map_err(|e| format!("right after {strike:?}, before any retry: {e}"))?;
                return Box::pin(self.push_claim(agents, worker, now, ttl_s, limit)).await;
            }
            Err(e) => return Err(format!("push_claim_due failed: {e}")),
        };
        let call = format!(
            "PushClaim {{ agents: {agents:?}, worker: {worker}, now: {now}, ttl_s: {ttl_s}, limit: {limit} }}"
        );
        let keys: Vec<(RunId, String)> = got.iter().map(|r| (r.run, r.id.clone())).collect();
        let mut seen = std::collections::BTreeSet::new();
        for k in &keys {
            if !seen.insert(k.clone()) || !cands.iter().any(|(c, _)| c == k) {
                return Err(format!(
                    "{call}\n  adapter took {k:?}, not claimable or twice; candidates {cands:?}"
                ));
            }
        }
        let want = limit.min(cands.len());
        if keys.len() != want {
            return Err(format!(
                "{call}\n  adapter took {} configs, the model allows {want}; candidates {cands:?}",
                keys.len()
            ));
        }
        for (ck, ckey) in &cands {
            if keys.contains(ck) {
                continue;
            }
            for (tk, tkey) in &cands {
                if keys.contains(tk) && tkey > ckey {
                    return Err(format!(
                        "{call}\n  adapter took {tk:?} {tkey:?} before the earlier {ck:?} {ckey:?}"
                    ));
                }
            }
        }
        for r in &got {
            let want_obs = self.model.push_view(r.run, &r.id);
            let have = PushObs::of(r, self.model.base);
            if want_obs.as_ref() != Some(&have) {
                return Err(format!(
                    "{call}\n  claimed config {have:?} differs from the model's {want_obs:?}"
                ));
            }
        }
        self.model.push_claim_take(&keys, &worker, now, ttl_s);
        Ok(())
    }

    async fn step(&mut self, op: &Op) -> Result<(), String> {
        let result = self.step_inner(op).await;
        self.step_no += 1;
        result
    }

    async fn step_inner(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::Claim {
                agents,
                worker,
                pinned,
                busy,
                ttl,
                limit,
            } => {
                let agents = self.agents_of(*agents);
                let now = self.clock(*worker);
                let worker = self.worker(*worker);
                let busy = busy.iter().map(|b| self.pick(*b)).collect();
                let scope = if *pinned {
                    ClaimScope::Pinned
                } else {
                    ClaimScope::Any
                };
                self.claim(
                    agents,
                    worker,
                    scope,
                    busy,
                    now,
                    [1, 10, 60][usize::from(ttl % 3)],
                    [1, 2, 100][usize::from(limit % 3)],
                )
                .await
            }
            Op::PushClaim {
                agents,
                worker,
                ttl,
                limit,
            } => {
                let agents = self.agents_of(*agents);
                let now = self.clock(*worker);
                let worker = self.worker(*worker);
                self.push_claim(
                    agents,
                    worker,
                    now,
                    [1, 10, 60][usize::from(ttl % 3)],
                    [1, 2, 100][usize::from(limit % 3)],
                )
                .await
            }
            other => match self.resolve(other) {
                Some(call) => self.compare(&call).await,
                None => Ok(()),
            },
        }
    }

    /// Every run the case made, read back whole (the run, its header and lease, its journal, its
    /// push configurations, every body generation the model knows) and compared with the model.
    /// A fault sweep calls it right after a fault: a state that is neither the one before nor the
    /// one after, such as a head without its body, shows here.
    async fn check_runs(&mut self) -> Result<(), String> {
        let ids: Vec<RunId> = self.model.runs().map(|r| r.id).collect();
        for id in ids {
            let mut calls = vec![
                Call::Load(id),
                Call::Header(id),
                Call::Until(id),
                Call::JournalList(id),
                Call::PushList(id),
            ];
            if self.model.caps.bodies {
                calls.extend(
                    self.model
                        .known_generations(id)
                        .into_iter()
                        .map(|g| Call::BodyList(id, g)),
                );
            }
            for call in calls {
                self.compare_raw(&call).await?;
            }
        }
        for gone in self.purged.clone() {
            self.compare_raw(&Call::Load(gone)).await?;
        }
        Ok(())
    }

    /// Everything observable, for every run the case made, compared at the end.
    async fn final_state(&mut self, mode: Mode) -> Result<(), String> {
        self.check_runs()
            .await
            .map_err(|e| format!("final state: {e}"))?;
        for agent in 0..2 {
            for statuses in 0..6 {
                let q = self.query(agent, 0, statuses);
                self.compare(&Call::Count(q.clone()))
                    .await
                    .map_err(|e| format!("final state: {e}"))?;
                self.compare(&Call::List(q))
                    .await
                    .map_err(|e| format!("final state: {e}"))?;
            }
        }
        if mode == Mode::Sweep && self.model.caps.blobs {
            for id in self.model.blob_ids() {
                self.compare(&Call::GetBlob(id))
                    .await
                    .map_err(|e| format!("final state: {e}"))?;
            }
        }
        Ok(())
    }
}

/// Run one sequence against `store`; the first divergence is the failure.
async fn run_case(
    store: &DynStore,
    caps: Caps,
    mode: Mode,
    seed: u64,
    ops: &[Op],
    skew: &Skew,
) -> Result<(), Failure> {
    let mut exec = Exec::new_at(store.clone(), caps, seed, skew.model_ahead());
    exec.skew = skew.clone();
    if mode == Mode::Sweep {
        // The sweeps are global: start from a database with no unreferenced blob of anyone's.
        let far = ts(exec.cut);
        store.purge_blobs(far).await.map_err(|e| Failure {
            step: 0,
            message: format!("the initial sweep failed: {e}"),
        })?;
    }
    for (i, op) in ops.iter().enumerate() {
        exec.step(op).await.map_err(|message| Failure {
            step: i,
            message: format!("step {i} {op:?}: {message}"),
        })?;
    }
    exec.final_state(mode).await.map_err(|message| Failure {
        step: ops.len(),
        message,
    })
}

// ---- the driver ----

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The proptest runner a seed names: a pure function of the seed.
fn runner_for(seed: u64) -> TestRunner {
    let mut bytes = [0_u8; 32];
    for (n, chunk) in bytes.chunks_mut(8).enumerate() {
        chunk.copy_from_slice(&splitmix(seed.wrapping_add(n as u64)).to_le_bytes());
    }
    TestRunner::new_with_rng(
        Config {
            failure_persistence: None,
            ..Config::default()
        },
        TestRng::from_seed(RngAlgorithm::ChaCha, &bytes),
    )
}

/// The sequence the seed names, of `min_ops` to `max_ops` operations.
fn sequence(mode: Mode, caps: Caps, seed: u64, min_ops: usize, max_ops: usize) -> Vec<Op> {
    let strategy = proptest::collection::vec(op_strategy(mode, caps), min_ops..=max_ops);
    strategy
        .new_tree(&mut runner_for(seed))
        .expect("a sequence")
        .current()
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok())
}

/// The seed of case `i`: case 0 uses the base seed itself, so a printed seed replays as case 0.
fn case_seed(base: u64, i: u64) -> u64 {
    if i == 0 {
        base
    } else {
        splitmix(base.wrapping_add(i))
    }
}

/// Run the property: `ADAM_TEST_CASES` sequences (default 32) of up to `ADAM_TEST_MAX_OPS`
/// operations (default 20), from `ADAM_TEST_SEED` (default 1; `random` takes the clock). Panics on the first
/// divergence with the shrunk sequence and the replay line.
///
/// # Panics
///
/// When the adapter and the model disagree.
pub async fn run(store: DynStore, caps: Caps, mode: Mode, test_name: &str) {
    let cases = env_u64("ADAM_TEST_CASES").unwrap_or(32);
    run_cases(store, caps, mode, test_name, &Skew::none(), cases).await;
}

/// [`run`] with the three workers' clocks set by `skew` (ADR 0095, T3): a claim or a renewal by
/// worker `n` passes the model's instant moved by that worker's offset. The model takes the
/// instant as an argument, as the contract does (0082), so what must hold is what always holds:
/// no lost write, no double apply, one open run, a refused write changes nothing, and a lease
/// that is free for the caller's clock is taken whoever else thinks it is held.
///
/// # Panics
///
/// When the adapter and the model disagree.
///
/// Its sequences are `ADAM_TEST_SKEW_CASES`, else `ADAM_TEST_CASES` up to [`MAX_SKEW_CASES`]: the
/// suite runs six profiles, so the main job's 4096 cases each would cost six property runs.
pub async fn run_skewed(store: DynStore, caps: Caps, mode: Mode, test_name: &str, skew: &Skew) {
    let cases = env_u64("ADAM_TEST_SKEW_CASES")
        .unwrap_or_else(|| env_u64("ADAM_TEST_CASES").unwrap_or(32).min(MAX_SKEW_CASES));
    run_cases(store, caps, mode, test_name, skew, cases).await;
}

/// Run one fixed sequence of operations against the model and the adapter: a regression case that
/// does not depend on the seed machinery (the generator may change; the sequence does not).
///
/// # Panics
///
/// When the adapter and the model disagree.
pub async fn run_fixed(store: DynStore, caps: Caps, mode: Mode, name: &str, ops: &[Op]) {
    store.migrate().await.expect("migrate");
    if let Err(f) = run_case(&store, caps, mode, 1, ops, &Skew::none()).await {
        panic!(
            "{name}: the adapter disagrees with the model\n{}",
            f.message
        );
    }
}

/// The shrunk sequence of seed 12795008526200240615 (CI, `main` 966e7c81): a body written, a
/// compaction to a new generation, a collection of every other generation, then the first
/// write resent. The model keeps the generation the collection spared; the resend of a commit that
/// lost its compare-and-swap must not bring back a row of the generation it named.
#[must_use]
pub fn body_gc_then_retry() -> Vec<Op> {
    let commit = |run, ver, body| Op::Commit {
        run,
        ver,
        status: 0,
        wake: None,
        state: 0,
        keyed: false,
        blobs: vec![],
        body,
    };
    vec![
        commit(0, 0, None),
        Op::Create {
            reuse: None,
            agent: 0,
            conv: None,
            status: 0,
            wake: None,
            parent: None,
            state: 0,
        },
        commit(0, 0, None),
        commit(2, 0, Some((false, 0))),
        commit(0, 4, Some((false, 0))),
        commit(0, 0, Some((true, 0))),
        Op::GcBody(0, 0, true),
        Op::Retry(13),
    ]
}

/// The shrunk sequence of seed 2222926745299954791 (CI `stronger`, MongoDB, `main` 56c96529): a
/// pinned claim by one worker, then a pinned claim by another after the first lease ran out. The
/// store adopts the run (ADR 0076's neighbour, `ClaimScope::Pinned`: an owner whose lease ended has
/// lost the run, and the claimant becomes its owner); the model once let only the owner take it.
/// The sequence here adds an `Advance` so the lease has ended without a skewed clock, then checks
/// that the first worker no longer gets the run while the adopter holds or has released it.
#[must_use]
pub fn pinned_adoption_after_a_lapsed_lease() -> Vec<Op> {
    let create = || Op::Create {
        reuse: None,
        agent: 0,
        conv: None,
        status: 0,
        wake: None,
        parent: None,
        state: 0,
    };
    let claim = |worker| Op::Claim {
        agents: 0,
        worker,
        pinned: true,
        busy: vec![],
        ttl: 0,
        limit: 0,
    };
    vec![
        create(),
        create(),
        claim(1),
        Op::Advance(1),
        claim(0),
        claim(1),
        Op::Release(0, 0),
        Op::Release(1, 0),
        claim(1),
        claim(0),
    ]
}

/// The most sequences a skew profile runs unless `ADAM_TEST_SKEW_CASES` asks for more: a quarter
/// of the main job's 4096 (each skew mutation of T3a was caught at 256).
pub const MAX_SKEW_CASES: u64 = 1024;

async fn run_cases(
    store: DynStore,
    caps: Caps,
    mode: Mode,
    test_name: &str,
    skew: &Skew,
    cases: u64,
) {
    store.migrate().await.expect("migrate");
    let max_ops = usize::try_from(env_u64("ADAM_TEST_MAX_OPS").unwrap_or(20))
        .unwrap_or(20)
        .max(1);
    // Fixed unless asked: a default run is the same run everywhere. `ADAM_TEST_SEED=random` takes
    // the clock (what the main job passes, so each run explores new sequences).
    let base = match std::env::var("ADAM_TEST_SEED").ok().as_deref() {
        Some("random") => splitmix(
            u64::try_from(wall_now().0.as_nanosecond() & i128::from(u64::MAX)).unwrap_or(1),
        ),
        _ => env_u64("ADAM_TEST_SEED").unwrap_or(1),
    };
    let started = std::time::Instant::now();
    eprintln!(
        "store_properties {test_name}: seed={base} cases={cases} max_ops={max_ops} mode={mode:?} clocks={} caps={caps:?}",
        skew.name()
    );
    let strategy = proptest::collection::vec(op_strategy(mode, caps), 1..=max_ops);
    let mut applied = 0_usize;
    for i in 0..cases {
        let seed = case_seed(base, i);
        let mut runner = runner_for(seed);
        let mut tree = strategy.new_tree(&mut runner).expect("a sequence");
        let original = tree.current();
        applied += original.len();
        let Err(first) = run_case(&store, caps, mode, seed, &original, skew).await else {
            continue;
        };
        // Shrink: keep simplifying while it still fails, step back when it stops failing.
        let (mut best, mut failure) = (original.clone(), first);
        let mut budget = 300_u32;
        'shrink: while budget > 0 && tree.simplify() {
            loop {
                budget = budget.saturating_sub(1);
                let current = tree.current();
                match run_case(&store, caps, mode, seed, &current, skew).await {
                    Err(f) => {
                        best = current;
                        failure = f;
                        continue 'shrink;
                    }
                    Ok(()) => {
                        if budget == 0 || !tree.complicate() {
                            break 'shrink;
                        }
                    }
                }
            }
        }
        let listing: String = best
            .iter()
            .enumerate()
            .map(|(n, op)| format!("  {n:>3}: {op:?}\n"))
            .collect();
        panic!(
            "the adapter disagrees with the model\n\
             seed: {seed} (case {i} of base seed {base}), max_ops {max_ops}, clocks {}\n\
             replay: ADAM_TEST_SEED={seed} ADAM_TEST_CASES=1 ADAM_TEST_MAX_OPS={max_ops} cargo nextest run --features stronger {test_name}\n\
             original sequence: {} operations; shrunk to {} (failing step {}):\n{listing}\n{}",
            skew.name(),
            original.len(),
            best.len(),
            failure.step,
            failure.message
        );
    }
    eprintln!(
        "store_properties {test_name}: {cases} cases, {applied} operations, no divergence, {:.1?}",
        started.elapsed()
    );
}

/// Whether a store may be given [`store_properties!`](crate::store_properties): it must say what it keeps.
pub fn caps_of(store: &DynStore, worker_leases: bool) -> Caps {
    Caps {
        bodies: store.keeps_bodies(),
        blobs: store.keeps_blobs(),
        worker_leases,
    }
}

/// Generate the two properties of a store: the main one and the sweep one.
///
/// `$make` is the same `async fn() -> Option<DynStore>` the conformance macros take (`None`
/// skips, or fails under `ADAM_TEST_REQUIRE_DB=1`). `release_worker_leases = true` only for a store
/// that implements `Store::release_worker_leases` (the default does nothing).
///
/// The sweep test's name carries `purge`, which puts it in the single-thread nextest group of
/// the global sweeps (`.config/nextest.toml`).
#[macro_export]
macro_rules! store_properties {
    ($make:path) => {
        $crate::store_properties!($make, release_worker_leases = false);
    };
    ($make:path, release_worker_leases = $leases:expr) => {
        #[tokio::test]
        async fn store_agrees_with_the_model() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            $crate::properties::run(
                store,
                caps,
                $crate::properties::Mode::Main,
                "store_agrees_with_the_model",
            )
            .await;
        }

        #[tokio::test]
        async fn store_agrees_with_the_model_on_a_body_collected_then_retried() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            $crate::properties::run_fixed(
                store,
                caps,
                $crate::properties::Mode::Main,
                "store_agrees_with_the_model_on_a_body_collected_then_retried",
                &$crate::properties::body_gc_then_retry(),
            )
            .await;
        }

        #[tokio::test]
        async fn store_agrees_with_the_model_on_a_pinned_adoption_after_a_lapsed_lease() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            $crate::properties::run_fixed(
                store,
                caps,
                $crate::properties::Mode::Main,
                "store_agrees_with_the_model_on_a_pinned_adoption_after_a_lapsed_lease",
                &$crate::properties::pinned_adoption_after_a_lapsed_lease(),
            )
            .await;
        }

        #[tokio::test]
        async fn store_agrees_with_the_model_across_purge_and_blobs() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            let _turn = $crate::properties::sweep_lock().await;
            $crate::properties::run(
                store,
                caps,
                $crate::properties::Mode::Sweep,
                "store_agrees_with_the_model_across_purge_and_blobs",
            )
            .await;
        }
    };
}

/// Generate the fault and clock-skew cases of a store (ADR 0095, T3a).
///
/// `$make` and `release_worker_leases` are as for [`store_properties!`]. Ten tests:
///
/// * `store_survives_every_fault` and `store_survives_every_fault_across_purge_and_blobs`: the
///   [fault sweep](crate::properties::faults), a fault at every store call of a scripted run in
///   both modes, with the state compared with the model after each. The second adds blobs and the
///   two sweeps, so its name carries `purge` (the nextest group of the global sweeps).
/// * `store_agrees_with_the_model_with_<profile>_clocks`, six of them: the property again, with the
///   workers' clocks set by a [`Skew`] profile.
/// * the two deterministic [skew cases](crate::properties::skew).
#[macro_export]
macro_rules! store_faults {
    ($make:path) => {
        $crate::store_faults!($make, release_worker_leases = false);
    };
    ($make:path, release_worker_leases = $leases:expr) => {
        #[tokio::test]
        async fn store_survives_every_fault() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            $crate::properties::faults::run(
                store,
                caps,
                $crate::properties::Mode::Main,
                "store_survives_every_fault",
            )
            .await;
        }

        #[tokio::test]
        async fn store_survives_every_fault_across_purge_and_blobs() {
            let Some(store) = $make().await else { return };
            let caps = $crate::properties::caps_of(&store, $leases);
            let _turn = $crate::properties::sweep_lock().await;
            $crate::properties::faults::run(
                store,
                caps,
                $crate::properties::Mode::Sweep,
                "store_survives_every_fault_across_purge_and_blobs",
            )
            .await;
        }

        $crate::store_faults!(@skew $make, $leases;
            store_agrees_with_the_model_with_equal_clocks = "equal",
            store_agrees_with_the_model_with_ahead_clocks = "ahead",
            store_agrees_with_the_model_with_behind_clocks = "behind",
            store_agrees_with_the_model_with_spread_clocks = "spread",
            store_agrees_with_the_model_after_a_step_back_of_two_ttl = "a_step_back_of_two_ttl",
            store_agrees_with_the_model_after_a_jump_back_of_an_hour = "a_jump_back_of_an_hour",
        );

        $crate::store_faults!(@cases $make;
            a_fast_clock_takes_a_lease_early_and_the_old_owner_is_refused,
            a_clock_that_jumps_back_loses_the_lease_to_a_right_clock,
        );
    };
    (@skew $make:path, $leases:expr; $($name:ident = $profile:literal),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $name() {
                let Some(store) = $make().await else { return };
                let caps = $crate::properties::caps_of(&store, $leases);
                let skew = $crate::properties::Skew::named($profile).expect("a known clock profile");
                $crate::properties::run_skewed(
                    store,
                    caps,
                    $crate::properties::Mode::Main,
                    stringify!($name),
                    &skew,
                )
                .await;
            }
        )*
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(store) = $make().await else {
                    $crate::skipped(&format!("{}: store not configured", stringify!($case)));
                    return;
                };
                store.migrate().await.expect("migrate");
                $crate::properties::skew::$case(store).await;
            }
        )*
    };
}

/// The in-process lock of the sweep property (the libtest path; nextest uses its group).
pub async fn sweep_lock() -> tokio::sync::MutexGuard<'static, ()> {
    crate::BLOB_SUITE.lock().await
}

/// Generate one test per concurrency case of [`races`](crate::races) (ADR 0095, slice T2).
///
/// `$make` is an `async fn() -> Option<`[`Stores`](crate::races::Stores)`>`: two handles over one
/// database, built with a **small pool** (4 connections against 32 workers), and `None` skips the suite
/// (or fails under `ADAM_TEST_REQUIRE_DB=1`). Case names that carry `purge` sweep blobs and fall in
/// the nextest group of the global sweeps.
#[macro_export]
macro_rules! store_races {
    ($make:path) => {
        $crate::store_races!(@cases $make;
            commits_have_one_winner_per_version, no_lost_write, a_write_key_retry_lands_once,
            a_replay_overlapping_its_original_applies_once, a_loser_leaves_no_body_rows,
            a_loser_leaves_no_blob_reference_purge, a_shared_digest_survives_refusals_purge,
            a_claim_never_hands_a_run_to_two_workers, a_pinned_run_has_one_owner,
            a_lease_has_one_holder, a_busy_conversation_admits_one_open_run,
            the_journal_keeps_one_entry_per_key,
            the_journal_and_a_purge_race_leave_no_orphan_purge,
            a_push_claim_is_exclusive, push_commits_have_one_winner,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
            async fn $case() {
                let Some(stores) = $make().await else {
                    $crate::skipped(&format!("{}: store not configured", stringify!($case)));
                    return;
                };
                stores.migrate().await;
                $crate::races::$case(stores, $crate::races::Load::from_env()).await;
            }
        )*
    };
}
