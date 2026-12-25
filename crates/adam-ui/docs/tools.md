# adam-ui: tools

| Item | What |
|---|---|
| `Ui::new(McpPolicy)`, `Ui::with_client(..)` | the tools and source of one agent process, sharing the catalogs it has read. `McpPolicy` is the deployment's: `MCP_ALLOW_INSECURE` decides whether the thread-tools URL may be plain `http` to another machine; the call timeout; `thread_tools_max_call` (cap: `THREAD_TOOLS_MAX_CALL_SECS`) |
| `Ui::tools()` | `questions`, `show`, `ui_catalog`, `plan_work`, `plan_check`, `plan_add`, in that order. The order is fixed: the specs are in the prompt's stable prefix. `questions` replaced `ask_user` |
| `Ui::embedded()` | the same tools with **no thread-tools client** (ADR 0047). A catalog a message carries is used. One that needs a refetch is not: the agent answers in text. No endpoint is ever asked |
| `Ui::screen()` | `ScreenSource` for an agent without thread tools: the "Mentioned agents" block, and `show` described with the components of a catalog this process holds. Register it **or** `source()`, never both |
| `Show`, `SHOW`, `MAX_BLOCKS` | `show { blocks, title? }`, at most 16 blocks. A block may hold others where its component has a `child` or `children`: written in place, as a list for a `child`, or by the `id` of another block. Five levels and 100 components in all. Refuses a `Choices` block, and blocks that nothing holds |
| `UiCatalogTool` | `ui_catalog {}` |
| `PlanWork`, `PlanCheck`, `PlanAdd` | the plan tools |

`Ui::screen().requiring_an_offer()` also **leaves `show` and `ui_catalog` out of the run's tools**
(`ToolSource::withhold`) when the renderer offered no catalog this turn, or none the thread names. `adam-engine` uses
it. A tool the model sees must work, and these two could only say "answer in text". An embedded host with no surface is
such a screen.
