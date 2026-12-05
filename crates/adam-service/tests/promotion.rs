//! `with_promotion` (ADR 0096 decisions 7 to 9): the run of the promotion pass is registered on the
//! agent's runtime and starts from the deployment's cron.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_core::{DynStore, MemoryStore};
use adam_memory::{PassError, PassInput, PassReport, PromotionPass};
use adam_runtime::Runtime;
use adam_schedule::{PromotionReconciled, reconcile_promotion};
use adam_service::{Agents, PromotionRun, with_promotion};
use async_trait::async_trait;

struct Quiet;

#[async_trait]
impl PromotionPass for Quiet {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        Ok(PassReport::new(0, input.next_watermark()))
    }
}

fn run() -> PromotionRun {
    PromotionRun {
        pass: Arc::new(Quiet),
        schedule: "0 */6 * * *".to_owned(),
        audience: "helper".to_owned(),
        timeout: Duration::from_secs(60),
    }
}

/// The agent's registration also registers the promotion run: without it a start of
/// `helper/adam.promotion` is refused as an unknown agent, with it the run starts, and a second
/// reconcile keeps it.
#[tokio::test]
async fn the_promotion_run_is_registered_beside_the_agent() {
    let agents = with_promotion(Agents::new("helper", |builder| builder), run());
    let store: DynStore = Arc::new(MemoryStore::new());
    let runtime: Runtime = (agents.register)(Runtime::builder(store)).build();
    let first = reconcile_promotion(&runtime, "helper", "0 */6 * * *", "helper")
        .await
        .expect("the promotion agent is registered");
    assert!(matches!(first, PromotionReconciled::Started));
    let again = reconcile_promotion(&runtime, "helper", "0 */6 * * *", "helper")
        .await
        .expect("a second reconcile");
    assert!(matches!(again, PromotionReconciled::Kept));
}

/// Without `with_promotion` the same registration knows no promotion run.
#[tokio::test]
async fn without_it_there_is_no_promotion_run() {
    let agents = Agents::new("helper", |builder| builder);
    let store: DynStore = Arc::new(MemoryStore::new());
    let runtime: Runtime = (agents.register)(Runtime::builder(store)).build();
    assert!(
        reconcile_promotion(&runtime, "helper", "0 */6 * * *", "helper")
            .await
            .is_err()
    );
}
