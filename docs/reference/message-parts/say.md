# A `Say` of parts

A host that embeds the engine sends data and file ids beside the text:

```rust
let say = Say::new("").with_parts(vec![
    SayPart::Data { media_type: "application/json".into(), value: json!({"page": "Pricing"}) },
    SayPart::File { file_id, media_type: "application/pdf".into(), name: Some("plan.pdf".into()), size },
]);
```

- A message of parts only is valid. No text and no parts is refused.
- The engine builds the same A2A message a server gets, so one reading serves both. A file is one data part of
  `application/vnd.vymalo.file-ref+json` with `fileId`, `mediaType`, `size`, `filename`.
- The engine never reads a file. `Debug` of a part shows its kind and size, never data, id or name.
