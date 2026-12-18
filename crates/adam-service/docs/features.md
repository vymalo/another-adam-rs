# adam-service: features

| Feature | Default | Adds |
|---|---|---|
| `mcp` | no | `McpSettings` (brings `adam-mcp` for `McpPolicy`) |
| `export` | no | the `export` module (brings `adam-export`) |
| `pgmq` | no | `ADAM_STORE_WRITE_PATH=queue` (turns on `adam-store-postgres/pgmq`). The shipped binaries and the image do not enable it |
