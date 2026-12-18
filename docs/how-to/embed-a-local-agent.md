# Embed a local agent over the person's directory

Part of [embed adam in an application](embed-in-an-app.md). The engine can give the agent file and command tools
over a person's own directory (ADR 0047 slice 7 part 2). A hook asks before every write or command; answer with `approve`.

```rust
let engine = Engine::builder(store, agent, model, alias)
    .local_agent("/path/to/persons/dir")   // opens the directory once at start
    .start()
    .await?;
```

[`local_agent`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/crates/adam-engine/README.md#the-api) opens the directory at `start` and refuses an unreadable one
(a missing path, a file, a symlink) with `EngineError::Invalid`. The directory is **never owned, cleaned or
restored**: a write stays and a command's changes stay. The run's listing tells the model what a command changed.

Reads pass without asking. Writes (`write_file`, `edit_file`, `apply_patch`) and commands (`run_command`, `run`) park the
run in `RunState::AwaitingApproval`; a missing or empty argument still asks. The question names the tool and path,
the patch's paths (up to 8, then "and N more"), or the shell line and `cwd`.

* [The tools and their limits](embed-a-local-agent/the-tools.md)
* Your own composition: [`tool_set`](../../crates/adam-engine/src/local_agent.rs) is the `ToolSet` and `plugin` the asking hook; add them like any host tool or hook.
* The example takes `--dir <path>`: "remember to buy milk" writes `notes.txt` and `ls` runs, each after `/approve`.
