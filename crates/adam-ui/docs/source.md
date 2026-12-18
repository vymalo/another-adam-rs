# adam-ui: `Ui::source()`

A `ToolSource` that offers **every tool the thread-tools endpoint lists, under its listed name**. It reads once per
grant. A turn reuses the listing. A new grant, a refused call or `LISTING_TTL` lists again.

- **Left out:** `get_ui_catalog` (the model has `ui_catalog`) and any name under `load__` (reserved; a warning).
- **Eager** (`Listing::eager`): `turn_output`, `ask_agent`, `request_upload`, `get_ui_catalog`, and any tool whose
  `_meta["thread-tools/v1"].loading` is exactly `"eager"` (`LOADING_EAGER`). A lean agent always has them. Others stay
  behind the loader.
- **Refines `show`** with the components of the conversation's screen (`ToolSource::refine`).
- **Declares the whole set** (`ToolSource::declared`, ADR 0054 decision 4): the contract's tools it knows, and
  `RELAYED_SHAPE` (`*__*`) for `<server>__<tool>` tools relayed from attached servers. So `tools: ["github__*"]` or
  `["github__search"]` is admitted. A source with no client declares nothing, which is also complete.

Add it last among an agent's sources, with `BoundDef::attached_tools` (a lean agent then has attached servers' tools
behind `load__group__mine`, ADR 0066 S2) or `tool_source` (every tool in every request). Register `Ui::tools()` on the
same agent.

Types: `ThreadTools` (`new` lists everything the endpoint lists; `hiding(name)` leaves one out),
`ThreadToolsClient` (`with_clock` for expiry tests), `META_KEY`, `GET_UI_CATALOG`, `TURN_OUTPUT`,
`TURN_OUTPUT_DELIVERED`, `ASK_AGENT`, `REQUEST_UPLOAD`.
