//! The harness must fail a scenario with a failed, undefined or missing step, and pass a good one.
//! The fixtures sit outside `features/`, so nextest never lists them as scenarios.

use std::path::Path;

use adam_scenarios::harness::{Found, run_one, run_trial};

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

fn pending(scenario: &str) -> Found {
    Found {
        tags: vec!["pending".to_owned()],
        ..fixture(scenario)
    }
}

#[test]
fn a_pending_scenario_that_fails_on_a_step_is_expected_red() {
    assert_eq!(run_trial(&pending("a step fails")), Ok(()));
    assert_eq!(run_trial(&pending("a step has no definition")), Ok(()));
}

#[test]
fn a_pending_scenario_that_passes_fails() {
    let err = run_trial(&pending("passes")).expect_err("green but tagged pending");
    assert!(err.contains("remove the tag"), "{err}");
}

#[test]
fn a_pending_scenario_that_matches_nothing_fails() {
    let err = run_trial(&pending("a name nobody wrote")).expect_err("nothing ran");
    assert!(err.contains("no scenario matched"), "{err}");
}

#[test]
fn an_untagged_failing_scenario_still_fails_through_run_trial() {
    assert!(run_trial(&fixture("a step fails")).is_err());
}
