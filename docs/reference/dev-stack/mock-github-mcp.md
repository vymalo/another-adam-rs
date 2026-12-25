# `mock-github-mcp`

Production runs the real server as a sidecar of the coder's pod; the stack has no GitHub to give it. So the mock stands in
over the same transport (`http://127.0.0.1:8085/mcp`).

- Behind a bearer (`401` without). `initialize`, `tools/list` with the twelve read tools, `tools/call` of `get_me`
  (`{"login":"dev-user"}`) and `list_branches` (`[{"name":"main"}]`). Any other tool is an error result "not scripted".
- It answers JSON with no session id and no standalone stream (`GET` and `DELETE` are `405`). `rmcp`, the client of `adam-mcp`, accepts that (*verified* by `cargo test -p adam-mcp --test wiremock_compose`, which CI runs).
- The dev `mcp.json` holds no credential. The coder sends each call's credentials, and a placeholder
  (`ghs_adam_listing_only`) to list the tools at startup.
- `cargo xtask dev e2e coder` reads the mock's journal.
