//! The fault sweep (ADR 0095, T3a, layer 1): a fault at **every call index, in both modes**, of a scripted
//! run, and after each one the store must hold a state the reference model allows, and the next call must work.
//!
//! A script is a list of [`Op`]s: a hand-written one that touches every method, then `ADAM_TEST_CASES`
//! generated ones. It is run once without a fault, through a [`FaultyStore`](crate::fault::FaultyStore),
//! to count its store calls, `K`. Then for each call `n` in `1..=K` and each [`FaultMode`] it is
//! run again with [`fail_nth(n, mode)`](crate::fault::FaultyStore::fail_nth), on fresh agent names:
//!
//! * **Before** (a request lost): the call never reached the store. The model stays as it was.
//! * **After** (an acknowledgement lost): the call was performed and the caller saw an error. The
//!   model applies the call.
//!
//! Then every run is read back whole and compared with the model (the run, its header and lease, its
//! journal, its push configurations, every body generation): a **torn** state, such as a head
//! without its body, a blob reference without its commit or a journal entry without its run, is
//! neither the state before nor the one after, and shows. Then the call is made **again**, as the
//! runtime does: a retry of a commit with its write key must answer the recorded result and change
//! nothing (K1), and a retry of a call that was not performed must apply it once. The script goes
//! on, and the whole state is compared at the end.
//!
//! A `claim_due` whose acknowledgement was lost leased runs the caller never heard of: they are found
//! by the headers and checked against what a claim may take. The lease of a push configuration cannot be
//! read back, so after such a loss the clock of the case moves past the longest ttl and the lease is
//! not checked (a limit of the model, written in the agent page).
//!
//! What a failure prints: the fault, the call index and the method, the step, the state found
//! against the model's, and the line that replays exactly that fault.
//!
//! Environment: `ADAM_TEST_SEED` (as the property; `random` takes the clock), `ADAM_TEST_CASES`
//! (generated scripts, at most `ADAM_TEST_FAULT_SCRIPTS`, default 8), `ADAM_TEST_MAX_OPS` (the longest
//! script, at most `ADAM_TEST_FAULT_MAX_OPS`, default 30; a script has half to all of it); `ADAM_TEST_FAULT_SCRIPT` (`canonical` or a case number),
//! `ADAM_TEST_FAULT_CALL` and `ADAM_TEST_FAULT_MODE` (`before` or `after`) replay one fault.

use super::*;

/// What one run of a script found.
struct Outcome {
    /// Store calls the operations made (the final comparison is not counted), faults and retries included.
    calls: u64,
    struck: Option<crate::fault::Strike>,
    result: Result<(), Failure>,
}

/// The script every adapter runs: one of each call, and the paths that need a state to exist (a
/// append, a compaction, a collected generation, a push claim, a terminal commit).
fn canonical(mode: Mode, caps: Caps) -> Vec<Op> {
    use Op::{
        Advance, BodyList, Claim, Commit, Count, Create, GcBody, GetBlob, Head, Header, JournalGet,
        JournalList, JournalPut, List, Load, Open, PushClaim, PushCommit, PushDelete, PushList,
        PushPut, PutBlob, Release, ReleaseWorker, Renew, Until,
    };
    let body = |compact, grow| caps.bodies.then_some((compact, grow));
    let commit = |run, ver, status, state, keyed, blobs: Vec<u8>, body| Commit {
        run,
        ver,
        status,
        wake: None,
        state,
        keyed,
        blobs,
        body,
    };
    let mut ops = vec![
        Create {
            reuse: None,
            agent: 0,
            conv: Some(0),
            status: 0,
            wake: None,
            parent: None,
            state: 1,
        },
        Create {
            reuse: None,
            agent: 0,
            conv: Some(1),
            status: 0,
            wake: None,
            parent: Some(0),
            state: 2,
        },
        Open(0, 0),
        Claim {
            agents: 0,
            worker: 0,
            pinned: false,
            busy: vec![],
            ttl: 1,
            limit: 2,
        },
        // A head with its body (the state nulled: the head and the rows are the run), then an
        // append to it, then the same append sent again.
        commit(0, 0, 0, 2, true, vec![], body(false, 1)),
        commit(0, 0, 0, 3, true, vec![], body(false, 2)),
        JournalPut {
            run: 0,
            seq: 0,
            pick: 0,
            name: 0,
            ok: true,
            payload: 1,
            signed: false,
        },
        JournalPut {
            run: 0,
            seq: 0,
            pick: 0,
            name: 1,
            ok: false,
            payload: 2,
            signed: true,
        },
        JournalGet(0, 0),
        JournalList(0),
        Renew(0, 0, 1),
        Advance(1),
        PushPut(0, 0, 1),
        PushPut(1, 1, 2),
        PushClaim {
            agents: 0,
            worker: 1,
            ttl: 1,
            limit: 2,
        },
        PushCommit {
            run: 0,
            id: 0,
            ver: 0,
            state: 1,
            attempts: 1,
            next: 1,
        },
        PushList(0),
        // A stale commit (refused), a commit with no write key, then a compaction: a new generation.
        commit(1, 3, 0, 4, true, vec![], None),
        commit(1, 0, 0, 5, false, vec![], None),
        commit(0, 0, 1, 4, true, vec![], body(true, 1)),
        BodyList(0, 0),
        GcBody(0, 0, true),
    ];
    if mode == Mode::Sweep && caps.blobs {
        ops.extend([
            PutBlob(0),
            PutBlob(1),
            commit(1, 0, 0, 6, true, vec![0, 1], None),
            GetBlob(0),
            Op::BlobStored(1),
        ]);
    }
    ops.extend([
        commit(1, 0, 2, 7, true, vec![], None),
        PushDelete(0, 0),
        Release(0, 0),
        Release(1, 0),
    ]);
    if caps.worker_leases {
        ops.push(ReleaseWorker(0));
    }
    ops.extend([
        Load(0),
        Head(0),
        Header(0),
        Until(0),
        Count(0, 0, 0),
        List(0, 0, 0),
        Open(0, 0),
    ]);
    if mode == Mode::Sweep {
        ops.push(Op::PurgeFinished(0, true));
        if caps.blobs {
            ops.push(Op::PurgeBlobs(true));
        }
    }
    ops
}

/// Run `ops` once, with a fault at call `fault.0` in mode `fault.1`, or none.
async fn once(
    store: &DynStore,
    caps: Caps,
    mode: Mode,
    seed: u64,
    ops: &[Op],
    fault: Option<(u64, FaultMode)>,
) -> Outcome {
    let faulty = Arc::new(FaultyStore::new(store.clone()));
    let wrapped: DynStore = faulty.clone();
    let mut exec = Exec::new(wrapped, caps, seed);
    exec.fault = Some(faulty.clone());
    if mode == Mode::Sweep {
        // The sweeps are global: start from a database with no unreferenced blob of anyone's.
        if let Err(e) = store.purge_blobs(ts(exec.cut)).await {
            return Outcome {
                calls: 0,
                struck: None,
                result: Err(Failure {
                    step: 0,
                    message: format!("the initial sweep failed: {e}"),
                }),
            };
        }
    }
    if let Some((n, fault_mode)) = fault {
        faulty.fail_nth(n, fault_mode);
    }
    for (i, op) in ops.iter().enumerate() {
        if let Err(message) = exec.step(op).await {
            return Outcome {
                calls: faulty.total_calls(),
                struck: faulty.struck(),
                result: Err(Failure {
                    step: i,
                    message: format!("step {i} {op:?}: {message}"),
                }),
            };
        }
    }
    let calls = faulty.total_calls();
    let result = exec.final_state(mode).await.map_err(|message| Failure {
        step: ops.len(),
        message,
    });
    Outcome {
        calls,
        struck: faulty.struck(),
        result,
    }
}

fn mode_name(mode: FaultMode) -> &'static str {
    match mode {
        FaultMode::Before => "before (a request lost)",
        FaultMode::After => "after (an acknowledgement lost)",
    }
}

struct Script {
    label: String,
    seed: u64,
    ops: Vec<Op>,
}

/// Sweep every call index and both modes of every script, and panic on the first state the
/// model does not allow.
///
/// # Panics
///
/// When the store holds a state the model does not allow after a fault, or the next call fails.
pub async fn run(store: DynStore, caps: Caps, mode: Mode, test_name: &str) {
    store.migrate().await.expect("migrate");
    let cases = env_u64("ADAM_TEST_CASES").unwrap_or(32);
    let scripts = env_u64("ADAM_TEST_FAULT_SCRIPTS").unwrap_or_else(|| cases.min(8));
    let max_ops = env_u64("ADAM_TEST_MAX_OPS").unwrap_or(20);
    let max_ops = usize::try_from(env_u64("ADAM_TEST_FAULT_MAX_OPS").unwrap_or(max_ops.min(30)))
        .unwrap_or(30)
        .max(1);
    let base = match std::env::var("ADAM_TEST_SEED").ok().as_deref() {
        Some("random") => splitmix(
            u64::try_from(wall_now().0.as_nanosecond() & i128::from(u64::MAX)).unwrap_or(1),
        ),
        _ => env_u64("ADAM_TEST_SEED").unwrap_or(1),
    };
    let only_script = std::env::var("ADAM_TEST_FAULT_SCRIPT").ok();
    let only_call = env_u64("ADAM_TEST_FAULT_CALL");
    let only_mode = match std::env::var("ADAM_TEST_FAULT_MODE").ok().as_deref() {
        Some("before") => Some(FaultMode::Before),
        Some("after") => Some(FaultMode::After),
        _ => None,
    };
    eprintln!(
        "store_faults {test_name}: seed={base} generated_scripts={scripts} max_ops={max_ops} mode={mode:?} caps={caps:?}"
    );

    let mut all = vec![Script {
        label: "canonical".to_owned(),
        seed: base,
        ops: canonical(mode, caps),
    }];
    for i in 0..scripts {
        let seed = case_seed(base, i);
        all.push(Script {
            label: format!("generated {i}"),
            seed,
            ops: sequence(mode, caps, seed, (max_ops / 2).max(1), max_ops),
        });
    }

    let started = std::time::Instant::now();
    let (mut total_calls, mut total_faults) = (0_u64, 0_u64);
    for (index, script) in all.iter().enumerate() {
        let id = if index == 0 {
            "canonical".to_owned()
        } else {
            (index - 1).to_string()
        };
        if only_script.as_deref().is_some_and(|s| s != id) {
            continue;
        }
        let script_started = std::time::Instant::now();
        // No fault: the run the others are compared with must agree with the model itself.
        let clean = once(&store, caps, mode, script.seed, &script.ops, None).await;
        if let Err(f) = &clean.result {
            panic!(
                "the script {} disagrees with the model before any fault was injected\n{}",
                script.label, f.message
            );
        }
        let calls = clean.calls;
        let mut faults = 0_u64;
        for n in 1..=calls {
            if only_call.is_some_and(|c| c != n) {
                continue;
            }
            for fault_mode in [FaultMode::Before, FaultMode::After] {
                if only_mode.is_some_and(|m| m != fault_mode) {
                    continue;
                }
                faults += 1;
                let out = once(
                    &store,
                    caps,
                    mode,
                    script.seed,
                    &script.ops,
                    Some((n, fault_mode)),
                )
                .await;
                let found = match (&out.result, out.struck) {
                    (Err(f), _) => Some(f.message.clone()),
                    (Ok(()), None) => Some(format!(
                        "the fault never struck: the run made {} calls, the clean run {calls}",
                        out.calls
                    )),
                    (Ok(()), Some(_)) => None,
                };
                if let Some(message) = found {
                    let struck = out.struck.map_or_else(
                        || "it never struck".to_owned(),
                        |s| {
                            format!(
                                "it struck {:?}{}",
                                s.method,
                                s.run.map_or(String::new(), |r| format!(" about run {r}"))
                            )
                        },
                    );
                    let mode_text = match fault_mode {
                        FaultMode::Before => "before",
                        FaultMode::After => "after",
                    };
                    let step = out.result.as_ref().err().map_or_else(
                        || "none".to_owned(),
                        |f| format!("{} of {}", f.step, script.ops.len()),
                    );
                    let listing: String = script
                        .ops
                        .iter()
                        .enumerate()
                        .map(|(i, op)| format!("  {i:>3}: {op:?}\n"))
                        .collect();
                    panic!(
                        "the store holds a state the model does not allow after a fault, or the next call failed\n\
                         script: {} (seed {}), {} operations, {calls} store calls\n\
                         fault: {} on call {n} of {calls}; {struck}; failing step {step}\n\
                         replay: ADAM_TEST_SEED={base} ADAM_TEST_CASES={scripts} ADAM_TEST_MAX_OPS={max_ops} \
                         ADAM_TEST_FAULT_SCRIPT={id} ADAM_TEST_FAULT_CALL={n} ADAM_TEST_FAULT_MODE={mode_text} \
                         cargo nextest run --features stronger {test_name}\n\
                         state found:\n{message}\n\
                         script:\n{listing}",
                        script.label,
                        script.seed,
                        script.ops.len(),
                        mode_name(fault_mode),
                    );
                }
            }
        }
        total_calls += calls;
        total_faults += faults;
        eprintln!(
            "store_faults {test_name}: script {}: {} operations, {calls} store calls x 2 modes = {faults} faults, every state allowed and every next call worked, {:.1?}",
            script.label,
            script.ops.len(),
            script_started.elapsed()
        );
    }
    eprintln!(
        "store_faults {test_name}: {} scripts, {total_calls} calls, {total_faults} faults, no divergence, {:.1?}",
        all.len(),
        started.elapsed()
    );
}
