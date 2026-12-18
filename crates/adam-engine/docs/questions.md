# Questions (`questions/v1`), typed

When the `questions` tool (or a consent) parks a run on a set of questions, the host reads the set as a value
and answers with a value, with no A2A part in its code. Contract:
[`questions/v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1/2-answers-and-helpers.md), section 11.

```rust
use adam_engine::adam_questions::{Answer, Answers};
let set = info.questions.expect("a set");   // RunState::Waiting, or EngineEvent::QuestionsAsked(set)
let answers = Answers { ask_id: set.ask_id.clone(), answers: vec![Answer { id: "db".into(), choices: Some(vec!["pg".into()]), ..Answer::default() }], ..Answers::default() };
engine.answer_questions(run, &set.ask_id, answers).await?;   // or `skipped: Some(true)`: Not now
```

- **The set.** `RunInfo::questions` while the run is `Waiting` on one, else `None`. `QuestionsAsked` comes
  once per `ask_id` per stream, after the `Snapshot`.
- **The answer.** It is checked with `adam_ui::read_answers`, then sent as the data part the A2A answer is,
  under `questions:<run>:<ask id>:<version>`, so the run reads it once. Not now resumes too.
- **A refusal has a code.** `EngineError::Questions(AnswerError)`; `answer_code()` is the closed
  `AnswerCode`. `Invalid`, or `Rejected` for `not_pending`. Nothing is delivered. A working run is
  `NotWaiting`, an ended one `Finished`.
- **Files.** `answer_questions_with_files` takes the `SayPart::File`s the answer names, so
  `file_not_in_thread` and `wrong_type` are checked as on the A2A path.
