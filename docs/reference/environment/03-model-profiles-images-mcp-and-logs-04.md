# Model profiles, images, mcp servers and logs (4)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_IMAGE_MAX_COUNT` | the most images one run's history holds (1 to 32): the ninth is a stand-in, the first eight stay. `MODEL_IMAGE_MAX_BYTES` times this may be at most 32 MiB, since a request resends every admitted image; over that is exit 78 naming both | `8` |
| `MODEL_IMAGE_MAX_SIDE` | the longest side of an image, in pixels, read from its header (64 to 16384); nothing is decoded or resized | `4096` |
| `MODEL_IMAGE_SOURCES` | which images may reach the model: a comma-separated subset of `person`, `workspace` (the coder's `read_file`), `mcp` (an MCP server's result; opt-in because a server's call can carry expanded credentials, and **an image is never scrubbed**) | `person,workspace` |
| `MODEL_OUTPUT_MODALITIES` | `text`. `image` is refused at startup (exit 78): a model that makes images inline is not built for any provider yet; an image is made by an MCP server ([`painter`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#timeouts-instructions-and-prompts)) | `text` |
| `MCP_ALLOW_STDIO` | let `mcp.json` start local processes | `false` |
| `MCP_ALLOW_INSECURE` | allow plain `http` MCP servers on other machines; development only | `false` |
