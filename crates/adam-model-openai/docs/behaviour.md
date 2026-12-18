# adam-model-openai: behaviour

- **Tool call ids.** A call with no id (or an empty one) gets `call_` and 16 random hex digits, the same in stream and message. The agent journals them, so a resumed run keeps them.
- **Timeouts.** `timeout` bounds a whole `complete`; for `stream`, the wait for headers and then the silence between chunks. `Retry-After` surfaces in `RateLimited`.
- **Size caps.** Limits: body 16 MiB, SSE line 1 MiB, event 4 MiB, stream 64 MiB. Over any is a `Protocol` error (`Corrupt`).
- **The key** is a `SecretString` in a sensitive `Authorization: Bearer` header, never in `Debug`, errors or logs. An empty key sends no header. The gateway address shows as scheme, host and port only (`endpoint_for_logs`).
- **Text parts.** A message with several text parts goes out as **one string**, joined with `\n\n`. An array of typed parts is only for non-text (`Image`). A `ContentPart::File` is refused before any call with `InvalidRequest` (`Invalid`). This wire cannot send a file by id, and a file is never dropped (ADR 0112).
- **Bad arguments.** Non-JSON arguments do not fail the call. It carries `ToolCall::invalid_arguments` (raw text, cut at 8 KiB) and the agent answers with an error. It goes back to the provider as `{}`. A call with no name is `Protocol`.
- **Tool calls in a stream.** `ModelDelta::ToolCallComplete` comes once per call, when its argument text first parses as a JSON object. A call whose text never parses comes just before `Finished` (ADR 0049). Arguments sent before the name are announced when the name arrives.
