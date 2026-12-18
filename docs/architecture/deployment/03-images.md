# Images

A model's pictures are kept apart from the text. The history holds an `ImageRef` (SHA-256, type, size, dimensions, origin) and never a byte.

| Agent | Where the bytes are |
|---|---|
| Any, before the first step | The inbound message and `Conversation::pending_images` (at most 2 MiB). |
| The coder, after | On its volume, `<root>/images/<scope>/<sha256>.<ext>`, per conversation. |
| A folder-only agent | In the run's state (base64, inside the 4 MiB it shares with kept outputs) **and** in the journal of the tool step that kept them, within 6 MiB of journaled image bytes per run. |

* The coder also holds read bytes in memory for the life of the process: 64 MiB, oldest out first. The hash is checked on the first read. A file changed after that is not read again.
* Bytes are never in the journal, the state or the stored record. The exception is an MCP image of a server with `files: true`: it is a file artifact and journaled like every artifact.
* `MODEL_INPUT_MODALITIES` decides whether images are sent. An image is admitted, or replaced by a line, once, when it enters the history. What a request sends follows the settings at that time, so the prompt a request starts with only grows while the settings stay.

See [Images in](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in) and [the coder](../../reference/coder-agent.md#images).
