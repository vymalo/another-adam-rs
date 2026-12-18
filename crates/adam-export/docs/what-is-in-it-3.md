# What is in it (3)

| `RunMeta`, `RunMeta::of(&RunRecord, error)`, `.with_artifacts(..)` | A run's bookkeeping without its state: id, agent, conversation id, parent, status, times, error, and its JSON artifacts (`artifacts: Vec<RunArtifact>`, what the outcome is read from; `of` leaves it empty). The field is new: **breaking** for a `RunMeta { .. }` literal outside the crate. |
| `RunArtifact::new(name, mime_type, data)`, `RunArtifact::json(name, data)` | One JSON artifact of a run, as it committed it. `#[non_exhaustive]`. |
| `pull_requests_of(&[RunArtifact], &Pseudonyms) -> Vec<PullRequestOutcome>`, `checks_of(&[RunArtifact]) -> Option<ChecksOutcome>` | What a run delivered, read from the artifacts of the outcome contract (*The outcome contract*). Pure. |
| `PULL_REQUEST_ARTIFACT`, `CHECKS_ARTIFACT`, `JSON_MEDIA_TYPE` | The contract's names: `pull_request`, `checks`, `application/json`. |
| `ExportOptions` | `new(Pseudonyms)`, then `.scrub(..)` (the deployment's secrets), `.include_reasoning(bool)`, `.current(agent, RequestShape)` (the agent's current prompt and tools), `.samples(Samples)` and `.max_tokens(Option<u32>)` (the driver leaves out a record over it, whole). |
| `RequestShape` | A system prompt and a list of `ToolSpec`, as the export passes them. |
