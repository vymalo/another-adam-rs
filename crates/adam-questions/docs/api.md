# adam-questions: API

| Item | What |
|---|---|
| `QuestionSet`, `Question`, `Spec`, `Kind`, `QuestionOption`, `FileRef`, `Explore`, `ExploreMode` | the set. `Kind` and `ExploreMode` are closed. `Spec` holds a kind's own members, so another kind's member cannot exist |
| `Answers`, `Answer`, `Investigate` | answered, Not now (`skipped`), or sent back (`investigate`). A member the contract does not define goes to `unknown` and is refused `not_offered` |
| `QuestionSet::validate()`, `check_attachments(f)` | the set's limits (`SetError`); each attachment names a file of the thread |
| `validate_answers(&set, &answers, f)` | the checks of section 7 (`AnswerError`) |
| `validate_answers_with(.., lookup)` | the same, where `lookup` may give a media type (`FileLookup::InThreadAs`), so `wrong_type` is checked. `validate_answers` sees ids only |
| `response_schema()` | JSON Schema 2020-12 of the answers. Each entry takes the question's `prompt` as `title` and `description` as `description`, and declares a note (2,000 characters). A guide only: ranges, steps and file types are for `validate_answers` |
| `AnswerCode`, `AnswerError` | the 18 codes of the contract, closed. The error serialises to the 422 body `{code, question?, detail}` |
| `SetCode`, `SetError` | codes of a set that breaks its limits. This crate's, closed the same way |
| `limits`, `SET_MEDIA_TYPE`, `ANSWER_MEDIA_TYPE` | the limits table as constants; the two data parts' media types |
