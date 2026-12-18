# The tools (2)

| Tool | Arguments | Answers |
|---|---|---|
| `echo` | `text` | the text |
| `fail` | none | an error result (`isError`) saying `failed on purpose` |
| `big` | `bytes` | that many `x` (at most 8 MiB) |
| `mixed` | none | text, an image, an audio clip, an embedded text resource, a blob and a resource link |
| `screenshot` | none | one image block, a 1x1 PNG (`PNG`), the shape of a headless browser's screenshot tool |
| `pdf` | none | one embedded blob resource, `application/pdf` (`PDF`), the shape of a headless browser's PDF tool |
| `png` | `bytes`, `count?` | `count` image blocks (default 1, at most 20) of that many bytes each, starting like a PNG and each different (at most 8 MiB each): a file over a cap, a result over the run's budget |
| `env` | `name` | the value of the variable in the server's environment, or `(unset)` |
| `pid` | none | the server's process id |
| `exit` | none | nothing: the process exits during the call |
| `slow` | none | nothing, ever |
| `a.b` | none | `dotted`: a tool whose name no model provider accepts (listed with no description and a schema without a type) |
