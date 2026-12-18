# adam-ui: reading the answer to `questions`

`Tool::read_answer` reads `application/vnd.vymalo.questions-answer+json` (the payload's `questionsAnswer`) with
`validate_answers_with`.

- A broken answer is asked again, with its code.
- A good one becomes a short summary: `The person answered your questions (ask-<id>):`, then one entry per question
  (`chose <option id> "<label>"`, `other`, `value`, `note`, `file`, `skipped`).
- "Not now" ends the call with one sentence.
- Words typed instead reach the model as they are.

`read_answers(set, payload)` is the one reader. It returns `Ok(None)` for words, `Ok(Some(Answers))` for a good answer,
else the `AnswerError` of the broken rule. `adam-engine`'s `answer_questions` calls it before delivering a typed
answer.

`answer_summary(set, payload)` is the same check for a reader that must judge before the run does (the coder's
consent). `entries_any`, `entries_of`, `only_choice` and `SummaryEntry` read a summary back.
