# Where it sits (4)

| `ModelRequest::image_data` (`ImageData`) | the bytes of the images `messages` name, by SHA-256, **never serialized**: the agent loop fills it inside the step that calls the model. `Debug` says how many, never the bytes. A reference with no entry is sent as `ImageRef::missing_line()` |
| `ModelClient::input_modalities(model) -> InputModalities` | what the deployment declared the model of that alias can read: text only by default, never guessed from a name (`InputModalities::images: Option<ImageLimits { max_bytes, max_count, max_side, sources }>`, `#[non_exhaustive]`). `Arc<T>` forwards it. `MockModel::seeing_images(limits)` |

**Breaking** for code that builds or matches these types: `ContentPart` gains `File` (a `match` needs an arm), `Message::Tool` a field and `ModelRequest` fields (`..Default::default()` or `..` fixes a literal or a pattern). `ModelRequest::messages` is an `Arc<Vec<Message>>`, not a `Vec<Message>`: reads are unchanged through `Deref`, an append is `Arc::make_mut`, a literal needs `.into()`, and the public field's type changed. `ModelClient` gains a provided method: no implementer breaks.
