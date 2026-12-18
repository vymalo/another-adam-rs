# Use

The contract is [`docs/api/questions-v1.md`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md)
of another-agentic-system, with its [part 2](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1/2-answers-and-helpers.md).
It wins over this page.

The crate is pure: `serde`, `serde_json` and `adam-error`, no `tokio`, no I/O, no lock. It builds for
`wasm32-unknown-unknown`, iOS and Android, and CI checks all three. The tool that asks a set is `questions` of [`adam-ui`](../../adam-ui/README.md).

## Use

```rust
use adam_questions::{validate_answers, Answers, QuestionSet};

let set: QuestionSet = serde_json::from_str(set_json)?; // refuses an unknown kind or a member of another kind
set.validate()?;                                        // the set's own limits
set.check_attachments(|file_id| thread.has_file(file_id))?;

let schema = set.response_schema();                     // the `responseSchema` of the interrupt

let answers: Answers = serde_json::from_str(answer_json)?;
validate_answers(&set, &answers, |file_id| thread.has_file(file_id))?; // an AnswerError is the 422 body
```
