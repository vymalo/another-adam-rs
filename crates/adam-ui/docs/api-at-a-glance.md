# API at a glance

| Item | What |
|---|---|
| `Ui::new(McpPolicy)`, `Ui::with_client(..)` | the tools and the source of one agent process, sharing the catalogs it has read. `McpPolicy` is the deployment's (`MCP_ALLOW_INSECURE` decides whether the thread-tools URL may be plain `http` to another machine; the call timeout, and `thread_tools_max_call`, the cap of `THREAD_TOOLS_MAX_CALL_SECS`) |
| `Ui::tools() -> ToolSet` | `questions`, `show`, `ui_catalog`, `plan_work`, `plan_check`, `plan_add`, in that order (**six tools; it was three**: the specs are part of the prompt's stable prefix, so their order is fixed and a build that adds one changes every agent's prefix once). `ask_user` is gone (a hard cutover, no agent keeps it): `questions` takes its place and its position |
| `Ui::embedded()` | the same tools with **no thread-tools client** (ADR 0047, every build): a catalog a message carries is used, one that would have to be read again is not (the tool says so and the agent answers in text), and no endpoint is ever asked, even when a message names one; its `source()` offers and calls nothing |
