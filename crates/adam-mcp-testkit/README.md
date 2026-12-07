# adam-mcp-testkit

A scriptable MCP server for testing MCP clients, over stdio and over streamable HTTP. Not published
(`publish = false`): it is test code, and it panics and exits on purpose. It serves the tests of
[`adam-mcp`](../adam-mcp/README.md), [`adam-assembly`](../adam-assembly/README.md) and the `adam` facade.

Built on the server side of [`rmcp`](https://crates.io/crates/rmcp) 3.5 (features `server`, `transport-io`,
`transport-streamable-http-server`), so a client is tested against a real MCP peer and not a mock of the
client's own idea of one.

## The tools

`TestServer` is the `ServerHandler`. Its tools are made to be asserted on:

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

With `TestHttpServer::start_scripted(token, Script { instructions, prompts })` the server also says `instructions` when it initializes and serves prompts (`TestPrompt::new(name, description).argument(name, required).user(text).assistant(text).image()`; `{{name}}` in a text is filled with the argument of that name); `prompt_gets()` counts `prompts/get`. `Script` also has `hang_prompt_list` (`prompts/list` never answers) and `list_tools_delay_ms`; a `TestPrompt` can `hangs()` (`prompts/get` never answers) or `fails(message)` (an MCP error). **Breaking:** `Script` gained fields, so a literal needs `..Default::default()`.

## Over stdio

The binary `adam-mcp-test-server` serves `TestServer` on stdin and stdout; `env!("CARGO_BIN_EXE_adam-mcp-test-server")`
is its path in the tests of this package (`tests/stdio.rs`, which tests `adam-mcp` against a child process; the
stdio tests live here because only the owning package gets that variable); `ADAM_MCP_TEST_INSTRUCTIONS` is the text it says when it initializes and `ADAM_MCP_TEST_PROMPT` names one prompt it serves. It writes `adam-mcp-test-server
started, pid N` to stderr, and, when `ADAM_MCP_TEST_STDERR_ECHO` names an environment variable, that variable's
value too, so a test can check that a client keeps a value it expanded out of its logs.

## Over HTTP

```rust
let mut server = TestHttpServer::start(Some("s3cret")).await;   // 401 without `Authorization: Bearer s3cret`
let url = server.url();                 // http://127.0.0.1:<port>/mcp
server.authorizations();                // the `Authorization` header of every request that had one
server.requests();                      // every request, accepted or not
server.posts();                         // the POSTs among them: each JSON-RPC request or notification, and a resend
server.initializations();               // MCP `initialize` requests served, across restarts
server.calls();                         // tool calls that reached the handler (`slow` counts on arrival)
server.stop().await;                    // the listener closes and the sessions end
server.restart().await;                 // the same port again, with no sessions
```

The server keeps its counters across `restart`, so a test can say "one `initialize`, then one more after the server
came back".

## The thread-tools endpoint

`ThreadToolsServer` is a fake of the orchestration layer's per-thread tool endpoint
([`thread-tools-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md)), in the
shape the real one has: **stateless** streamable HTTP at `/thread-tools/{thread}/mcp` (rmcp's `StreamableHttpService`
over a `NeverSessionManager`, JSON responses, no session id), a bearer check that answers `401` with
`WWW-Authenticate: Bearer error="invalid_token"` for a token that is not on its list (`Bearer` alone for none), and a
tool list computed on every request, so a tool added a moment ago is listed at once. It is how `adam-ui` and the
coder's end-to-end tests meet an agent's thread-tools client.

```rust
let server = ThreadToolsServer::start(&["good-token"]).await;
let url = server.url("thread-1");                         // http://127.0.0.1:<port>/thread-tools/thread-1/mcp
server.set_catalog(Some((id, 2, digest, document)));      // what `get_ui_catalog` answers (none: isError)
server.add_tool("relay__search", "Search.", schema, "found");   // listed from the next request; a call answers "found {args}"
server.remove_tool("relay__search");
server.enable_turn_output();                              // list the built-in `turn_output { text }` (answers {"delivered": true})
server.announcements(); server.end_turn();                // the texts it accepted; from then on it answers "this turn is over"
server.set_tokens(&["another"]);                          // rotate what is accepted
server.add_tool_with_meta("relay__search", "Search.", schema, "found",
    json!({"thread-tools/v1": {"reportsStep": true, "timeoutSecs": 125}}));   // what the relay says of its tools
server.set_delay("relay__search", Duration::from_secs(2));  // it answers after that; server.in_flight() counts calls not answered or dropped
server.requests();                                        // every call with the request's `_meta` (callId, parentStepId), `Call { name, arguments, meta }`
server.lists(); server.calls(); server.catalog_requests();   // what it was asked
server.authorizations(); server.refused();                 // the headers it saw, and the 401s
```

`get_ui_catalog` has the contract's input (`knownDigest?`) and output (`structuredContent` and the same JSON as text:
`{catalogId, version, digest, unchanged, catalog?}`); a name nobody owns is the protocol error `-32602`. `turn_output` is
listed only after `enable_turn_output` (so the tests written before it are unchanged): it keeps the texts it accepts,
refuses blank text (`text must not be empty`), more than 65536 bytes (`text must be at most 65536 bytes`) and, after
`end_turn`, everything (`this turn is over`), as the real tool does. `Call::meta` is the request's `_meta` without the
client library's own `progressToken` (`None` when nothing else was sent). A delayed call that the client drops (a cancel,
a timeout) stops counting in `in_flight()`.

## Test helpers

* `LogCapture::start()`: everything logged on this thread (at every level, so from `rmcp`, `hyper` and `reqwest`
  too) while it lives, as `text()`. Use it in `#[tokio::test]` (a current-thread runtime), where the tasks of the
  test run on the test's thread. One global subscriber is installed once and lines are routed by thread: scoped
  subscribers (`tracing::subscriber::set_default`) miss events when tests share a process, because a callsite
  caches whether anybody listens.
* `wait_until(what, || async { condition })`: polls with a 20 second deadline and fails the test with `what`; the
  tests never sleep for a fixed time and hope.

## Tests

`tests/stdio.rs` (see [`adam-mcp`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#tests)). The rest of the kit is exercised by the tests
that use it: `ThreadToolsServer` by `adam-mcp`'s `tests/endpoint.rs` and `adam-ui`'s `tests/`.
`set_structured_answer(name, body, is_error)` answers a tool with a fixed JSON body (as `structuredContent` and as text), the shape of the real `request_upload`; `adam-mcp`'s `tests/upload.rs` uses it.
