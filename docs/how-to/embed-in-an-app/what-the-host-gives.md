# Embed: what the host gives

Part of [embed adam in an application](../embed-in-an-app.md). The engine reads no environment variable and no file it
was not given. Calls, refusals and defaults: the [crate README](../../../crates/adam-engine/README.md).

| The host gives | As | Today |
|---|---|---|
| the store | `DynStore` | `adam_store_sqlite::SqliteStore::open(path)` (a file that outlives the process; the next start finishes a killed run) or `adam_core::MemoryStore` (a restart forgets every run) |
| the agent | `AgentDef` | a folder read at startup (`AgentFolder::load`) or compiled in (`include_agent!`). Its `schedules/` run (`Engine::firings` lists them; `get`, `events`, `cancel` reach one); its `commands/` expand from `/name args` (`Engine::commands()` lists them) |
| the model | `DynModel` | any `ModelClient`: the engine links none and reads no key |
| a tokio runtime | the current one at `start` | the worker runs on it |
| secrets the agent's files name | `SecretSource` (`EngineBuilder::secrets`) | none: `default_secrets()` refuses every name |
| limits | `Limits` (`EngineBuilder::limits`) | `Limits::default()`, with `retry` (5 attempts, 1 s to 60 s) and `sessions` (16 open, 4 working, 20 rounds) |

More: [model profiles and reasoning](model-profiles-and-reasoning.md), [tiers, tools and hooks](tiers-tools-and-hooks.md),
[a restart that claims its runs](restart-and-worker-id.md).
