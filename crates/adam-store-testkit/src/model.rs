//! The reference model of the [`Store`](adam_core::Store) contract (ADR 0095, T1).
//!
//! A few hundred lines of plain Rust, built from the **documentation of the trait** and the
//! decisions it cites (0055 bodies, 0082 and 0094 the caller's clock and the write key), and **not**
//! from `MemoryStore`, which is an adapter under test like the others. It holds the observable state
//! of a store in `BTreeMap`s and answers each operation with what the contract says: the value or
//! the refusal, with the documented payload of the refusal (`Conflict { expected, actual }`, ...).
//!
//! Time is an argument of the contract (`claim_due(.., now, ttl, ..)`), so the model has its own
//! clock, `now`, which a sequence moves with an `Advance` step. The *wall* clock still stamps
//! `created_at`, `updated_at` and an unscheduled run's `sched_at`; the model never reads it. It
//! starts its clock an hour **after** the wall clock, so every wall stamp is earlier than every
//! model instant, and a run that is due "at once" is due at any model time.
//!
//! What the model leaves open on purpose, because the trait does not say (each is a question in the
//! agent page of ADR 0095): which of several runs with the same wall-clock `sched_at` a claim
//! takes first, and the lease of a run that is not open.

use std::collections::{BTreeMap, BTreeSet};

use adam_core::{
    BlobId, ClaimScope, ConversationScope, JournalEntry, NewPushConfig, NewRun, PushProgress,
    PushRecord, PushState, RunHeader, RunId, RunQuery, RunRecord, RunStatus, RunUpdate, StoreError,
    WriteKey,
};
use serde_json::Value;
use uuid::Uuid;

/// Milliseconds since the Unix epoch: the precision every adapter keeps.
pub type Ms = i64;

/// What an adapter offers beyond the required methods, so the model knows what to expect.
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    /// `Store::keeps_bodies`: heads and transcripts.
    pub bodies: bool,
    /// `Store::keeps_blobs`.
    pub blobs: bool,
    /// Whether `release_worker_leases` is implemented (the default does nothing).
    pub worker_leases: bool,
}

/// A refusal, as the trait documents it: the variant and the payload the documentation names.
/// A backend failure is its class: the model never expects one, so any is a divergence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    AlreadyExists(RunId),
    NotFound(RunId),
    Conflict {
        run: RunId,
        expected: u64,
        actual: u64,
    },
    Busy {
        agent: String,
        conversation: String,
    },
    NonDeterminism {
        run: RunId,
        seq: u64,
        recorded: String,
        requested: String,
    },
    Invalid,
    /// A fault of a [`FaultyStore`](crate::fault::FaultyStore): the call failed on purpose. The
    /// model never expects one; the fault sweep (ADR 0095, T3) recognises it and recovers.
    Injected,
    Other(String),
}

impl Fail {
    pub fn of(error: &StoreError) -> Self {
        if crate::fault::is_injected(error) {
            return Self::Injected;
        }
        match error {
            StoreError::AlreadyExists(id) => Self::AlreadyExists(*id),
            StoreError::NotFound(id) => Self::NotFound(*id),
            StoreError::Conflict {
                run,
                expected,
                actual,
            } => Self::Conflict {
                run: *run,
                expected: *expected,
                actual: *actual,
            },
            StoreError::ConversationBusy {
                agent,
                conversation_id,
            } => Self::Busy {
                agent: agent.clone(),
                conversation: conversation_id.clone(),
            },
            StoreError::NonDeterminism {
                run,
                seq,
                recorded,
                requested,
            } => Self::NonDeterminism {
                run: *run,
                seq: *seq,
                recorded: recorded.clone(),
                requested: requested.clone(),
            },
            StoreError::InvalidInput(_) => Self::Invalid,
            other => Self::Other(format!("{other}")),
        }
    }
}

/// A run as an observer sees it (no `created_at` / `updated_at`: the wall clock stamps those).
#[derive(Clone, Debug, PartialEq)]
pub struct RunObs {
    pub id: RunId,
    pub agent: String,
    pub conversation: Option<String>,
    pub parent: Option<RunId>,
    pub status: RunStatus,
    pub state: Value,
    pub wake_at: Option<Ms>,
    pub version: u64,
}

impl RunObs {
    pub fn of(rec: &RunRecord) -> Self {
        Self {
            id: rec.id,
            agent: rec.agent.clone(),
            conversation: rec.conversation_id.clone(),
            parent: rec.parent_id,
            status: rec.status,
            state: rec.state.clone(),
            wake_at: rec.wake_at.map(|t| t.0.as_millisecond()),
            version: rec.version,
        }
    }
}

/// A run's header (no state, no wall stamps) with its lease.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderObs {
    pub id: RunId,
    pub agent: String,
    pub conversation: Option<String>,
    pub parent: Option<RunId>,
    pub status: RunStatus,
    pub wake_at: Option<Ms>,
    pub version: u64,
    pub lease_until: Option<Ms>,
}

impl HeaderObs {
    pub fn of(h: &RunHeader) -> Self {
        Self {
            id: h.id,
            agent: h.agent.clone(),
            conversation: h.conversation_id.clone(),
            parent: h.parent_id,
            status: h.status,
            wake_at: h.wake_at.map(|t| t.0.as_millisecond()),
            version: h.version,
            lease_until: h.lease_until.map(|t| t.0.as_millisecond()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JournalObs {
    pub seq: u64,
    pub name: String,
    pub ok: bool,
    pub payload: Value,
    pub signature: Option<String>,
}

impl JournalObs {
    pub fn of(e: &JournalEntry) -> Self {
        Self {
            seq: e.seq,
            name: e.name.clone(),
            ok: e.ok,
            payload: e.payload.clone(),
            signature: e.signature.clone(),
        }
    }
}

/// A push configuration. `next_attempt_at` is `None` for "due at once" (a wall-clock stamp), and
/// a model instant after a progress write.
#[derive(Clone, Debug, PartialEq)]
pub struct PushObs {
    pub run: RunId,
    pub id: String,
    pub agent: String,
    pub owner: String,
    pub config: Value,
    pub cursor: Value,
    pub state: PushState,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub next_attempt: Option<Ms>,
    pub version: u64,
}

impl PushObs {
    /// `base` is the model's start: an adapter stamp earlier than `base - 30 min` is wall time.
    pub fn of(r: &PushRecord, base: Ms) -> Self {
        let next = r.next_attempt_at.0.as_millisecond();
        Self {
            run: r.run,
            id: r.id.clone(),
            agent: r.agent.clone(),
            owner: r.owner.clone(),
            config: r.config.clone(),
            cursor: r.cursor.clone(),
            state: r.state,
            attempts: r.attempts,
            last_error: r.last_error.clone(),
            next_attempt: (next >= base - 1_800_000).then_some(next),
            version: r.version,
        }
    }
}

/// Everything a call can answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Obs {
    Unit,
    Bool(bool),
    Count(u64),
    Rec(RunObs),
    Run(Option<RunObs>),
    Runs(Vec<RunObs>),
    Header(Option<HeaderObs>),
    Journal(Option<JournalObs>),
    JournalAll(Vec<JournalObs>),
    Until(Option<Ms>),
    Push(PushObs),
    PushAll(Vec<PushObs>),
    Rows(Vec<(u32, Value)>),
    Blob(Option<Vec<u8>>),
}

/// A call with every argument resolved: what both the model and the adapter are given.
#[derive(Clone, Debug)]
pub enum Call {
    Create(NewRun),
    Commit {
        id: RunId,
        expected: u64,
        update: RunUpdate,
    },
    Load(RunId),
    Head(RunId),
    Header(RunId),
    Until(RunId),
    Open {
        agent: String,
        conversation: String,
    },
    JournalPut(RunId, JournalEntry),
    JournalGet(RunId, u64),
    JournalList(RunId),
    Claim {
        agents: Vec<String>,
        worker: String,
        scope: ClaimScope,
        busy: Vec<RunId>,
        now: Ms,
        ttl_s: u64,
        limit: usize,
    },
    Renew {
        id: RunId,
        worker: String,
        now: Ms,
        ttl_s: u64,
    },
    Release(RunId, String),
    ReleaseWorker(String),
    Count(RunQuery),
    List(RunQuery),
    PushPut(NewPushConfig),
    PushList(RunId),
    PushDelete(RunId, String),
    PushClaim {
        agents: Vec<String>,
        worker: String,
        now: Ms,
        ttl_s: u64,
        limit: usize,
    },
    PushCommit {
        run: RunId,
        id: String,
        expected: u64,
        progress: PushProgress,
    },
    BodyList(RunId, Uuid),
    GcBody {
        run: RunId,
        keep: Uuid,
        far: bool,
    },
    PutBlob(BlobId, Vec<u8>),
    GetBlob(BlobId),
    BlobStored(BlobId),
    PurgeBlobs {
        far: bool,
    },
    PurgeFinished {
        agent: String,
        far: bool,
    },
}

#[derive(Clone, Debug)]
struct MJournal {
    name: String,
    ok: bool,
    payload: Value,
    signature: Option<String>,
}

#[derive(Clone, Debug)]
struct MPush {
    agent: String,
    owner: String,
    config: Value,
    cursor: Value,
    state: PushState,
    attempts: u32,
    last_error: Option<String>,
    next_attempt: Option<Ms>,
    version: u64,
    lease: Option<(String, Ms)>,
}

#[derive(Clone, Debug)]
pub struct MRun {
    pub id: RunId,
    pub agent: String,
    pub conversation: Option<String>,
    parent: Option<RunId>,
    pub status: RunStatus,
    state: Value,
    wake_at: Option<Ms>,
    pub version: u64,
    last_key: Option<String>,
    lease: Option<(String, Ms)>,
    owner: Option<String>,
    head: Option<(Value, u64)>,
    pub generation: Option<Uuid>,
    rows: BTreeMap<Uuid, Vec<Value>>,
    blobs: BTreeSet<BlobId>,
    journal: BTreeMap<u64, MJournal>,
    push: BTreeMap<String, MPush>,
    created: Option<Ms>,
    updated: Option<Ms>,
}

/// How a claim orders its candidates: runs with no wake time are stamped by the wall clock (earlier
/// than any model instant, and unordered among themselves as far as the model can tell); the rest
/// by their wake time.
pub type SchedKey = (u8, Ms);

#[derive(Clone, Debug)]
pub struct Model {
    pub caps: Caps,
    /// The start of the model's clock: the wall clock plus an hour.
    pub base: Ms,
    pub now: Ms,
    runs: BTreeMap<RunId, MRun>,
    /// The ids in creation order (a sequence names a run by its index here).
    pub order: Vec<RunId>,
    blobs: BTreeMap<BlobId, Vec<u8>>,
}

impl Model {
    pub fn new(caps: Caps, base: Ms) -> Self {
        Self {
            caps,
            base,
            now: base,
            runs: BTreeMap::new(),
            order: Vec::new(),
            blobs: BTreeMap::new(),
        }
    }

    pub fn run(&self, id: RunId) -> Option<&MRun> {
        self.runs.get(&id)
    }

    pub fn runs(&self) -> impl Iterator<Item = &MRun> {
        self.runs.values()
    }

    pub fn blob_ids(&self) -> Vec<BlobId> {
        self.blobs.keys().cloned().collect()
    }

    pub fn known_generations(&self, id: RunId) -> Vec<Uuid> {
        self.runs
            .get(&id)
            .map(|r| r.rows.keys().copied().collect())
            .unwrap_or_default()
    }

    pub fn journal_seqs(&self, id: RunId) -> Vec<u64> {
        self.runs
            .get(&id)
            .map(|r| r.journal.keys().copied().collect())
            .unwrap_or_default()
    }

    pub fn blob_bytes(&self, id: &BlobId) -> Option<&Vec<u8>> {
        self.blobs.get(id)
    }

    /// The document a read answers: the head when it is current, or when the run is a tombstone
    /// whose head is behind (ADR 0055); the stored state otherwise.
    fn served(&self, run: &MRun) -> Value {
        if self.caps.bodies
            && let Some((head, head_version)) = &run.head
            && (*head_version == run.version || run.state.is_null())
        {
            return head.clone();
        }
        run.state.clone()
    }

    pub fn view(&self, run: &MRun) -> RunObs {
        RunObs {
            id: run.id,
            agent: run.agent.clone(),
            conversation: run.conversation.clone(),
            parent: run.parent,
            status: run.status,
            state: self.served(run),
            wake_at: run.wake_at,
            version: run.version,
        }
    }

    /// The record a write answers: no state.
    fn echo(run: &MRun) -> RunObs {
        RunObs {
            id: run.id,
            agent: run.agent.clone(),
            conversation: run.conversation.clone(),
            parent: run.parent,
            status: run.status,
            state: Value::Null,
            wake_at: run.wake_at,
            version: run.version,
        }
    }

    fn open_in_conversation(&self, agent: &str, conversation: &str) -> Option<&MRun> {
        self.runs.values().find(|r| {
            r.agent == agent
                && r.conversation.as_deref() == Some(conversation)
                && r.status.is_open()
        })
    }

    /// `sched_at` of a run, as an ordering key; `None` when it is never due on its own.
    fn sched(run: &MRun) -> Option<SchedKey> {
        match run.status {
            RunStatus::Runnable => Some(run.wake_at.map_or((0, 0), |w| (1, w))),
            RunStatus::Parked => run.wake_at.map(|w| (1, w)),
            RunStatus::Done | RunStatus::Failed => None,
        }
    }

    fn due(key: SchedKey, now: Ms) -> bool {
        key.0 == 0 || key.1 <= now
    }

    /// Wall stamps the adapter reported for a run: the creation time never changes and the update
    /// time never goes back.
    pub fn observe_times(&mut self, id: RunId, created: Ms, updated: Ms) -> Result<(), String> {
        let Some(run) = self.runs.get_mut(&id) else {
            return Ok(());
        };
        if updated < created {
            return Err(format!(
                "run {id}: updated_at {updated} is before created_at {created}"
            ));
        }
        if let Some(c) = run.created
            && c != created
        {
            return Err(format!("run {id}: created_at moved from {c} to {created}"));
        }
        if let Some(u) = run.updated
            && updated < u
        {
            return Err(format!(
                "run {id}: updated_at went back from {u} to {updated}"
            ));
        }
        run.created = Some(created);
        run.updated = Some(updated);
        Ok(())
    }

    // ---- the operations ----

    /// Apply a call that is not a claim; the answer is what the contract says.
    #[allow(clippy::too_many_lines)] // one arm per operation of the trait
    pub fn apply(&mut self, call: &Call) -> Result<Obs, Fail> {
        match call {
            Call::Create(new) => self.create(new),
            Call::Commit {
                id,
                expected,
                update,
            } => self.commit(*id, *expected, update),
            Call::Load(id) | Call::Head(id) => {
                Ok(Obs::Run(self.runs.get(id).map(|r| self.view(r))))
            }
            Call::Header(id) => Ok(Obs::Header(self.runs.get(id).map(|r| HeaderObs {
                id: r.id,
                agent: r.agent.clone(),
                conversation: r.conversation.clone(),
                parent: r.parent,
                status: r.status,
                wake_at: r.wake_at,
                version: r.version,
                lease_until: r.lease.as_ref().map(|l| l.1),
            }))),
            Call::Until(id) => Ok(Obs::Until(
                self.runs
                    .get(id)
                    .and_then(|r| r.lease.as_ref().map(|l| l.1)),
            )),
            Call::Open {
                agent,
                conversation,
            } => Ok(Obs::Run(
                self.open_in_conversation(agent, conversation)
                    .map(|r| self.view(r)),
            )),
            Call::JournalPut(id, entry) => self.journal_put(*id, entry),
            Call::JournalGet(id, seq) => {
                Ok(Obs::Journal(self.runs.get(id).and_then(|r| {
                    r.journal.get(seq).map(|e| journal_obs(*seq, e))
                })))
            }
            Call::JournalList(id) => Ok(Obs::JournalAll(
                self.runs
                    .get(id)
                    .map(|r| r.journal.iter().map(|(s, e)| journal_obs(*s, e)).collect())
                    .unwrap_or_default(),
            )),
            Call::Renew {
                id,
                worker,
                now,
                ttl_s,
            } => {
                let held = self.runs.get_mut(id).and_then(|r| {
                    r.lease
                        .as_mut()
                        .filter(|(holder, until)| holder == worker && *until > *now)
                });
                Ok(Obs::Bool(match held {
                    Some(lease) => {
                        lease.1 = now + secs_ms(*ttl_s);
                        true
                    }
                    None => false,
                }))
            }
            Call::Release(id, worker) => {
                if let Some(run) = self.runs.get_mut(id)
                    && run.lease.as_ref().is_some_and(|(w, _)| w == worker)
                {
                    run.lease = None;
                }
                Ok(Obs::Unit)
            }
            Call::ReleaseWorker(worker) => {
                if self.caps.worker_leases {
                    for run in self.runs.values_mut() {
                        if run.lease.as_ref().is_some_and(|(w, _)| w == worker) {
                            run.lease = None;
                        }
                    }
                }
                Ok(Obs::Unit)
            }
            Call::Count(query) => Ok(Obs::Count(self.select(query).len() as u64)),
            Call::List(query) => Ok(Obs::Runs(
                self.select(query)
                    .into_iter()
                    .map(|r| self.view(r))
                    .collect(),
            )),
            Call::PushPut(new) => self.push_put(new),
            Call::PushList(id) => Ok(Obs::PushAll(
                self.runs
                    .get(id)
                    .map(|r| r.push.iter().map(|(k, p)| push_obs(*id, k, p)).collect())
                    .unwrap_or_default(),
            )),
            Call::PushDelete(id, push) => Ok(Obs::Bool(
                self.runs
                    .get_mut(id)
                    .is_some_and(|r| r.push.remove(push).is_some()),
            )),
            Call::PushCommit {
                run,
                id,
                expected,
                progress,
            } => self.push_commit(*run, id, *expected, progress),
            Call::BodyList(id, generation) => Ok(Obs::Rows(
                self.runs
                    .get(id)
                    .filter(|_| self.caps.bodies)
                    .and_then(|r| r.rows.get(generation))
                    .map(|rows| {
                        rows.iter()
                            .enumerate()
                            .map(|(i, m)| (u32::try_from(i).unwrap_or(u32::MAX), m.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
            )),
            Call::GcBody { run, keep, far } => {
                let mut deleted = 0;
                if *far
                    && self.caps.bodies
                    && let Some(r) = self.runs.get_mut(run)
                {
                    // The generation the head names is never collected, whatever `keep` says.
                    let named = r
                        .head
                        .as_ref()
                        .and_then(|(head, _)| adam_core::head_body(head))
                        .map(|(generation, _)| generation);
                    r.rows.retain(|g, rows| {
                        if g == keep || Some(*g) == named {
                            true
                        } else {
                            deleted += rows.len() as u64;
                            false
                        }
                    });
                }
                Ok(Obs::Count(deleted))
            }
            Call::PutBlob(id, bytes) => {
                self.blobs
                    .entry(id.clone())
                    .or_insert_with(|| bytes.clone());
                Ok(Obs::Unit)
            }
            Call::GetBlob(id) => Ok(Obs::Blob(self.blobs.get(id).cloned())),
            Call::BlobStored(id) => Ok(Obs::Bool(self.blobs.contains_key(id))),
            Call::PurgeBlobs { far } => Ok(Obs::Count(if *far { self.sweep_blobs() } else { 0 })),
            Call::PurgeFinished { agent, far } => {
                if !*far {
                    return Ok(Obs::Count(0));
                }
                let gone: Vec<RunId> = self
                    .runs
                    .values()
                    .filter(|r| r.agent == *agent && r.status.is_terminal())
                    .map(|r| r.id)
                    .collect();
                for id in &gone {
                    self.runs.remove(id);
                }
                self.order.retain(|id| !gone.contains(id));
                self.sweep_blobs();
                Ok(Obs::Count(gone.len() as u64))
            }
            Call::Claim { .. } | Call::PushClaim { .. } => {
                unreachable!("a claim goes through `claim_candidates` and `claim_take`")
            }
        }
    }

    /// Unreferenced blobs are deleted (the cutoff is in the future of every write); how many.
    fn sweep_blobs(&mut self) -> u64 {
        let referenced: BTreeSet<&BlobId> =
            self.runs.values().flat_map(|r| r.blobs.iter()).collect();
        let dead: Vec<BlobId> = self
            .blobs
            .keys()
            .filter(|b| !referenced.contains(*b))
            .cloned()
            .collect();
        for b in &dead {
            self.blobs.remove(b);
        }
        dead.len() as u64
    }

    fn select(&self, query: &RunQuery) -> Vec<&MRun> {
        self.runs
            .values()
            .filter(|r| {
                r.agent == query.agent
                    && query.scope.contains(r.conversation.as_deref())
                    && query
                        .statuses
                        .as_ref()
                        .is_none_or(|statuses| statuses.contains(&r.status))
            })
            .collect()
    }

    fn create(&mut self, new: &NewRun) -> Result<Obs, Fail> {
        if self.runs.contains_key(&new.id) {
            return Err(Fail::AlreadyExists(new.id));
        }
        if new.status.is_open()
            && let Some(conversation) = &new.conversation_id
            && self
                .open_in_conversation(&new.agent, conversation)
                .is_some()
        {
            return Err(Fail::Busy {
                agent: new.agent.clone(),
                conversation: conversation.clone(),
            });
        }
        let run = MRun {
            id: new.id,
            agent: new.agent.clone(),
            conversation: new.conversation_id.clone(),
            parent: new.parent_id,
            status: new.status,
            state: new.state.clone(),
            wake_at: new.wake_at.map(|t| t.0.as_millisecond()),
            version: 1,
            last_key: None,
            lease: None,
            owner: None,
            head: None,
            generation: None,
            rows: BTreeMap::new(),
            blobs: BTreeSet::new(),
            journal: BTreeMap::new(),
            push: BTreeMap::new(),
            created: None,
            updated: None,
        };
        let echo = Self::echo(&run);
        self.order.push(run.id);
        self.runs.insert(run.id, run);
        Ok(Obs::Rec(echo))
    }

    fn commit(&mut self, id: RunId, expected: u64, update: &RunUpdate) -> Result<Obs, Fail> {
        let Some(run) = self.runs.get(&id) else {
            return Err(Fail::NotFound(id));
        };
        // K1 (ADR 0094): the same key at the next version is the same commit.
        if let Some(key) = &update.write_key
            && run.last_key.as_deref() == Some(key.as_str())
            && expected + 1 == run.version
        {
            return Ok(Obs::Rec(Self::echo(run)));
        }
        if expected != run.version {
            return Err(Fail::Conflict {
                run: id,
                expected,
                actual: run.version,
            });
        }
        if update.status.is_open()
            && run.status.is_terminal()
            && let Some(conversation) = &run.conversation
            && self
                .open_in_conversation(&run.agent, conversation)
                .is_some_and(|other| other.id != id)
        {
            return Err(Fail::Busy {
                agent: run.agent.clone(),
                conversation: conversation.clone(),
            });
        }
        let keeps_bodies = self.caps.bodies;
        let Some(run) = self.runs.get_mut(&id) else {
            return Err(Fail::NotFound(id));
        };
        run.version += 1;
        run.status = update.status;
        run.state = update.state.clone();
        run.wake_at = update.wake_at.map(|t| t.0.as_millisecond());
        run.last_key = update.write_key.as_ref().map(|k| k.as_str().to_owned());
        run.blobs.extend(update.blobs.iter().cloned());
        if keeps_bodies && let Some(head) = &update.head {
            let mut head = head.clone();
            if let Some(body) = &update.body {
                let generation = body.generation.or(run.generation).unwrap_or_else(Uuid::nil);
                let transcript: Vec<Value> = body.rows.iter().map(|r| r.message.clone()).collect();
                if let Some(slot) = head.get_mut("body") {
                    *slot = serde_json::json!({
                        "generation": generation.to_string(),
                        "len": transcript.len(),
                    });
                }
                run.rows.insert(generation, transcript);
                run.generation = Some(generation);
            }
            run.head = Some((head, run.version));
        }
        Ok(Obs::Rec(Self::echo(run)))
    }

    fn journal_put(&mut self, id: RunId, entry: &JournalEntry) -> Result<Obs, Fail> {
        let Some(run) = self.runs.get_mut(&id) else {
            return Err(Fail::NotFound(id));
        };
        if let Some(recorded) = run.journal.get(&entry.seq) {
            if recorded.name != entry.name {
                return Err(Fail::NonDeterminism {
                    run: id,
                    seq: entry.seq,
                    recorded: recorded.name.clone(),
                    requested: entry.name.clone(),
                });
            }
            return Ok(Obs::Journal(Some(journal_obs(entry.seq, recorded))));
        }
        let stored = MJournal {
            name: entry.name.clone(),
            ok: entry.ok,
            payload: entry.payload.clone(),
            signature: entry.signature.clone(),
        };
        let obs = journal_obs(entry.seq, &stored);
        run.journal.insert(entry.seq, stored);
        Ok(Obs::Journal(Some(obs)))
    }

    fn push_put(&mut self, new: &NewPushConfig) -> Result<Obs, Fail> {
        let Some(run) = self.runs.get_mut(&new.run) else {
            return Err(Fail::NotFound(new.run));
        };
        let version = run.push.get(&new.id).map_or(1, |old| old.version + 1);
        let config = MPush {
            agent: new.agent.clone(),
            owner: new.owner.clone(),
            config: new.config.clone(),
            cursor: new.cursor.clone(),
            state: PushState::Active,
            attempts: 0,
            last_error: None,
            next_attempt: None,
            version,
            lease: None,
        };
        let obs = push_obs(new.run, &new.id, &config);
        run.push.insert(new.id.clone(), config);
        Ok(Obs::Push(obs))
    }

    fn push_commit(
        &mut self,
        run_id: RunId,
        id: &str,
        expected: u64,
        progress: &PushProgress,
    ) -> Result<Obs, Fail> {
        let Some(config) = self.runs.get_mut(&run_id).and_then(|r| r.push.get_mut(id)) else {
            return Err(Fail::NotFound(run_id));
        };
        if config.version != expected {
            return Err(Fail::Conflict {
                run: run_id,
                expected,
                actual: config.version,
            });
        }
        config.version += 1;
        config.state = progress.state;
        config.cursor = progress.cursor.clone();
        config.attempts = progress.attempts;
        config.last_error = progress.last_error.clone();
        config.next_attempt = Some(progress.next_attempt_at.0.as_millisecond());
        config.lease = None;
        Ok(Obs::Push(push_obs(run_id, id, config)))
    }

    // ---- claims: the model names who may be taken, the harness checks the adapter's choice ----

    /// The runs a claim may take, with their ordering keys. A claim takes the `limit` earliest.
    pub fn claim_candidates(
        &self,
        agents: &[String],
        worker: &str,
        scope: ClaimScope,
        busy: &[RunId],
        now: Ms,
    ) -> Vec<(RunId, SchedKey)> {
        self.runs
            .values()
            .filter(|r| agents.contains(&r.agent) && !busy.contains(&r.id))
            .filter(|r| r.lease.as_ref().is_none_or(|(_, until)| *until <= now))
            .filter(|r| match scope {
                ClaimScope::Any => true,
                // A lease that is still set here has ended (the filter above): the owner never
                // gave the run back, so another pinned worker adopts it (`ClaimScope::Pinned`).
                ClaimScope::Pinned => {
                    r.owner.as_deref().is_none_or(|o| o == worker) || r.lease.is_some()
                }
            })
            .filter_map(|r| Self::sched(r).map(|k| (r.id, k)))
            .filter(|(_, k)| Self::due(*k, now))
            .collect()
    }

    /// The lease a claim makes on `ids`, which the harness has checked against the candidates.
    pub fn claim_take(
        &mut self,
        ids: &[RunId],
        worker: &str,
        scope: ClaimScope,
        now: Ms,
        ttl_s: u64,
    ) {
        for id in ids {
            if let Some(run) = self.runs.get_mut(id) {
                run.lease = Some((worker.to_owned(), now + secs_ms(ttl_s)));
                if scope == ClaimScope::Pinned {
                    run.owner = Some(worker.to_owned());
                }
            }
        }
    }

    pub fn lease_of(&self, id: RunId) -> Option<Ms> {
        self.runs
            .get(&id)
            .and_then(|r| r.lease.as_ref().map(|l| l.1))
    }

    pub fn push_claim_candidates(
        &self,
        agents: &[String],
        now: Ms,
    ) -> Vec<((RunId, String), SchedKey)> {
        let mut out = Vec::new();
        for run in self.runs.values() {
            for (id, p) in &run.push {
                let free = p.lease.as_ref().is_none_or(|(_, until)| *until <= now);
                let due = p.next_attempt.is_none_or(|n| n <= now);
                if agents.contains(&p.agent) && p.state == PushState::Active && free && due {
                    out.push((
                        (run.id, id.clone()),
                        p.next_attempt.map_or((0, 0), |n| (1, n)),
                    ));
                }
            }
        }
        out
    }

    pub fn push_claim_take(
        &mut self,
        taken: &[(RunId, String)],
        worker: &str,
        now: Ms,
        ttl_s: u64,
    ) {
        for (run, id) in taken {
            if let Some(p) = self.runs.get_mut(run).and_then(|r| r.push.get_mut(id)) {
                p.lease = Some((worker.to_owned(), now + secs_ms(ttl_s)));
            }
        }
    }

    pub fn push_view(&self, run: RunId, id: &str) -> Option<PushObs> {
        self.runs
            .get(&run)
            .and_then(|r| r.push.get(id).map(|p| push_obs(run, id, p)))
    }

    /// The transcript of the generation a run's head names, if there is one.
    pub fn transcript(&self, id: RunId) -> Option<(Uuid, Vec<Value>)> {
        let run = self.runs.get(&id)?;
        let generation = run.generation?;
        Some((generation, run.rows.get(&generation)?.clone()))
    }

    /// Whether the run has a head that names the current version: the only head a `generation:
    /// None` append is defined against (`BodyWrite` says "the current head"; whether a stale head
    /// counts is a question of ADR 0095's page, so the generator never asks).
    pub fn has_head(&self, id: RunId) -> bool {
        self.runs
            .get(&id)
            .is_some_and(|r| r.head.as_ref().is_some_and(|(_, v)| *v == r.version))
    }

    pub fn conversation_scope_matches(scope: &ConversationScope, conv: Option<&str>) -> bool {
        scope.contains(conv)
    }

    /// A key for a commit that is not retried as another commit.
    pub fn write_key(text: &str) -> WriteKey {
        WriteKey::new(text)
    }
}

fn secs_ms(s: u64) -> Ms {
    i64::try_from(s).unwrap_or(0) * 1000
}

fn journal_obs(seq: u64, e: &MJournal) -> JournalObs {
    JournalObs {
        seq,
        name: e.name.clone(),
        ok: e.ok,
        payload: e.payload.clone(),
        signature: e.signature.clone(),
    }
}

fn push_obs(run: RunId, id: &str, p: &MPush) -> PushObs {
    PushObs {
        run,
        id: id.to_owned(),
        agent: p.agent.clone(),
        owner: p.owner.clone(),
        config: p.config.clone(),
        cursor: p.cursor.clone(),
        state: p.state,
        attempts: p.attempts,
        last_error: p.last_error.clone(),
        next_attempt: p.next_attempt,
        version: p.version,
    }
}
