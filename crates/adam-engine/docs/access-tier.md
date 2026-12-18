# Access tier

* **`SayPart::Data`** reaches the agent as one marked line, `[data <media type>: <JSON>]`, at most 4 KiB of JSON: data, never
  the person's words.
* **`SayPart::File`** names a file the person uploaded by id. The engine builds the same A2A message a server receives, one
  data part of `application/vnd.vymalo.file-ref+json` (`fileId`, `mediaType`, `size`, `filename`), so one inbound conversion
  serves both. The engine never reads the file. Until the agent reads file references, the line is `[attached: ...]`.
* **`Say::check`** refuses a message with no text and no parts, a data part with no media type, and a file with no id or no
  type (`EngineError::Invalid`). `Debug` of a part shows its kind and size, never the data, an id or a name.

## Access tier

`access-tier/v1` (ADR 0036),
for a host that has a person pick how much the agent may do:

```rust
engine.send(None, Say::new("fix the typo").with_tier(AccessTier::Edits)).await?;   // `adam_engine::adam_a2a::AccessTier`
let engine = Engine::builder(store, agent, model, "m").max_access_tier(AccessTier::Edits).start().await?;
```
