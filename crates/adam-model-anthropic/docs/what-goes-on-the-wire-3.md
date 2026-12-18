# What goes on the wire (3)

| `tool_choice` | `auto` for `Auto` **and for `Allowed`**, `none`, `any` for `Required`, `{"type":"tool","name"}`. The allowed subset is never sent: a changed `tool_choice` invalidates the messages cache, so the call-time refusal of the loop enforces the tier and the modes (ADR 0097, the owner's answer of 2026-11-29) |
| `Message::WordsAdded` | a text block of the user turn at its place, after the tool results and after the cache breakpoint of `system` (ADR 0097, W3b); `system`, `tools` and the breakpoints do not move for it |
| `Message::ToolsAdded` | nothing in the messages; its tools are the suffix of `tools` (the loop sends them there) and carry `defer_loading: true` when the client has a tool search |
| `max_output_tokens`, `temperature`, `top_p` | `max_tokens` (the default when absent), `temperature`, `top_p`. API version `2026-10-21` rejects the last two |
| `metadata` | only its `user_id`, as `metadata.user_id`: the API takes no other member |
