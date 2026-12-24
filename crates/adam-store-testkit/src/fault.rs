//! [`FaultyStore`]: a [`Store`] wrapper that fails on demand, to test what
//! callers do when the database misbehaves.
//!
//! The conformance cases prove a store is correct while it works. This proves
//! its callers stay correct while it does not: a claim that errors, a commit
//! whose acknowledgement is lost, a lease renewal that never succeeds. Faults
//! are scripted per method and counted, so a test states exactly "the next 5
//! claims fail" and asserts afterwards that they did.
//!
//! ```
//! # tokio_test_block(async {
//! use std::sync::Arc;
//! use adam_core::{MemoryStore, NewRun, Store};
//! use adam_store_testkit::fault::{FaultyStore, Method};
//!
//! let store = FaultyStore::new(Arc::new(MemoryStore::new()));
//! store.fail(Method::CreateRun, 1);
//! assert!(store.create_run(NewRun::new("a", serde_json::json!({}))).await.is_err());
//! assert!(store.create_run(NewRun::new("a", serde_json::json!({}))).await.is_ok());
//! assert_eq!(store.injected(Method::CreateRun), 1);
//! # });
//! # fn tokio_test_block(f: impl std::future::Future<Output = ()>) {
//! #     tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
//! # }
//! ```

use adam_cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_core::time::Timestamp;
use adam_core::{
    BlobId, ClaimScope, DynStore, JournalEntry, Lease, NewPushConfig, NewRun, PushProgress,
    PushRecord, RunId, RunQuery, RunRecord, RunUpdate, Store, StoreActivity, StoreError,
    StoreResult,
};
use adam_error::Classify;
use async_trait::async_trait;
use uuid::Uuid;

/// A [`Store`] method a wrapper can target: [`FaultyStore`] injects a fault on it and
/// [`CountingStore`](crate::counting::CountingStore) counts its calls. `CountingStore` counts
/// every method it forwards, but a `RunHeader` it forwards to an adapter whose `run_header` is the
/// trait default reads the record inside the adapter, which the wrapper cannot see. `migrate` is
/// not injectable: a store that cannot migrate never gets as far as running anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// [`Store::create_run`].
    CreateRun,
    /// [`Store::load_run`].
    LoadRun,
    /// [`Store::load_head`].
    LoadHead,
    /// [`Store::run_header`].
    RunHeader,
    /// [`Store::commit_run`].
    CommitRun,
    /// [`Store::body_list`].
    BodyList,
    /// [`Store::gc_body`].
    GcBody,
    /// [`Store::open_run_for_conversation`].
    OpenRunForConversation,
    /// [`Store::journal_get`].
    JournalGet,
    /// [`Store::journal_put`].
    JournalPut,
    /// [`Store::journal_list`].
    JournalList,
    /// [`Store::claim_due`].
    ClaimDue,
    /// [`Store::renew_lease`].
    RenewLease,
    /// [`Store::release_lease`].
    ReleaseLease,
    /// [`Store::release_worker_leases`].
    ReleaseWorkerLeases,
    /// [`Store::lease_until`].
    LeaseUntil,
    /// [`Store::purge_finished`].
    PurgeFinished,
    /// [`Store::list_runs`].
    ListRuns,
    /// [`Store::count_runs`].
    CountRuns,
    /// [`Store::activity`].
    Activity,
    /// [`Store::open_runs_by_epoch`].
    OpenRunsByEpoch,
    /// [`Store::push_put`].
    PushPut,
    /// [`Store::push_list`].
    PushList,
    /// [`Store::push_delete`].
    PushDelete,
    /// [`Store::push_claim_due`].
    PushClaimDue,
    /// [`Store::push_commit`].
    PushCommit,
    /// [`Store::blob_stored`].
    BlobStored,
    /// [`Store::put_blob`].
    PutBlob,
    /// [`Store::get_blob`].
    GetBlob,
    /// [`Store::purge_blobs`].
    PurgeBlobs,
}

/// When, relative to the real operation, a fault strikes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The operation is not performed; the caller sees the error. The
    /// database is unreachable, or rejected the statement.
    Before,
    /// The operation *is* performed, then the caller sees an error anyway: a
    /// connection dropped after the write but before the acknowledgement. The
    /// nastiest case for a caller, which cannot know whether it happened.
    After,
    /// The fault is on the **wire**, between the store and its server (a [`Cut`], ADR 0095, T3b), and
    /// nobody knows whether the call was performed: the server may or may not have received the
    /// request. A sweep reads the state back to find out which of the two states it is, and fails on
    /// a third. Never scripted with [`FaultyStore::fail_nth`]; [`FaultyStore::cut_nth`] sets it.
    Wire,
}

/// A fault on the wire between a store and its server (ADR 0095, T3b, layer 2): a proxy that cuts the
/// connection, or holds the reply, for the length of one call. [`FaultyStore::cut_nth`] arms it before
/// the n-th call and disarms it when the call has come back.
#[async_trait]
pub trait Cut: Send + Sync {
    /// Put the fault on the wire. Returns when it is in place.
    async fn arm(&self);
    /// Take the fault off the wire, so the next call (a retry, a read of the state) goes through.
    async fn disarm(&self);
    /// What the cut guarantees about the call: `Some(Mode::Before)` when the request can never reach
    /// the server (the call was **not** performed), `None` when it may have (the reply was cut).
    fn lands(&self) -> Option<Mode> {
        None
    }
    /// How long the call may take while the cut is armed: a stall is a call that does not come back,
    /// and the store has no deadline of its own, so the caller's is this one. `None`: no deadline.
    fn deadline(&self) -> Option<Duration> {
        None
    }
}

#[derive(Clone, Copy, Debug)]
struct Rule {
    /// Faults left; `None` fails every call until healed.
    remaining: Option<u64>,
    mode: Mode,
}

#[derive(Default)]
struct Plan {
    rules: HashMap<Method, Rule>,
    /// Faults that only strike calls about one run (see `FaultyStore::fail_run`). They are tried
    /// before the rule of the method.
    run_rules: HashMap<(Method, RunId), Rule>,
    calls: HashMap<Method, u64>,
    /// Calls that name a run, per method and run (see `FaultyStore::calls_about`).
    run_calls: HashMap<(Method, RunId), u64>,
    injected: HashMap<Method, u64>,
    /// Times `claim_due` handed each run to its caller.
    claimed: HashMap<RunId, u64>,
    /// Calls of every method, failed ones included (see `FaultyStore::total_calls`).
    total: u64,
    /// The one call, by its index in `total`, that fails and how (see `FaultyStore::fail_nth`).
    nth: Option<(u64, Mode)>,
    /// The wire fault of the `nth` call, when it is one (see `FaultyStore::cut_nth`).
    cut: Option<Arc<dyn Cut>>,
    /// What the last `fail_nth` fault struck.
    struck: Option<Strike>,
}

/// The call a [`FaultyStore::fail_nth`] fault struck: what a sweep prints when the state after it
/// is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strike {
    /// The index of the call among all calls the wrapper saw (1 is the first), failed ones included.
    pub call: u64,
    /// The method it called.
    pub method: Method,
    /// Whether the operation was performed before the error.
    pub mode: Mode,
    /// The run the call was about, for the methods that take one.
    pub run: Option<RunId>,
}

/// The error a fault produces: the source of a transient [`StoreError::Backend`], with the
/// message `injected store fault in <method>`, and for a wire fault the error the store really
/// returned.
#[derive(Debug)]
struct Injected(Method, Option<String>);

impl fmt::Display for Injected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "injected store fault in {:?}", self.0)?;
        if let Some(real) = &self.1 {
            write!(f, " (on the wire: {real})")?;
        }
        Ok(())
    }
}

impl std::error::Error for Injected {}

/// Whether `err` was produced by a [`FaultyStore`] fault (and not by the
/// wrapped store).
pub fn is_injected(err: &StoreError) -> bool {
    matches!(err, StoreError::Backend { source, .. } if source.is::<Injected>())
}

/// Wraps a store and fails scripted calls with [`StoreError::Backend`]; every
/// other call passes through untouched.
///
/// Cloning is not offered: share it as `Arc<FaultyStore>` (which also coerces
/// to a [`DynStore`]) so the test keeps a handle to script faults while the
/// code under test holds the same store.
pub struct FaultyStore {
    inner: DynStore,
    plan: Cell<Plan>,
}

impl FaultyStore {
    /// Wrap `inner`; no faults are scripted yet.
    pub fn new(inner: DynStore) -> Self {
        Self {
            inner,
            plan: Cell::default(),
        }
    }

    /// Fail the next `n` calls of `method` before they reach the store
    /// ([`Mode::Before`]). Replaces any earlier script for that method.
    pub fn fail(&self, method: Method, n: u64) {
        self.script(method, Some(n), Mode::Before);
    }

    /// Fail every call of `method` until [`heal`](Self::heal).
    pub fn fail_always(&self, method: Method) {
        self.script(method, None, Mode::Before);
    }

    /// Perform the next `n` calls of `method`, then report each as failed
    /// ([`Mode::After`]): the write happened, the acknowledgement was lost.
    pub fn fail_after_apply(&self, method: Method, n: u64) {
        self.script(method, Some(n), Mode::After);
    }

    /// Fail the `n`-th call from now (1 is the next call), whatever its method, once: before it
    /// reaches the store ([`Mode::Before`], a request lost) or after it is performed
    /// ([`Mode::After`], an acknowledgement lost). Replaces an earlier `fail_nth` that has not
    /// struck. The fault sweep of ADR 0095 walks `n` over every call of a scripted run.
    ///
    /// `migrate` is not a call: it is neither counted nor failed.
    ///
    /// # Panics
    ///
    /// On [`Mode::Wire`]: a wire fault needs its [`Cut`], see [`cut_nth`](Self::cut_nth).
    pub fn fail_nth(&self, n: u64, mode: Mode) {
        assert_ne!(mode, Mode::Wire, "a wire fault is armed with cut_nth");
        self.plan.with(|plan| {
            plan.nth = Some((plan.total + n.max(1), mode));
            plan.cut = None;
            plan.struck = None;
        });
    }

    /// Put `cut` on the wire for the `n`-th call from now (1 is the next call), whatever its method,
    /// once: armed before the call, disarmed when it has come back (ADR 0095, T3b). The wrapped store
    /// is the one that talks to the server **through** the cut. A call that fails with a retryable
    /// error is reported as an injected fault ([`is_injected`]), with [`Mode::Before`] when the cut
    /// guarantees the request was lost ([`Cut::lands`]) and [`Mode::Wire`] when it may have landed. A call
    /// that comes back **Ok** under the cut, or with an error that is not retryable, was not
    /// cut: [`struck`](Self::struck) is `None` and the caller sees what the store answered.
    pub fn cut_nth(&self, n: u64, cut: Arc<dyn Cut>) {
        self.plan.with(|plan| {
            plan.nth = Some((plan.total + n.max(1), cut.lands().unwrap_or(Mode::Wire)));
            plan.cut = Some(cut);
            plan.struck = None;
        });
    }

    /// How many calls of any method have been made (failed ones included): the length of a
    /// scripted run, which a sweep reads once without faults to know how far `n` goes.
    pub fn total_calls(&self) -> u64 {
        self.plan.with(|plan| plan.total)
    }

    /// The call the last [`fail_nth`](Self::fail_nth) struck, or `None` when it has not reached
    /// its call yet (the run was shorter than `n`).
    pub fn struck(&self) -> Option<Strike> {
        self.plan.with(|plan| plan.struck)
    }

    fn script(&self, method: Method, remaining: Option<u64>, mode: Mode) {
        self.plan
            .with(|state| state.rules.insert(method, Rule { remaining, mode }));
    }

    /// Fail the next `n` calls of `method` that are about `run` (the ones that take a run id:
    /// `load_run`, `run_header`, `commit_run`, the journal methods and the lease methods), before
    /// they reach the store. Calls about other runs pass through, so a test can break one link of a
    /// chain, such as the message a finished child sends its parent, while everything else works.
    /// Replaces any earlier run-scoped script for that method and run.
    pub fn fail_run(&self, method: Method, run: RunId, n: u64) {
        self.script_run(method, run, Some(n), Mode::Before);
    }

    /// Like [`fail_run`](Self::fail_run), but the call *is* performed and then reported as failed
    /// ([`Mode::After`]): a write whose acknowledgement was lost.
    pub fn fail_run_after_apply(&self, method: Method, run: RunId, n: u64) {
        self.script_run(method, run, Some(n), Mode::After);
    }

    fn script_run(&self, method: Method, run: RunId, remaining: Option<u64>, mode: Mode) {
        self.plan.with(|state| {
            state
                .run_rules
                .insert((method, run), Rule { remaining, mode })
        });
    }

    /// Stop failing `method`: its method-scoped script and every run-scoped script for it
    /// ([`fail_run`](Self::fail_run)). Other methods' scripts and the counters are kept.
    pub fn heal(&self, method: Method) {
        self.plan.with(|plan| {
            plan.rules.remove(&method);
            plan.run_rules.retain(|(m, _), _| *m != method);
        })
    }

    /// Stop failing every method, run-scoped faults included. Counters are kept.
    pub fn heal_all(&self) {
        self.plan.with(|plan| {
            plan.rules.clear();
            plan.run_rules.clear();
        })
    }

    /// How many calls of `method` have been made (failed ones included).
    pub fn calls(&self, method: Method) -> u64 {
        self.plan
            .with(|state| state.calls.get(&method).copied().unwrap_or(0))
    }

    /// How many calls of `method` about `run` have been made (failed ones included): the calls
    /// that take a run id, as for [`fail_run`](Self::fail_run). A test that must tell the reads of
    /// one run from those of another counts with this, not with [`calls`](Self::calls).
    pub fn calls_about(&self, method: Method, run: RunId) -> u64 {
        self.plan
            .with(|state| state.run_calls.get(&(method, run)).copied().unwrap_or(0))
    }

    /// How many calls of `method` were failed by a fault.
    pub fn injected(&self, method: Method) -> u64 {
        self.plan
            .with(|state| state.injected.get(&method).copied().unwrap_or(0))
    }

    /// How many times [`Store::claim_due`] returned `run` to its caller: a worker that is told
    /// "the run is yours" counts, whether or not it then steps it. A claim reported as failed
    /// ([`Mode::After`]) does not count, its caller never learned of it.
    pub fn claimed(&self, run: RunId) -> u64 {
        self.plan
            .with(|state| state.claimed.get(&run).copied().unwrap_or(0))
    }

    /// Count the call and decide whether it fails, and how. A call about a run meets the rule
    /// scoped to that run first, and the rule of the method after it.
    fn strike(&self, method: Method, run: Option<RunId>) -> Option<Fired> {
        self.plan.with(|plan| {
            plan.total += 1;
            *plan.calls.entry(method).or_default() += 1;
            if let Some(run) = run {
                *plan.run_calls.entry((method, run)).or_default() += 1;
            }
            if let Some((target, mode)) = plan.nth
                && target == plan.total
            {
                plan.nth = None;
                plan.struck = Some(Strike {
                    call: target,
                    method,
                    mode,
                    run,
                });
                *plan.injected.entry(method).or_default() += 1;
                return Some(match plan.cut.take() {
                    Some(cut) => Fired::Cut(cut),
                    None => Fired::Mode(mode),
                });
            }
            let mode = run
                .and_then(|run| Self::spend(&mut plan.run_rules, (method, run)))
                .or_else(|| Self::spend(&mut plan.rules, method))?;
            *plan.injected.entry(method).or_default() += 1;
            Some(Fired::Mode(mode))
        })
    }

    /// Use one fault of the rule under `key`, dropping the rule when none is left.
    fn spend<K: std::hash::Hash + Eq + Copy>(rules: &mut HashMap<K, Rule>, key: K) -> Option<Mode> {
        let rule = rules.get_mut(&key)?;
        let mode = rule.mode;
        match &mut rule.remaining {
            Some(0) => {
                rules.remove(&key);
                return None;
            }
            Some(n) => *n -= 1,
            None => {}
        }
        Some(mode)
    }

    /// Run `op` on the inner store under the script for `method` (and, for a call about a run,
    /// the one for `run`).
    async fn run<T>(
        &self,
        method: Method,
        run: Option<RunId>,
        op: impl std::future::Future<Output = StoreResult<T>>,
    ) -> StoreResult<T> {
        match self.strike(method, run) {
            None => op.await,
            Some(Fired::Mode(Mode::Before | Mode::Wire)) => {
                Err(StoreError::unavailable(Injected(method, None)))
            }
            Some(Fired::Mode(Mode::After)) => {
                let _ = op.await;
                Err(StoreError::unavailable(Injected(method, None)))
            }
            Some(Fired::Cut(cut)) => {
                cut.arm().await;
                let result = match cut.deadline() {
                    Some(limit) => match tokio::time::timeout(limit, op).await {
                        Ok(result) => result,
                        Err(_) => Err(StoreError::unavailable(Injected(
                            method,
                            Some(format!("no answer within {limit:?}")),
                        ))),
                    },
                    None => op.await,
                };
                cut.disarm().await;
                match result {
                    Err(real) if real.is_retryable() => Err(StoreError::unavailable(Injected(
                        method,
                        Some(real.to_string()),
                    ))),
                    // The call came back whole, or with an answer a cut cannot give: it was not cut.
                    other => {
                        self.plan.with(|plan| plan.struck = None);
                        other
                    }
                }
            }
        }
    }
}

/// What a call met: a scripted mode, or a wire fault to arm.
enum Fired {
    Mode(Mode),
    Cut(Arc<dyn Cut>),
}

impl fmt::Debug for FaultyStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FaultyStore").finish_non_exhaustive()
    }
}

#[async_trait]
impl Store for FaultyStore {
    async fn migrate(&self) -> StoreResult<()> {
        self.inner.migrate().await
    }

    async fn create_run(&self, run: NewRun) -> StoreResult<RunRecord> {
        self.run(Method::CreateRun, None, self.inner.create_run(run))
            .await
    }

    async fn load_run(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        self.run(Method::LoadRun, Some(id), self.inner.load_run(id))
            .await
    }

    async fn load_head(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        self.run(Method::LoadHead, Some(id), self.inner.load_head(id))
            .await
    }

    async fn run_header(&self, id: RunId) -> StoreResult<Option<adam_core::RunHeader>> {
        self.run(Method::RunHeader, Some(id), self.inner.run_header(id))
            .await
    }

    async fn commit_run(
        &self,
        id: RunId,
        expected_version: u64,
        update: RunUpdate,
    ) -> StoreResult<RunRecord> {
        self.run(
            Method::CommitRun,
            Some(id),
            self.inner.commit_run(id, expected_version, update),
        )
        .await
    }

    fn keeps_bodies(&self) -> bool {
        self.inner.keeps_bodies()
    }

    async fn body_list(
        &self,
        run: RunId,
        generation: Uuid,
    ) -> StoreResult<Vec<adam_core::BodyRow>> {
        self.run(
            Method::BodyList,
            Some(run),
            self.inner.body_list(run, generation),
        )
        .await
    }

    async fn gc_body(
        &self,
        run: RunId,
        keep_generation: Uuid,
        before: Timestamp,
    ) -> StoreResult<u64> {
        self.run(
            Method::GcBody,
            Some(run),
            self.inner.gc_body(run, keep_generation, before),
        )
        .await
    }

    async fn blob_stored(&self, id: &BlobId) -> StoreResult<bool> {
        self.run(Method::BlobStored, None, self.inner.blob_stored(id))
            .await
    }

    async fn open_run_for_conversation(
        &self,
        agent: &str,
        conversation_id: &str,
    ) -> StoreResult<Option<RunRecord>> {
        self.run(
            Method::OpenRunForConversation,
            None,
            self.inner.open_run_for_conversation(agent, conversation_id),
        )
        .await
    }

    async fn journal_get(&self, run: RunId, seq: u64) -> StoreResult<Option<JournalEntry>> {
        self.run(
            Method::JournalGet,
            Some(run),
            self.inner.journal_get(run, seq),
        )
        .await
    }

    async fn journal_put(&self, run: RunId, entry: JournalEntry) -> StoreResult<JournalEntry> {
        self.run(
            Method::JournalPut,
            Some(run),
            self.inner.journal_put(run, entry),
        )
        .await
    }

    async fn journal_list(&self, run: RunId) -> StoreResult<Vec<JournalEntry>> {
        self.run(Method::JournalList, Some(run), self.inner.journal_list(run))
            .await
    }

    async fn claim_due(
        &self,
        agents: &[String],
        worker: &str,
        scope: ClaimScope,
        busy: &[RunId],
        now: Timestamp,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<Lease>> {
        let leases = self
            .run(
                Method::ClaimDue,
                None,
                self.inner
                    .claim_due(agents, worker, scope, busy, now, ttl, limit),
            )
            .await?;
        self.plan.with(|plan| {
            for lease in &leases {
                *plan.claimed.entry(lease.run.id).or_default() += 1;
            }
            Ok(leases)
        })
    }

    async fn renew_lease(
        &self,
        id: RunId,
        worker: &str,
        now: Timestamp,
        ttl: Duration,
    ) -> StoreResult<bool> {
        self.run(
            Method::RenewLease,
            Some(id),
            self.inner.renew_lease(id, worker, now, ttl),
        )
        .await
    }

    async fn release_lease(&self, id: RunId, worker: &str) -> StoreResult<()> {
        self.run(
            Method::ReleaseLease,
            Some(id),
            self.inner.release_lease(id, worker),
        )
        .await
    }

    async fn release_worker_leases(&self, worker: &str) -> StoreResult<()> {
        self.run(
            Method::ReleaseWorkerLeases,
            None,
            self.inner.release_worker_leases(worker),
        )
        .await
    }

    async fn lease_until(&self, id: RunId) -> StoreResult<Option<Timestamp>> {
        self.run(Method::LeaseUntil, Some(id), self.inner.lease_until(id))
            .await
    }

    async fn list_runs(&self, query: &RunQuery) -> StoreResult<Vec<RunRecord>> {
        self.run(Method::ListRuns, None, self.inner.list_runs(query))
            .await
    }

    async fn activity(&self, agents: &[String], now: Timestamp) -> StoreResult<StoreActivity> {
        self.run(Method::Activity, None, self.inner.activity(agents, now))
            .await
    }

    async fn open_runs_by_epoch(
        &self,
        agents: &[String],
    ) -> StoreResult<Option<std::collections::BTreeMap<u32, u64>>> {
        self.run(
            Method::OpenRunsByEpoch,
            None,
            self.inner.open_runs_by_epoch(agents),
        )
        .await
    }

    async fn count_runs(&self, query: &RunQuery) -> StoreResult<u64> {
        self.run(Method::CountRuns, None, self.inner.count_runs(query))
            .await
    }

    async fn push_put(&self, new: NewPushConfig) -> StoreResult<PushRecord> {
        let run = new.run;
        self.run(Method::PushPut, Some(run), self.inner.push_put(new))
            .await
    }

    async fn push_list(&self, run: RunId) -> StoreResult<Vec<PushRecord>> {
        self.run(Method::PushList, Some(run), self.inner.push_list(run))
            .await
    }

    async fn push_delete(&self, run: RunId, id: &str) -> StoreResult<bool> {
        self.run(
            Method::PushDelete,
            Some(run),
            self.inner.push_delete(run, id),
        )
        .await
    }

    async fn push_claim_due(
        &self,
        agents: &[String],
        worker: &str,
        now: Timestamp,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<PushRecord>> {
        self.run(
            Method::PushClaimDue,
            None,
            self.inner.push_claim_due(agents, worker, now, ttl, limit),
        )
        .await
    }

    async fn push_commit(
        &self,
        run: RunId,
        id: &str,
        expected_version: u64,
        progress: PushProgress,
    ) -> StoreResult<PushRecord> {
        self.run(
            Method::PushCommit,
            Some(run),
            self.inner.push_commit(run, id, expected_version, progress),
        )
        .await
    }

    async fn purge_finished(&self, agent: &str, before: Timestamp) -> StoreResult<u64> {
        self.run(
            Method::PurgeFinished,
            None,
            self.inner.purge_finished(agent, before),
        )
        .await
    }

    fn keeps_blobs(&self) -> bool {
        self.inner.keeps_blobs()
    }

    async fn put_blob(&self, id: &BlobId, bytes: &[u8]) -> StoreResult<()> {
        self.run(Method::PutBlob, None, self.inner.put_blob(id, bytes))
            .await
    }

    async fn get_blob(&self, id: &BlobId) -> StoreResult<Option<Vec<u8>>> {
        self.run(Method::GetBlob, None, self.inner.get_blob(id))
            .await
    }

    async fn purge_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        self.run(Method::PurgeBlobs, None, self.inner.purge_blobs(before))
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use adam_core::{MemoryStore, RunStatus};
    use jiff::SignedDuration;
    use serde_json::json;

    use super::*;

    fn faulty() -> Arc<FaultyStore> {
        Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())))
    }

    /// The wrapper must not swallow `gc_body` or `blob_stored`: a wrapped store that answers the
    /// trait defaults would collect nothing and re-put every blob.
    #[tokio::test]
    async fn the_wrapper_forwards_gc_body_and_blob_stored() {
        let store = faulty();
        let run = create(&store).await.unwrap();
        let generation = Uuid::new_v4();
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1})).body(
                    adam_core::BodyWrite {
                        generation: Some(generation),
                        rows: vec![adam_core::BodyRow {
                            idx: 0,
                            message: json!("one"),
                        }],
                        writer: Uuid::new_v4(),
                    },
                ),
            )
            .await
            .unwrap();
        let cutoff = adam_core::store::now() + SignedDuration::from_hours(1);
        assert_eq!(
            store.gc_body(run.id, Uuid::new_v4(), cutoff).await.unwrap(),
            1,
            "the wrapper reaches the inner store's GC"
        );
        assert_eq!(store.calls(Method::GcBody), 1);
        let id = BlobId::from_hex(&"a".repeat(64)).unwrap();
        assert!(!store.blob_stored(&id).await.unwrap());
        store.put_blob(&id, b"x").await.unwrap();
        assert!(store.blob_stored(&id).await.unwrap());
        assert_eq!(store.calls(Method::BlobStored), 2);
    }

    async fn create(store: &FaultyStore) -> StoreResult<RunRecord> {
        store.create_run(NewRun::new("fault-test", json!({}))).await
    }

    /// `fail_nth` strikes exactly the n-th call from now, whatever its method, once; before
    /// the call is performed or after, and `struck` says which call it was.
    #[tokio::test]
    async fn fail_nth_strikes_one_call_by_its_index_in_either_mode() {
        for (mode, applied) in [(Mode::Before, false), (Mode::After, true)] {
            let store = faulty();
            let run = create(&store).await.unwrap();
            assert_eq!(store.total_calls(), 1);
            store.fail_nth(2, mode);
            assert!(
                store.load_run(run.id).await.unwrap().is_some(),
                "call 1 passes"
            );
            assert!(store.struck().is_none(), "it has not struck yet");
            let failed = store
                .commit_run(
                    run.id,
                    run.version,
                    RunUpdate::new(RunStatus::Done, json!({})),
                )
                .await
                .expect_err("call 2 fails");
            assert!(is_injected(&failed));
            let strike = store.struck().expect("it struck");
            assert_eq!(
                (strike.call, strike.method, strike.mode, strike.run),
                (3, Method::CommitRun, mode, Some(run.id))
            );
            let loaded = store.load_run(run.id).await.unwrap().unwrap();
            assert_eq!(
                loaded.status == RunStatus::Done,
                applied,
                "{mode:?}: the commit is {} the fault",
                if applied { "applied by" } else { "lost to" }
            );
            assert_eq!(store.injected(Method::CommitRun), 1);
            assert!(
                store.load_run(run.id).await.is_ok(),
                "once: the next call works"
            );
        }
    }

    /// The wrapper must not swallow `release_worker_leases`: a wrapped store that answers the trait
    /// default releases nothing, so a restarted worker waits for its old leases to run out. A fault
    /// on the sweep must reach the caller too.
    #[tokio::test]
    async fn the_wrapper_forwards_release_worker_leases() {
        let store = faulty();
        let run = create(&store).await.unwrap();
        let claim = |worker: &'static str| {
            let store = store.clone();
            async move {
                store
                    .claim_due(
                        &["fault-test".to_owned()],
                        worker,
                        ClaimScope::Pinned,
                        &[],
                        adam_core::store::now() + SignedDuration::from_secs(1),
                        Duration::from_secs(30),
                        1,
                    )
                    .await
                    .unwrap()
            }
        };
        assert_eq!(claim("w1").await.len(), 1);
        store.release_worker_leases("w1").await.unwrap();
        assert_eq!(store.calls(Method::ReleaseWorkerLeases), 1);
        assert_eq!(
            store.lease_until(run.id).await.unwrap(),
            None,
            "the wrapper reached the inner store's sweep"
        );

        assert_eq!(claim("w1").await.len(), 1);
        store.fail_always(Method::ReleaseWorkerLeases);
        let err = store
            .release_worker_leases("w1")
            .await
            .expect_err("scripted fault");
        assert!(is_injected(&err), "{err}");
        assert_eq!(store.injected(Method::ReleaseWorkerLeases), 1);
        assert!(
            store.lease_until(run.id).await.unwrap().is_some(),
            "the fault struck before the sweep: the lease is still there"
        );
    }

    #[tokio::test]
    async fn fails_exactly_n_calls_then_passes_through() {
        let store = faulty();
        store.fail(Method::CreateRun, 2);
        for _ in 0..2 {
            let err = create(&store).await.expect_err("scripted fault");
            assert!(is_injected(&err), "{err}");
            let source = std::error::Error::source(&err).expect("the fault is the source");
            assert!(source.to_string().contains("injected store fault"));
        }
        assert!(create(&store).await.is_ok());
        assert!(create(&store).await.is_ok());
        assert_eq!(store.calls(Method::CreateRun), 4);
        assert_eq!(store.injected(Method::CreateRun), 2);
    }

    #[tokio::test]
    async fn faults_are_per_method() {
        let store = faulty();
        store.fail_always(Method::LoadRun);
        let run = create(&store).await.expect("create is untouched");
        assert!(store.load_run(run.id).await.is_err());
        assert!(store.load_run(run.id).await.is_err());
        store.heal(Method::LoadRun);
        assert!(store.load_run(run.id).await.expect("healed").is_some());
        assert_eq!(store.injected(Method::CreateRun), 0);
        assert_eq!(store.injected(Method::LoadRun), 2);
    }

    #[tokio::test]
    async fn a_failed_call_before_is_not_applied() {
        let store = faulty();
        let run = create(&store).await.expect("create");
        store.fail(Method::CommitRun, 1);
        let update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
        assert!(store.commit_run(run.id, 1, update.clone()).await.is_err());
        let loaded = store.load_run(run.id).await.expect("load").expect("run");
        assert_eq!(loaded.version, 1, "the commit never reached the store");
        assert_eq!(loaded.status, RunStatus::Runnable);
        // The same commit works afterwards.
        store.commit_run(run.id, 1, update).await.expect("commit");
    }

    #[tokio::test]
    async fn a_lost_acknowledgement_is_applied_but_reported_as_failed() {
        let store = faulty();
        let run = create(&store).await.expect("create");
        store.fail_after_apply(Method::CommitRun, 1);
        let update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
        let err = store
            .commit_run(run.id, 1, update.clone())
            .await
            .expect_err("reported as failed");
        assert!(is_injected(&err));
        let loaded = store.load_run(run.id).await.expect("load").expect("run");
        assert_eq!(loaded.version, 2, "the write happened");
        assert_eq!(loaded.status, RunStatus::Done);
        // Retrying with the old version now conflicts, like a real lost ack.
        assert!(matches!(
            store.commit_run(run.id, 1, update).await,
            Err(StoreError::Conflict { .. })
        ));
    }

    #[tokio::test]
    async fn a_run_scoped_fault_only_strikes_calls_about_that_run() {
        let store = faulty();
        let (a, b) = (
            create(&store).await.expect("a"),
            create(&store).await.expect("b"),
        );
        store.fail_run(Method::CommitRun, a.id, 1);
        let update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
        // Another run's commit passes and does not spend the fault.
        store
            .commit_run(b.id, 1, update.clone())
            .await
            .expect("b is untouched");
        assert_eq!(store.injected(Method::CommitRun), 0);
        // The scoped run's commit fails exactly once, and is not applied.
        let err = store
            .commit_run(a.id, 1, update.clone())
            .await
            .expect_err("scripted");
        assert!(is_injected(&err));
        assert_eq!(store.load_run(a.id).await.unwrap().unwrap().version, 1);
        store.commit_run(a.id, 1, update).await.expect("spent");
        assert_eq!(store.injected(Method::CommitRun), 1);
    }

    #[tokio::test]
    async fn a_run_scoped_fault_can_apply_the_call_and_lose_the_acknowledgement() {
        let store = faulty();
        let run = create(&store).await.expect("create");
        store.fail_run_after_apply(Method::CommitRun, run.id, 1);
        let update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
        assert!(store.commit_run(run.id, 1, update).await.is_err());
        let loaded = store.load_run(run.id).await.unwrap().unwrap();
        assert_eq!((loaded.version, loaded.status), (2, RunStatus::Done));
        store.heal_all();
    }

    #[tokio::test]
    async fn heal_clears_the_run_scoped_scripts_of_that_method_only() {
        let store = faulty();
        let run = create(&store).await.expect("create");
        store.fail_run(Method::LoadRun, run.id, 5);
        store.fail_run(Method::CommitRun, run.id, 5);
        assert!(store.load_run(run.id).await.is_err());
        store.heal(Method::LoadRun);
        assert!(store.load_run(run.id).await.expect("healed").is_some());
        let update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
        let err = store
            .commit_run(run.id, 1, update)
            .await
            .expect_err("another method's run-scoped script is kept");
        assert!(is_injected(&err));
        assert_eq!(store.injected(Method::LoadRun), 1);
    }

    #[tokio::test]
    async fn heal_all_stops_every_fault_and_keeps_the_counters() {
        let store = faulty();
        store.fail_always(Method::CreateRun);
        store.fail_always(Method::ClaimDue);
        assert!(create(&store).await.is_err());
        store.heal_all();
        assert!(create(&store).await.is_ok());
        let claimed = store
            .claim_due(
                &["fault-test".to_owned()],
                "w",
                adam_core::ClaimScope::Any,
                &[],
                adam_core::store::now(),
                Duration::from_secs(5),
                1,
            )
            .await
            .expect("claim passes through");
        assert_eq!(claimed.len(), 1);
        assert_eq!(store.claimed(claimed[0].run.id), 1);
        assert_eq!(store.injected(Method::CreateRun), 1);
    }

    #[tokio::test]
    async fn injected_errors_are_distinguishable_from_real_ones() {
        let store = faulty();
        let real = store.load_run(RunId::new()).await;
        assert!(matches!(real, Ok(None)));
        let err = store
            .commit_run(RunId::new(), 1, RunUpdate::new(RunStatus::Done, json!({})))
            .await
            .expect_err("no such run");
        assert!(!is_injected(&err), "{err}");
    }
}
