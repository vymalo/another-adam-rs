//! The state a scenario's steps share. One `World` per scenario; scenarios share nothing.

use std::convert::Infallible;

use adam_error::ErrorClass;
use cucumber::World;

#[derive(Debug, Default)]
pub struct ScenarioWorld {
    pub class: Option<ErrorClass>,
    /// The state of the `uploads/v1` scenarios.
    pub uploads: crate::uploads::Rig,
}

// By hand, not `#[derive(World)]`: cucumber's macros expand to `std::sync::LazyLock`, which ADR 0101 bans.
impl World for ScenarioWorld {
    type Error = Infallible;

    async fn new() -> Result<Self, Self::Error> {
        Ok(Self::default())
    }
}
