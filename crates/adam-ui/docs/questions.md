# adam-ui: `questions`

`questions { title?, intro?, questions[] }` is `questions/v1`, built on
[`adam-questions`](../../adam-questions/README.md). Items: `Questions`, `QUESTIONS`, `ask_id(call_id)`.

What the tool does with a call:

- Adds `v` and `askId` (`ask-` plus the call id, at most 64 characters).
- Fills left-out ids (`q1`, `o1`).
- Maps an option's `attachments: [{sha256, caption?}]` to file references. Only files this process uploaded by
  reference have an id; any other is refused to the model.
- Sends an option's `code` only to a client that said it reads it (`metadata[questions/v1].optionCode` of the
  person's message). For any other client the code moves into the question's `description`, as a Markdown block, because
  an older reader refuses a set with a member it does not know.
- Drops an `explore`, since no `child-sessions/v1` helper is offered.
- Writes a bound in the type its kind takes: `"max": "2"` of a `multiple` question becomes `2`, `"min": 0` of a
  `number` question becomes `"0"`.
- Checks the set with `QuestionSet::validate` and **refuses an invalid one to the model, with its code**.
- Parks the run (`ToolError::NeedsInput`). The status is the questions as numbered lines, plus a data part of type
  `application/vnd.vymalo.questions+json`.

[Reading the answer](answers.md).
