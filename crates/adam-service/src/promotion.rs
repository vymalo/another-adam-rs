//! [`with_promotion`]: put the promotion pass of a deployment on the runtime of a binary (ADR 0096
//! decisions 7 to 9).
//!
//! The pass is a scheduled run (ADR 0060). Two things make it run: the runtime that steps the
//! agent's runs registers [`PromotionAgent`], and a worker component makes the one open run match
//! the deployment's cron at start ([`promotion_until_stopped`]). Both binaries add both here, so
//! they cannot drift.

use std::time::Duration;

use adam_memory::DynPromotionPass;
use adam_schedule::{PromotionAgent, promotion_until_stopped};

use crate::Agents;

/// What a deployment that switched the pass on asked for, with the pass its binary built.
pub struct PromotionRun {
    /// The pass: the built-in one or the delegating one.
    pub pass: DynPromotionPass,
    /// The cron the pass runs on (`MEMORY_PROMOTION_SCHEDULE`), evaluated in UTC.
    pub schedule: String,
    /// The audience this process's L1 problems are filed under.
    pub audience: String,
    /// How long one pass may take (`MEMORY_PROMOTION_TIMEOUT`).
    pub timeout: Duration,
}

/// `agents` with the promotion run of its agent registered and scheduled.
///
/// Only the roles that run workers use either half: a control plane runs no worker component and
/// steps no run.
#[must_use]
pub fn with_promotion(mut agents: Agents, run: PromotionRun) -> Agents {
    let agent = agents.name.clone();
    let promotion = PromotionAgent::new(agent.clone(), run.pass.clone()).timeout(run.timeout);
    let register = std::mem::replace(&mut agents.register, Box::new(|builder| builder));
    agents.register = Box::new(move |builder| register(builder).agent(promotion));
    agents.worker_component("promotion", move |store, stop| async move {
        promotion_until_stopped(store, agent, run.pass, run.schedule, run.audience, stop)
            .await
            .map_err(Into::into)
    })
}
