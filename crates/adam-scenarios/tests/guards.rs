//! The harness must fail a scenario with a failed, undefined or missing step, and pass a good one.
//! The fixtures sit outside `features/`, so nextest never lists them as scenarios.

use std::path::Path;

use adam_scenarios::harness::{Found, run_one};

fn fixture(scenario: &str) -> Found {
    Found {
        area: "fixtures".to_owned(),
        file: "guards".to_owned(),
        scenario: scenario.to_owned(),
        path: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/guards.feature"),
        tags: Vec::new(),
    }
}

#[test]
fn a_good_scenario_passes() {
    assert_eq!(run_one(&fixture("passes")), Ok(()));
}

#[test]
fn a_failed_step_fails() {
    let err = run_one(&fixture("a step fails")).expect_err("the step fails");
    assert!(err.contains("1 step(s) failed"), "{err}");
}

#[test]
fn an_undefined_step_fails() {
    let err = run_one(&fixture("a step has no definition")).expect_err("no definition");
    assert!(err.contains("skipped or undefined"), "{err}");
}

#[test]
fn a_scenario_that_matches_nothing_fails() {
    let err = run_one(&fixture("a name nobody wrote")).expect_err("nothing matched");
    assert!(err.contains("no scenario matched"), "{err}");
}
