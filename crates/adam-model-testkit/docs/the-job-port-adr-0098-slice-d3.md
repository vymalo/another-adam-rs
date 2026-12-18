# The job port (ADR 0098, slice D3)

| `a_file_is_sent_by_id_or_refused_with_a_class` | a user message with a file named by id (`ContentPart::File`) is sent with its id (call and stream), or refused whole with class `Invalid`, no retry, no call and no id in the error: never dropped |
| `the_same_input_is_the_same_bytes` | a request built twice from one input is the same bytes (the cache's prefix rule, ADR 0044) |

Still to come with the wires that need them: parallel calls, a reasoning round trip, an image in, the
signature header (ADR 0097 decision 1).

```rust,ignore
struct Chat;
impl adam_model_testkit::WireFixture for Chat { /* client, endpoint_path, completion, stream */ }
fn chat() -> Chat { Chat }
adam_model_testkit::model_client_conformance!(chat);
```

## The job port (ADR 0098, slice D3)
