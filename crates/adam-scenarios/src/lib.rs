//! Gherkin scenarios that cross crates, one test per scenario under `cargo nextest` (see the README).

#[cfg(windows)]
pub mod confine;
pub mod harness;
pub mod resources;
pub mod steps;
pub mod uploads;
pub mod world;
