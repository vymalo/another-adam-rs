//! The CPU guard's hands: how the guard of the run pods (`adam-env-kubernetes`) stops a run.
//!
//! The environment sits below the runtime, so it asks through a port ([`RunStopper`]). This is the
//! coder's side of it: the **existing cancel path**, [`Runtime::cancel`], over the store the service
//! connected. It writes the run's failure (`cancelled: cpu_guard`) in one commit, as an A2A
//! `CancelTask` does; a worker stepping the run, here or in another replica, sees the run turn
//! terminal and stops its step (its cancel watch). A run that is over already is not an error.
//! The A2A server says the reason as a code, `adam.stop: "cpu_guard"`
//! ([`adam_a2a::STOP_METADATA_KEY`]).

use std::sync::Arc;

use adam_core::{DynStore, RunId};
use adam_env_kubernetes::{KubeEnvironment, RunStopper};
use adam_runtime::{Runtime, RuntimeError};
use adam_workspace::EnvError;
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// Cancels runs through the runtime's own cancel.
pub struct RuntimeStopper {
    runtime: Runtime,
}

impl RuntimeStopper {
    /// A stopper over `store`. The runtime built here holds no agent and steps nothing: it only
    /// writes the cancel, which the process's real worker sees.
    pub fn new(store: DynStore) -> Self {
        Self {
            runtime: Runtime::builder(store).build(),
        }
    }
}

#[async_trait]
impl RunStopper for RuntimeStopper {
    async fn stop(&self, run: &str, reason: &str) -> Result<(), EnvError> {
        let Ok(id) = run.parse::<uuid::Uuid>() else {
            // Not a run of the store (a test's id, or another producer's): nothing to cancel.
            return Ok(());
        };
        match self.runtime.cancel(RunId(id), reason).await {
            Ok(()) | Err(RuntimeError::NotFound(_)) => Ok(()),
            Err(e) => Err(EnvError::Unavailable(adam_error::report(&e))),
        }
    }
}

/// The guard as a worker component: gives the environment its stopper, then sweeps until `stop`.
///
/// # Errors
///
/// None: the guard logs what fails and carries on.
pub async fn run(
    environment: KubeEnvironment,
    store: DynStore,
    stop: CancellationToken,
) -> Result<(), adam_error::BoxError> {
    environment.set_stopper(Arc::new(RuntimeStopper::new(store)));
    tokio::select! {
        () = environment.guard_loop() => {}
        () = stop.cancelled() => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The guard and the A2A server sit in crates that do not know each other. The server sends
    /// the code of a stop only for this reason, so the two words must stay one.
    #[test]
    fn the_guards_reason_is_the_code_the_a2a_server_sends() {
        assert_eq!(adam_env_kubernetes::STOP_REASON, adam_a2a::STOP_CPU_GUARD);
    }
}
