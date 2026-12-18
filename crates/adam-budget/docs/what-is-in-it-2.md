# What is in it (2)

| Item | Purpose |
|---|---|
| `Budget` | One ceiling: runs, tool calls, processes, git processes, MCP servers, model calls, an optional token rate, a command's memory and CPU, the disk budget, the disk reserve, and the share one conversation may hold. `#[non_exhaustive]`, built with `Budget::builder()` from `Budget::UNLIMITED`. |
| `Budget::lower(&self, &Budget)` | **The only way to combine two budgets.** Field by field the smaller value, so a folder or a person lowers the deployment's ceiling and never raises it. |
| `Ratio` | A ratio in ten-thousandths (no `f64`): `1/2` is `Ratio::HALF`. `apply_u64`, `apply_u32`. |
| `DiskReserve` | A fixed number of bytes or a ratio of the disk. |
| `Pool` | One kind of work with its own ceiling: `Runs`, `ModelCalls`, `ToolCalls`, `Processes`, `Git`, `McpServers`, `CommandMemory` (its unit is a MiB). Closed enum. |
| `Admission` | The port: `async fn admit(&self, ask: Ask) -> Result<Permit, Refused>`, `fn snapshot(&self) -> Usage`. No driver type appears in it. |
| `DynAdmission` | `Arc<dyn Admission>`. |
| `Ask` | One question: the pool, the conversation, how many units, the tokens a model call is estimated to use, and how long it may wait (zero refuses at once). |
