# The thread-tools endpoint (2)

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
