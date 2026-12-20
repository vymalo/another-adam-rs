# adam-scenarios

Gherkin scenarios that cross crates. Each scenario is one test, so `cargo nextest run -p adam-scenarios` lists, filters and times them one by one. The crate publishes nothing.

- `features/<area>/<name>.feature`: the scenarios.
- `src/steps.rs`, `src/uploads.rs` and `src/world.rs`: the steps and the state they share. `uploads.rs` holds the `uploads/v1` steps and the fakes they drive the client against.
- `src/harness.rs`: finds the scenarios and runs one through cucumber.
- `tests/scenarios.rs`: the `harness = false` test binary. libtest-mimic gives it `--list`, `--exact` and `--nocapture`.

| Rule | Where |
|---|---|
| Test name | `area::feature_file::scenario_name`, lower case, `_` between words |
| `@linux`, `@macos`, `@windows` | the scenario is listed only on that system |
| `@pending` | the scenario runs and must fail on a step; if it passes, the test fails until the tag is removed |
| A step fails, is skipped or has no definition | the test fails |
| No scenario matches | the test fails |
| Scenario outline | one test; every row runs |

Run with `cargo nextest run -p adam-scenarios`, `cargo test -p adam-scenarios` or `cargo xtask ci scenarios`. How to add one: [write a scenario](../../docs/how-to/testing/write-a-scenario.md).

Environment variables: none. Dependencies: `cucumber`, `libtest-mimic`, `wiremock` and `adam-mcp-testkit` (the fakes), and the crates the steps call (`adam-error`, `adam-engine`, `adam-admission-local`, `adam-budget`, `adam-ui`, `adam-mcp`, `adam-runtime`, `adam-llm-agent`, `adam-a2a-runtime`).

The `uploads` area (`features/uploads/upload.feature`) checks the agent's side of `uploads/v1`: a slot for a file over the inline limit, the `PUT` with the signed headers, a refused or expired slot, and that no URL, signature or upload id reaches the model or the log. The log check reads the lines of adam's crates and `reqwest`; `rmcp` prints the slot in its own `TRACE` lines, so those are left out.

The `resources` area (`features/resources/report.feature`, steps in `src/resources.rs`) checks `resources/v1` (ADR 0117): an engine over the real local admission, its report mapped by `adam_a2a_runtime::resources_report` (limits and seats held, `null` for no ceiling, camelCase keys, no device), and who is a recipient.

A `@pending` scenario is a guardrail written before the code: it states a behaviour that is not built, and it stays red on purpose. The work that builds it removes the tag in the same pull request. A pending scenario that ran nothing (a renamed one) still fails.
