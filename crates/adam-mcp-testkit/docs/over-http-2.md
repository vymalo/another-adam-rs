# Over HTTP (2)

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
