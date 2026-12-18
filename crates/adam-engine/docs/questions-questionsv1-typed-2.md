# Questions (`questions/v1`), typed (2)

```rust
use adam_engine::adam_questions::{Answer, Answers};
// `get` says `RunState::Waiting` and `info.questions` holds the set, or the stream says `EngineEvent::QuestionsAsked(set)`:
let set = info.questions.expect("a set");
let answers = Answers { ask_id: set.ask_id.clone(), answers: vec![Answer { id: "db".into(), choices: Some(vec!["pg".into()]), ..Answer::default() }], ..Answers::default() };
engine.answer_questions(run, &set.ask_id, answers).await?;       // or `skipped: Some(true)` for Not now
```
