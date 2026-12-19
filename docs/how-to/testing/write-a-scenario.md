# Testing: write a scenario

Part of [testing](../testing.md). A scenario is a Gherkin test that crosses crates. Each one is its own test under `cargo nextest`.

1. Pick an area, a folder under `crates/adam-scenarios/features/`. Add `<name>.feature` there.
2. Write the scenario.

   ```gherkin
   Feature: an error class tells the caller what to do
     Scenario: a bad input is permanent
       Given an error of class "Invalid"
       Then the error is permanent
   ```

3. Add a step for each line in `crates/adam-scenarios/src/steps.rs`: a function and a regex, registered by hand in `collection()`. The `#[given]` macros are banned (ADR 0101). A step calls real code. A step that only reads back what it just set is not a test.
4. Keep state in `ScenarioWorld` (`src/world.rs`). Scenarios share nothing: use an ephemeral port and a temporary directory.
5. Limit a scenario to one system with `@linux`, `@macos` or `@windows`. On another system it is not listed.
6. To state a behaviour before it is built, tag the scenario `@pending`. It runs and must fail; the change that builds the behaviour removes the tag.
7. Run it.

   ```sh
   cargo nextest run -p adam-scenarios
   cargo xtask ci scenarios
   ```

The test name is `area::feature_file::scenario_name`, in lower case with `_` between words. Two scenarios may not share one. A scenario outline is one test: its rows run together.

A test fails when a step fails, is skipped or has no definition, and when no scenario matched.
