# Questions (`questions/v1`), typed (3)

* **The set.** `RunInfo::questions` is the `QuestionSet` while the run is `Waiting` on one, else `None`; `question`
  holds the same set as text. `EngineEvent::QuestionsAsked(QuestionSet)` is said once per set (by `ask_id`) in a
  stream, read from the store, after the `Snapshot`; a stream opened on a waiting run starts with it. `RunInfo`,
  `Turn` and `Firing` are no longer `Eq`: a set is not.
* **The answer.** `answer_questions(run, ask_id, Answers)` checks the answer with the function the `questions` tool
  calls (`adam_ui::read_answers`, over `validate_answers_with`), and only then sends it as the data part the A2A answer
  is, under the id `questions:<run>:<ask id>:<version>`: the run reads it once, in the same journaled step. Not now
  (`skipped: Some(true)`) resumes it too. `answer(run, Say)` with that data part is read the same way (`vymalo_inbound`).
* **A refusal has a code.** `EngineError::Questions(AnswerError)`; `answer_code()` is the closed `AnswerCode`. The
  class is the code's: `Invalid`, or `Rejected` for `not_pending` (the run waits on no set, or on another). Nothing is
  delivered and the run keeps waiting. A run that works is `NotWaiting`, one that ended `Finished`.
