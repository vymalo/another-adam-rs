# adam-questions

The question set and its answer of the `questions/v1` A2A extension
(`https://agents.vymalo.com/a2a/extensions/questions/v1`): the types, the checks with their closed error codes,
the JSON Schema of the answers of a set, and the test vectors every implementation shares.

The contract is [`docs/api/questions-v1.md`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md)
of another-agentic-system, with its [part 2](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1/2-answers-and-helpers.md).
It wins over this page.

The crate is pure: `serde`, `serde_json` and `adam-error`, no `tokio`, no I/O, no lock. It builds for
`wasm32-unknown-unknown`, iOS and Android, and CI checks all three. The tool that asks a set is `questions` of [`adam-ui`](../adam-ui/README.md).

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

| Item | What |
|---|---|
| `QuestionSet`, `Question`, `Spec`, `Kind`, `QuestionOption`, `FileRef`, `Explore`, `ExploreMode` | The set. `Kind` and `ExploreMode` are closed enums. `Question` is the contract's flat object; `Spec` holds the kind's own members, so a member of another kind cannot exist |
| `Answers`, `Answer`, `Investigate` | The answer: answered, Not now (`skipped`), or sent back (`investigate`). A member the contract does not define is kept in `unknown` and refused with `not_offered` |
| `QuestionSet::validate()` | The set's own limits. Returns `SetError` |
| `QuestionSet::check_attachments(f)` | Each attachment names a file of the thread (`f` says which ids are) |
| `validate_answers(&set, &answers, f)` | The checks of section 7. `f(file_id)` says whether a file is in the thread. Returns `AnswerError` |
| `validate_answers_with(&set, &answers, lookup)` | The same, and `lookup` may give a file's media type (`FileLookup::InThreadAs`), so `wrong_type` is checked. The answer holds file ids only, so `validate_answers` cannot see a type |
| `QuestionSet::response_schema()` | JSON Schema 2020-12 of the answers, built with `serde_json`: each entry takes the question's `prompt` as `title` and `description` as `description`, and declares the entry's `description` (the note, 2,000 characters). A guide: a range, a step and a file's type are for `validate_answers` |
| `AnswerCode`, `AnswerError` | The 18 codes of the contract, closed. `AnswerError` serialises to the 422 body `{code, question?, detail}` |
| `SetCode`, `SetError` | The codes of a set that breaks its own limits. The contract lists none; these are this crate's, closed the same way |
| `limits` | Every number of the limits table, as constants |
| `SET_MEDIA_TYPE`, `ANSWER_MEDIA_TYPE` | The media types of the two data parts |

Both errors implement `adam_error::Classify`. Every `SetCode` and every `AnswerCode` is `Invalid`, except
`not_pending`, which is `Rejected`: the answer is well formed, the thread no longer waits on the set. A new code fails
to compile until it has a name and a class.

## Choices where the contract is silent

- The checks run in the order of the contract's table. Where one rule fits two codes, the answer names the first.
- Numbers compare as exact decimals (no floating point), so `0.3` is on a step of `0.1`.
- A day is real in the proleptic Gregorian calendar, years `0000` to `9999`.
- An empty Other, note or required `text` value is refused (`not_offered`, `not_offered`, `missing_required`).
- A top-level `skipped` with `investigate` or `answers` is `not_offered`. An `investigate` names an option whose explore
  is `investigate`, or it is `not_offered`. Its drafts are checked entry by entry, but a missing required entry is not
  an error.
- `explored` is a list of child-session ids. The contract does not give its shape: *unverified*.
- A `step` must be above 0 and a `Number` bound a decimal string (`bad_bounds`).
- `size` of a file reference may arrive as a whole float (`2048.0`), as `file-refs/v1` says a data part carries it.

## Tests

```sh
cargo nextest run -p adam-questions --locked
cargo check -p adam-questions --locked --target wasm32-unknown-unknown   # also aarch64-apple-ios, aarch64-linux-android
```

`tests/vectors/` holds the shared vectors, as JSON any other implementation (the Dart client, the orchestrator) can
read:

| File | Cases |
|---|---|
| `valid-sets.json` | `{name, set}`: sets that pass, including every limit at its maximum |
| `invalid-sets.json` | `{name, set, code, question?}`: each `SetCode` at least once, and `unparsable` for a set the parser must refuse |
| `valid-answers.json` | `{name, set, answers, threadFiles?, fileTypes?}`: `set` names a set of `valid-sets.json` |
| `invalid-answers.json` | the same with `code` and `question?`: each `AnswerCode` at least once |

`tests/vectors.rs` runs them, checks that every code has a vector, that a set survives a round trip, and that the
response schema accepts every valid answer.
