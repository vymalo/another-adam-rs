# Extensions: UI and tools

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed | Served | Contract |
|---|---|---|---|---|
| A2UI v1.0 | `https://a2ui.org/a2a-extension/a2ui/v1.0` | always | yes: surfaces are drawn, the renderer's offer is read each turn | A2UI's own spec (not ours); card entry in `ui-catalog-v2` |
| UI catalog v2 | `https://agents.vymalo.com/a2a/extensions/ui-catalog/v2` | always | yes | `ui-catalog-v2` |
| Thread tools | `https://agents.vymalo.com/a2a/extensions/thread-tools/v1` | always | yes; the coder's `share_file` calls `request_upload` (see `uploads/v1`). A lean folder agent (`tools_loading` `lazy` or `searchable`) offers a relayed tool only after `load__group__mine`, unless `_meta["thread-tools/v1"].loading` is `"eager"` (ADR 0066, S2); the contract's own tools are always offered | `thread-tools-v1` |
| Mentions | `https://agents.vymalo.com/a2a/extensions/mentions/v1` | always | yes: mentioned agents are the run's context; `ask_agent` asks them | `mentions-v1` |
| Questions | `https://agents.vymalo.com/a2a/extensions/questions/v1` | always | yes, see [questions](questions.md); an option's `explore` is dropped | [`questions-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md) |
| Approvals | `https://agents.vymalo.com/a2a/extensions/approvals/v1` | always | yes, see [approvals](approvals.md); a call is only asked about when a hook asks | [`approvals-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/approvals-v1.md) |
| Steer | `https://agents.vymalo.com/a2a/extensions/steer/v1` | always | yes | `steer-v1` |
