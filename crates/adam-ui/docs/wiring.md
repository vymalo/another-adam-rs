# adam-ui: wiring

```rust
let ui = adam_ui::Ui::new(mcp_policy);                          // once, at startup
let tools = my_tools.extend(ui.tools());                        // questions, show, ui_catalog, plan_*
let bound = def.bind(tools)?.attached_tools(ui.source());
let card = adam_ui::with_card_extensions(def.card(url, ver)?);  // announce the extensions
let agents = Agents::new(name, register).inbound(vymalo_inbound); // read the screen's messages
```

Each piece degrades alone. With no extension on the card, `show` and `ui_catalog` answer in text (`questions` needs
none). Without the inbound function, a screen's action reads as JSON text.

**Feature `thread-tools`** (default): `thread-tools/v1` over `adam-mcp`. Without it (ADR 0047, the embedded set) the
crate is the screen's tools over the catalog a message carries.
