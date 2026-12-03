//! Seeds, counts, shrinking and the case loop every property of this module shares.

use std::fmt::Debug;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

/// Why a case failed: the index of the step and what differed.
#[derive(Debug)]
pub struct Failure {
    /// The step (0-based) whose answer differed, or the number of steps for the final state.
    pub step: usize,
    /// What the adapter said and what the model expected.
    pub message: String,
}

pub(crate) fn splitmix(seed: u64) -> u64 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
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

pub(crate) fn env_u64(name: &str) -> Option<u64> {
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

/// A name no earlier case, run or shrink step used: the tail of every scope, audience and agent a case
/// creates, so a case needs no cleanup and a replay never meets the rows of the run it replays.
#[must_use]
pub fn fresh(seed: u64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "t{seed}-{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Play `cases` sequences of up to `ADAM_TEST_MAX_OPS` operations through `run_case`, which gets the case's seed
/// and the sequence and answers the first divergence. A failing sequence is shrunk, then reported with its seed
/// and the replay line.
///
/// # Panics
///
/// When the adapter and the model disagree.
pub(crate) async fn drive<Op, F, Fut>(
    suite: &str,
    test_name: &str,
    ops: BoxedStrategy<Op>,
    mut run_case: F,
) where
    Op: Clone + Debug + 'static,
    F: FnMut(u64, Vec<Op>) -> Fut,
    Fut: Future<Output = Result<(), Failure>>,
{
    let cases = env_u64("ADAM_TEST_CASES").unwrap_or(32);
    let max_ops = usize::try_from(env_u64("ADAM_TEST_MAX_OPS").unwrap_or(20))
        .unwrap_or(20)
        .max(1);
    // Fixed unless asked: a default run is the same run everywhere. `ADAM_TEST_SEED=random` takes the clock.
    let base = match std::env::var("ADAM_TEST_SEED").ok().as_deref() {
        Some("random") => splitmix(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| {
                    u64::try_from(d.as_nanos() & u128::from(u64::MAX)).unwrap_or(1)
                }),
        ),
        _ => env_u64("ADAM_TEST_SEED").unwrap_or(1),
    };
    let started = std::time::Instant::now();
    eprintln!("{suite} {test_name}: seed={base} cases={cases} max_ops={max_ops}");
    let strategy = proptest::collection::vec(ops, 1..=max_ops);
    let mut applied = 0_usize;
    for i in 0..cases {
        let seed = case_seed(base, i);
        let mut runner = runner_for(seed);
        let mut tree = strategy.new_tree(&mut runner).expect("a sequence");
        let original = tree.current();
        applied += original.len();
        let Err(first) = run_case(seed, original.clone()).await else {
            continue;
        };
        // Shrink: keep simplifying while it still fails, step back when it stops failing.
        let (mut best, mut failure) = (original.clone(), first);
        let mut budget = 300_u32;
        'shrink: while budget > 0 && tree.simplify() {
            loop {
                budget = budget.saturating_sub(1);
                let current = tree.current();
                match run_case(seed, current.clone()).await {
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
             seed: {seed} (case {i} of base seed {base}), max_ops {max_ops}\n\
             replay: ADAM_TEST_SEED={seed} ADAM_TEST_CASES=1 ADAM_TEST_MAX_OPS={max_ops} cargo nextest run --features stronger {test_name}\n\
             original sequence: {} operations; shrunk to {} (failing step {}):\n{listing}\n{}",
            original.len(),
            best.len(),
            failure.step,
            failure.message
        );
    }
    eprintln!(
        "{suite} {test_name}: {cases} cases, {applied} operations, no divergence, {:.1?}",
        started.elapsed()
    );
}

/// `a == b`, or the failure naming `what`.
pub(crate) fn same<T: PartialEq + Debug>(
    step: usize,
    what: &str,
    adapter: &T,
    model: &T,
) -> Result<(), Failure> {
    if adapter == model {
        Ok(())
    } else {
        Err(Failure {
            step,
            message: format!("{what}\n  adapter: {adapter:?}\n  model:   {model:?}"),
        })
    }
}

/// The name of an error's variant: what a case compares, since the adapters build the same refusal from
/// the same rules but a backend's own message differs.
pub(crate) fn kind(error: &adam_memory::MemoryError) -> String {
    let text = format!("{error:?}");
    text.split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_owned()
}
