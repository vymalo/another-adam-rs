//! The state a scenario's steps share. One `World` per scenario; scenarios share nothing.

use std::convert::Infallible;
use std::fmt;
use std::sync::Arc;

use adam_engine::adam_model::MockModel;
use adam_engine::{Engine, EngineError};
use adam_error::ErrorClass;
use cucumber::World;

/// An embedded engine over a scripted model, and what its last `send` answered.
pub struct EngineRun {
    pub engine: Engine,
    pub model: Arc<MockModel>,
    /// `Ok` once the run the message started has ended.
    pub sent: Option<Result<(), EngineError>>,
}

impl fmt::Debug for EngineRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineRun")
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub struct ScenarioWorld {
    pub class: Option<ErrorClass>,
    pub engine: Option<EngineRun>,
    /// The state of the `uploads/v1` scenarios.
    pub uploads: crate::uploads::Rig,
    /// The state of the `resources/v1` scenarios.
    pub resources: crate::resources::Rig,
    /// The state of the `confine` scenarios (Windows).
    #[cfg(windows)]
    pub confine: crate::confine::Rig,
}

// By hand, not `#[derive(World)]`: cucumber's macros expand to `std::sync::LazyLock`, which ADR 0101 bans.
impl World for ScenarioWorld {
    type Error = Infallible;

    async fn new() -> Result<Self, Self::Error> {
        Ok(Self::default())
    }
}
