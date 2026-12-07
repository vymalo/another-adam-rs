# Embed adam in your own program

adam-rs is a library first ([ADR 0001](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0001-library-first-host-roles.md)). A host binary composes
crates, and the shipped `adam-agent` and `adam-coder` are two such compositions. If you only need to serve an
agent made of files, do not embed: [Write an agent](write-an-agent.md). This page is about a server program. To run adam
inside an application with no server at all (a desktop or a phone), read [Embed adam in an application](embed-in-an-app.md).

The generated API of every library crate is on the site: [Rust API](../rust/adam/index.html){target="_self"}.

## Pick a level

| You want | Depend on | Entry point |
|---|---|---|
| a folder's agent inside your process | `adam-agent` (also a library, `publish = false`) and `adam-service` | `adam_agent::agents(def, card, workers)` then `adam_service::serve(&ServiceConfig, agents, shutdown)` ([`adam-agent` README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#library)) |
| your own agent with Rust tools | the `adam` facade | `use adam::prelude::*`: `#[tool]`, `tools!`, `LlmAgent`; `adam::include_agent!()`; features `macros` and `remote` (default), `a2a`, `mcp`, `dev` ([`adam` README](../../crates/adam/README.md)) |
| only the process plumbing | `adam-host` | `Role` and `Host`: register components with `.control_plane(name, f)` and `.worker(name, f)`; `Host::run(shutdown)` starts what the role runs and stops the control plane before the workers ([README](../../crates/adam-host/README.md)) |
| adam inside an application, with no server and nothing on the network of its own (a desktop or a phone) | `adam-engine` | `Engine::builder(store, agent, model, alias).start().await?`, then `send`, `steer`, `answer`, `cancel`, `list`, `get`, `events` and `shutdown`, with no A2A type in a signature ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md) slice 4; the SQLite store is still to come): the host gives the store, the model, the model profiles (and the root's reasoning level) and the secrets ([Embed adam in an application](embed-in-an-app.md)). Turn off `adam-a2a`'s `server`, `adam-a2a-runtime`'s `push`, `adam-assembly`'s `remote` (`adam`'s too) and `adam-ui`'s `thread-tools` on anything else you depend on, or Cargo turns them back on ([README](../../crates/adam-engine/README.md)) |
| a different database | implement `Store` | [Store adapters](../reference/store-adapters.md) |

## Steps

1. **Pin by full commit.** The crates are git dependencies on one 40-hex sha, never a branch or tag, all bumped
   together. Two revs mean two copies of the same traits, with errors that name types that look equal.

   ```toml
   adam-host = { git = "https://github.com/vymalo/another-adam-rs", rev = "<40-hex sha>", default-features = false, features = ["supervisor"] }
   adam-runtime = { git = "https://github.com/vymalo/another-adam-rs", rev = "<same sha>" }
   ```

2. **TLS is built in.** `adam-store-postgres` and `adam-notify-postgres` use `rustls` on `aws-lc-rs`; the
   `DATABASE_URL` chooses the mode (`sslmode`, `sslrootcert`, `sslcert`, `sslkey`). There are no TLS Cargo
   features any more (`sqlx` left with
   [ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)): a
   consumer that set `tls-rustls` or `tls-native-tls` removes the line.
3. **Configuration is the host's.** `adam-host` never reads the environment. With `adam-service` the variables
   are those of [Environment](../reference/environment/01-the-store-the-server-and-the-limits.md#both-binaries-adam-service); a host of your own owns its names.
4. **Map a failed `serve` to an exit code** with `adam_service::exit_code` (78 configuration, 69 dependency down,
   71 OS, 70 internal). A supervisor can then tell a restartable failure from one that is not.
5. **Leave `dev` and `mcp` off** unless you need them: a release build must not watch files or start MCP processes
   unless it opts in.

## Pitfalls

* `Role` is a closed enum. A new role at a later rev is a compile error in your `match`, on purpose
  (`runs_control_plane()` and `runs_workers()` avoid it). So are `Placement` and `ClaimScope`.
* A required trait method added at a later rev breaks implementers; the `adam-upgrade` skill walks through a bump.
* A tool is a plain `async fn` as well: unit-test it by calling it. Tools must be **safe to repeat**.

A worked consumer is `vymalo/another-agentic-system`: its crate `orchestrator/crates/agent-adam` hosts adam
agents in the orchestrator's process behind the off-by-default feature `agent-local`.

For an AI assistant doing this, use the `adam-embed` skill (`npx skills add vymalo/another-adam-rs --skill adam-embed`).
