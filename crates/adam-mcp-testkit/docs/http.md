# adam-mcp-testkit: over HTTP

```rust
let mut server = TestHttpServer::start(Some("s3cret")).await; // 401 without that bearer
let url = server.url();        // http://127.0.0.1:<port>/mcp
server.requests();             // every request; also posts(), authorizations()
server.initializations();      // `initialize` count, across restarts
server.calls();                // tool calls that reached the handler
server.stop().await;
server.restart().await;        // same port, no sessions, counters kept
```

`start_scripted(token, Script { instructions, prompts })` adds instructions and prompts (`TestPrompt::new(..).argument(..).user(..).assistant(..).image()`; `{{name}}` is filled from the argument). `prompt_gets()` counts `prompts/get`. `Script` also has `hang_prompt_list` and `list_tools_delay_ms`. A prompt can `hangs()` or `fails(message)`. **Breaking:** `Script` gained fields, so a literal needs `..Default::default()`.

