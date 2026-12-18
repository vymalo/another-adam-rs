# Use (3)

| `QuestionSet::response_schema()` | JSON Schema 2020-12 of the answers, built with `serde_json`: each entry takes the question's `prompt` as `title` and `description` as `description`, and declares the entry's `description` (the note, 2,000 characters). A guide: a range, a step and a file's type are for `validate_answers` |
| `AnswerCode`, `AnswerError` | The 18 codes of the contract, closed. `AnswerError` serialises to the 422 body `{code, question?, detail}` |
| `SetCode`, `SetError` | The codes of a set that breaks its own limits. The contract lists none; these are this crate's, closed the same way |
| `limits` | Every number of the limits table, as constants |
| `SET_MEDIA_TYPE`, `ANSWER_MEDIA_TYPE` | The media types of the two data parts |

Both errors implement `adam_error::Classify`. Every `SetCode` and every `AnswerCode` is `Invalid`, except
`not_pending`, which is `Rejected`: the answer is well formed, the thread no longer waits on the set. A new code fails
to compile until it has a name and a class.
