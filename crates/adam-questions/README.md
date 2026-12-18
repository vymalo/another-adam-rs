# adam-questions

The question set and its answer of the `questions/v1` A2A extension
(`https://agents.vymalo.com/a2a/extensions/questions/v1`): the types, the checks with their closed error codes, the
JSON Schema of a set's answers, and the test vectors every implementation shares.

The contract is [`questions-v1.md`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md)
of another-agentic-system (and its `questions-v1/2-answers-and-helpers.md`). It wins over this page.

The crate is pure: `serde`, `serde_json`, `adam-error`. No `tokio`, I/O or lock. It builds for
`wasm32-unknown-unknown`, iOS and Android, and CI checks all three. The tool that asks a set is `questions` of
[`adam-ui`](../adam-ui/README.md).

```rust
use adam_questions::{validate_answers, Answers, QuestionSet};
let set: QuestionSet = serde_json::from_str(set_json)?; // refuses an unknown kind
set.validate()?;                                        // the set's own limits
let schema = set.response_schema();                     // the `responseSchema` of the interrupt
let answers: Answers = serde_json::from_str(answer_json)?;
validate_answers(&set, &answers, |file_id| thread.has_file(file_id))?; // an AnswerError is the 422 body
```

Both errors implement `adam_error::Classify`. Every code is `Invalid` except `not_pending` (`Rejected`: the answer is
well formed, but the thread no longer waits). A new code fails to compile until it has a name and a class.

[API](docs/api.md) · [Choices where the contract is silent](docs/choices.md) · [Tests](docs/tests.md)
