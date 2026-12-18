# Embed: questions

Part of [embed adam in an application](../embed-in-an-app.md).

When the agent asks a set of questions (`questions/v1`: the `questions` tool, or a consent), the host reads it and answers with typed values. No A2A part is involved.

1. **Read the set.** The run is `Waiting`, `RunInfo::questions` is the `QuestionSet`, and the stream says
   `EngineEvent::QuestionsAsked` once per set. `RunInfo::question` is the same set as text.
2. **Answer it.** `answer_questions(run, ask_id, Answers)` checks the answer and resumes the run; the model reads the
   summary the A2A answer gives. `skipped: Some(true)` is Not now. A `file` question uses
   `answer_questions_with_files`.
3. **Handle a refusal.** `EngineError::answer_code()` is the contract's closed code (`not_offered`,
   `missing_required`, `not_pending`, ...). Nothing is delivered and the run keeps waiting: show the code's sentence.

```rust
let set = info.questions.expect("a set");
match engine.answer_questions(run, &set.ask_id, answers).await {
    Ok(info) => { /* the run works again */ }
    Err(e) => if let Some(code) = e.answer_code() { /* show `code`, ask again */ },
}
```
