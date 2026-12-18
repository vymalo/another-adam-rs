# adam-mcp-testkit: the thread-tools endpoint

`ThreadToolsServer` fakes the orchestration layer's per-thread tool endpoint ([`thread-tools-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md)), in its real shape:

- **stateless** streamable HTTP at `/thread-tools/{thread}/mcp`: JSON responses, no session id;
- `401` with `WWW-Authenticate: Bearer error="invalid_token"` for a token not on its list;
- a tool list computed on every request, so a new tool shows at once.

```rust
let server = ThreadToolsServer::start(&["good-token"]).await;
let url = server.url("thread-1");
server.add_tool("relay__search", "Search.", schema, "found"); // a call answers "found {args}"
server.set_delay("relay__search", Duration::from_secs(2));    // in_flight() counts unanswered calls
server.set_tokens(&["another"]);                              // rotate
server.requests();   // every call with its `_meta`
```

Also `remove_tool`, `add_tool_with_meta` (the relay's `thread-tools/v1` meta), `set_structured_answer(name, body, is_error)` (the real `request_upload`'s shape), and the counters `lists`, `calls`, `refused`.

## Built-in tools

- `get_ui_catalog` takes `knownDigest?` and answers `{catalogId, version, digest, unchanged, catalog?}` as `structuredContent` and text. A name nobody owns is protocol error `-32602`. `set_catalog(..)` sets it (none: `isError`).
- `turn_output { text }` is listed only after `enable_turn_output()`. It keeps accepted texts (`announcements()`) and refuses blank text, text over 65536 bytes, and everything after `end_turn()`.
