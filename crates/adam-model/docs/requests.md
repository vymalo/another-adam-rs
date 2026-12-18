# adam-model: requests

A message names an image by reference, never by bytes (ADR 0044).

| Item | What |
|---|---|
| `ContentPart::Image(ImageRef)` | `ImageRef { sha256, media_type, bytes, width, height, name?, origin }` |
| `ContentPart::File(FileRef)` | a file by id, no byte (ADR 0112). A client that cannot send one calls `refuse_files(wire)`: `Invalid`, never dropped. [Message parts](../../../docs/reference/message-parts.md) |
| `ImageOrigin` | `Person`, `Workspace`, `Mcp`: **closed**, so a new one fails to compile where sources are checked |
| `Message::Tool { images }` | a tool's images. Empty and not serialized by default, so old journals decode. |
| `ModelRequest::urgency` | `Urgency`, default `Interactive` (ADR 0098). A client serving a lazier level answers by its mechanism, others refuse (`Unsupported`). Call `resolve` first |
| `ModelRequest::image_data` | image bytes by SHA-256, **never serialized**, filled by the loop in the model-call step. A reference with no entry becomes `ImageRef::missing_line()` |
| `ModelClient::input_modalities(model)` | what the deployment declared the model reads: text only by default, never guessed from a name. `images: Option<ImageLimits { max_bytes, max_count, max_side, sources }>` |

**Breaking.** `ContentPart` gains `File` (a `match` needs an arm). `Message::Tool` and `ModelRequest` gain fields (`..Default::default()`). `ModelRequest::messages` is an `Arc<Vec<Message>>`: append with `Arc::make_mut`. `Usage::billing_id` is the gateway debit id, so `Usage` is not `Copy`.
