# Parts: data and files

* **Files.** For a `file` question, `answer_questions_with_files` takes the `SayPart::File`s the answer names, so
  `file_not_in_thread` and `wrong_type` are checked as on the A2A path.

## Parts: data and files

A message may carry data and file ids beside its text (ADR 0112). A message of parts only is valid.

```rust
let say = Say::new("").with_parts(vec![
    SayPart::Data { media_type: "application/json".into(), value: json!({"page": "Pricing"}) },
    SayPart::File { file_id: id, media_type: "application/pdf".into(), name: Some("plan.pdf".into()), size: 1_048_576 },
]);
engine.send(None, say).await?;
```
