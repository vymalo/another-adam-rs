# Where it sits (2)

* `source_conformance!(make)` generates one `#[tokio::test]` per source case (7). `make` is a path
  to `async fn(Vec<SeedRun>) -> Option<Box<dyn RunSource>>`: it puts the seeded runs where a fresh
  source reads them and returns the source. `None` skips the suite (and fails under
  `ADAM_TEST_REQUIRE_DB=1`, see `adam_core::testing`).
* `sink_conformance!(make)` generates one per sink case (5). `make` is a path to
  `async fn() -> Option<SinkFixture>`.
* `SeedRun { id, agent, conversation_id, status, artifacts, state }`, `SeedRun::new(agent, status, state)`,
  `SeedRun::done(agent, text)`, `.with_artifact(RunArtifact)`: a run a case needs. `artifacts` are its JSON
  artifacts (ADR 0087, slice E4), which the source yields as `meta.artifacts`: **a maker must store them**, or the new
  case `a_run_keeps_its_json_artifacts_in_order` fails. Every seed has a conversation id of its own and
  is `done` or `failed`. `SeedState` (closed): `Conversation(Box<Conversation>)` (yielded),
  `Other(Value)` (a readable state that is not a conversation: `not_a_conversation`),
  `Unreadable` (a corrupt document: `unreadable`).
* `conversation(text)`: the conversation of one model call the seeds use.
