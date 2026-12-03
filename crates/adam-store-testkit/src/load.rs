//! The knob of the race cases, in the default build: the conformance cases and the stronger suite share it.

/// How hard a case pushes.
#[derive(Clone, Copy, Debug)]
pub struct Load {
    /// Tasks started together in a round. More than the pool's connections on purpose.
    pub workers: usize,
    /// Rounds of a case (the heavy ones take a quarter, never fewer than 3).
    pub rounds: usize,
}

impl Load {
    /// The default load: 32 workers, 20 rounds.
    pub const DEFAULT: Load = Load {
        workers: 32,
        rounds: 20,
    };

    /// The load of a conformance case (ADR 0095, T7): `workers` as the case always had them, one round, so the
    /// default pull-request run costs what it did. The variables of the stronger runs scale it:
    /// `ADAM_TEST_RACE_WORKERS` replaces the workers and `ADAM_TEST_RACE_ROUNDS` repeats the case.
    pub fn smoke(workers: usize) -> Self {
        fn read(name: &str) -> Option<usize> {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|n| *n > 0)
        }
        Self {
            workers: read("ADAM_TEST_RACE_WORKERS").map_or(workers, |n| n.max(2)),
            rounds: read("ADAM_TEST_RACE_ROUNDS").unwrap_or(1),
        }
    }

    /// The load of the environment (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`).
    pub fn from_env() -> Self {
        fn read(name: &str, default: usize) -> usize {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
        }
        Self {
            workers: read("ADAM_TEST_RACE_WORKERS", Self::DEFAULT.workers).max(2),
            rounds: read("ADAM_TEST_RACE_ROUNDS", Self::DEFAULT.rounds),
        }
    }

    #[cfg_attr(not(feature = "stronger"), allow(dead_code))]
    pub(crate) fn heavy(self) -> usize {
        (self.rounds / 4).max(3)
    }
}
