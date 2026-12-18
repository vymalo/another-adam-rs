# adam-mcp-testkit: the tools

`TestServer` is the `ServerHandler`. Its tools are made to be asserted on.

| Tool | Arguments | Answers |
|---|---|---|
| `echo` | `text` | the text |
| `fail` | none | an error result saying `failed on purpose` |
| `big` | `bytes` | that many `x` (at most 8 MiB) |
| `mixed` | none | text, image, audio, an embedded text resource, a blob and a resource link |
| `screenshot` | none | one 1x1 PNG image block, like a headless browser's tool |
| `pdf` | none | one embedded `application/pdf` blob |
| `png` | `bytes`, `count?` | `count` image blocks (default 1, at most 20), each different and up to 8 MiB: a file over a cap, a result over a budget |
| `env` | `name` | the server's variable, or `(unset)` |
| `pid` | none | the process id |
| `exit` | none | nothing: the process exits during the call |
| `slow` | none | nothing, ever |
| `a.b` | none | `dotted`: a name no model provider accepts, listed with no description and a schema with no type |
