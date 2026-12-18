# Use (2)

| Item | What |
|---|---|
| `QuestionSet`, `Question`, `Spec`, `Kind`, `QuestionOption`, `FileRef`, `Explore`, `ExploreMode` | The set. `Kind` and `ExploreMode` are closed enums. `Question` is the contract's flat object; `Spec` holds the kind's own members, so a member of another kind cannot exist |
| `Answers`, `Answer`, `Investigate` | The answer: answered, Not now (`skipped`), or sent back (`investigate`). A member the contract does not define is kept in `unknown` and refused with `not_offered` |
| `QuestionSet::validate()` | The set's own limits. Returns `SetError` |
| `QuestionSet::check_attachments(f)` | Each attachment names a file of the thread (`f` says which ids are) |
| `validate_answers(&set, &answers, f)` | The checks of section 7. `f(file_id)` says whether a file is in the thread. Returns `AnswerError` |
| `validate_answers_with(&set, &answers, lookup)` | The same, and `lookup` may give a file's media type (`FileLookup::InThreadAs`), so `wrong_type` is checked. The answer holds file ids only, so `validate_answers` cannot see a type |
