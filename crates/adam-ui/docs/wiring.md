# Wiring

| `A2UI_VERSION` | `1.0`: the A2UI version the surfaces are written for (every operation says it in `version`) and the `protocolVersion` a catalog must have |
| `comparable(text)`, `is_format_or_control(c)` (re-exported from `adam-a2a-runtime`, which marks typed lines with them) | `text` as it is compared: without whitespace and without control or format characters (U+FEFF, the zero-width and bidirectional marks), in lowercase; the characters are those of Unicode categories Cc and Cf (*verified 2026-10-11*, Python 3's `unicodedata`, Unicode 14.0, widened for later versions) |

## Wiring

```rust
let ui = adam_ui::Ui::new(mcp_policy);                          // once, at startup
let tools = my_tools.extend(ui.tools());                        // questions, show, ui_catalog, plan_*
let bound = def.bind(tools)?.attached_tools(ui.source());       // BoundDef::attached_tools of adam-assembly
let card = adam_ui::with_card_extensions(def.card(url, ver)?);  // announce the extensions
let agents = Agents::new(name, register).inbound(vymalo_inbound); // adam-service: read the screen's messages
```
