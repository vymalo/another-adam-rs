# See also

| Feature | Default | Effect |
|---|---|---|
| `thread-tools` | **yes** | `thread-tools/v1`: `Ui::new`, `Ui::with_client`, `Ui::source`, `ThreadTools`, `ThreadToolsClient`, `Clock`, `GET_UI_CATALOG`, `LISTING_TTL`, `META_KEY`, `TURN_OUTPUT`, `TURN_OUTPUT_DELIVERED`, `ASK_AGENT`, `REQUEST_UPLOAD`, `RELAYED_SHAPE`, `LOADING_EAGER`, and the reading of a catalog again, over `adam-mcp` (`rmcp`). The tests that use them say `required-features = ["thread-tools"]`, so `cargo test --no-default-features` runs the rest (`tests/embedded.rs` and the unit tests). Without it (ADR 0047, the embedded set) the crate is the screen's tools over the catalog a message carries, `Ui::embedded` and `Ui::screen`; `adam-a2a` and `adam-a2a-runtime` are dependencies with `default-features = false` |

## See also

[`adam-llm-agent`](../../adam-llm-agent/README.md), [`adam-a2a`](../../adam-a2a/README.md),
[`adam-a2a-runtime`](../../adam-a2a-runtime/README.md), [`adam-mcp`](../../adam-mcp/README.md),
[`adam-coder`](../../../crates/adam-coder/README.md), [`adam-agent`](../../../bin/adam-agent/README.md).
