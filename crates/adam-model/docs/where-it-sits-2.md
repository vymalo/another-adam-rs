# Where it sits (2)

| Item | What |
|---|---|
| `ContentPart::Image(ImageRef)` | an image in a user or assistant message. `ImageRef { sha256, media_type, bytes, width, height, name?, origin }`; `ContentPart::as_text` of one is `""` |
| `ContentPart::File(FileRef)` | a file named by id, no byte (ADR 0112): `FileRef { file_id, media_type, name? }`. A client that cannot send one calls `ModelRequest::refuse_files(wire)`: class `Invalid`, never dropped. [Message parts](../../../docs/reference/message-parts.md) |
| `ImageOrigin` | `Person`, `Workspace`, `Mcp`: **closed** on purpose, so a new origin fails to compile wherever a deployment's allowed sources are checked |
| `Message::Tool { images }` | the images a tool returned (default empty, not serialized while empty: a history with no image is the same bytes as before, and an older journal decodes). `Message::images()`, `tool_result_with_images`, `user_with_images` |
| `ModelRequest::urgency` (`Urgency`, default `Interactive`, left out of the JSON then) | how long the call may wait (ADR 0098): a client that serves a lazier level answers it by its mechanism (the Responses client's background mode for `Deferred`), any other refuses it with class `Unsupported`; resolve it with `resolve` first |
