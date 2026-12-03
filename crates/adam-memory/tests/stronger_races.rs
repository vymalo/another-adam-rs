//! ADR 0095, T6: the in-folder L1 adapter under 32 writers.
//!
//! A folder belongs to one process (its gate is the adapter's own, ADR 0081 decision 2), so both handles of a case are
//! the one adapter: the writers race on its gate and on the files, as the tool calls of one agent do.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_memory::{DynSiMemory, FolderSiMemory};
use adam_memory_testkit::stronger::races::{self, Load, Pair};

macro_rules! cases {
    ($($case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
            async fn $case() {
                let dir = tempfile::tempdir().unwrap();
                let plan = races::si_plan();
                let memory: DynSiMemory =
                    Arc::new(FolderSiMemory::open(dir.path(), plan.settings.clone()).unwrap());
                let pair = Pair { first: memory.clone(), second: memory };
                races::si_memory::$case(pair, plan, Load::from_env()).await;
            }
        )*
    };
}

cases!(
    the_scope_limit_holds_under_writers,
    the_attempt_limit_holds_under_writers,
    a_retried_record_lands_once_under_writers,
    the_first_observation_is_the_record_under_writers,
    two_scopes_racing_never_cross,
);
