# Embed a local agent over the person's directory

Part of [Embed adam in an application](embed-in-an-app.md).

[ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md) slice 7 part 2: the engine can give the
agent the file and command tools over a person's own directory. A hook asks before every write or command, and the
host answers with the same `approve` as for any other hook.

```rust
let engine = Engine::builder(store, agent, model, alias)
    .local_agent("/path/to/persons/dir")   // opens the directory once at start
    .start()
    .await?;
```

[`EngineBuilder::local_agent`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#the-api) opens the directory at `start` (with
`PersonDir::new(&path, std::iter::empty::<&str>())`, no `&[]`) and refuses an unreadable one with
`EngineError::Invalid` (a missing path, a file or a symlink). The directory is **never owned, cleaned or restored**. A write stays and a command's changes stay. The run's listing
tells the model what a command changed (the same listing `PersonDir` keeps for every command), and nothing is undone.

Reads pass without asking. Writes (`write_file`, `edit_file`, `apply_patch`) and commands (`run_command`, `run`) always
park the run in `RunState::AwaitingApproval`. A missing or empty argument still asks, so the run never bypasses the
approval.

The hook's question names one of three things:

* the tool and the path;
* the patch's paths (`+++ <component>/<path>` or `+++ <path>`, the first component dropped as `git apply -p1` does), up
  to 8, then "and N more";
* the shell line and, when set, the `cwd`.

The eleven tools are the same `adam-code-tools` bodies the coder uses (`read_file`, `read_files`, `list_files`,
`find_files`, `search_files`, `write_file`, `edit_file`, `apply_patch`, `run_command`, `run`, `read_output`). The three that look around
(`list_files`, `find_files`, `search_files`) read at once, with no question, and stay in the directory as `read_file`
does: `..`, an absolute path, `.git` and a link that leads out are refused, a link is never followed (a search does not
open it), and a page is bounded (a listing 200 entries, a search 20,000 files and 256 MiB read, 30 seconds). Where the
directory is a git repository, `find_files` and `search_files` leave out what git ignores; where it is not, or git
cannot answer, the directory is walked, and nothing is left out but `.git` (a walk past 200,000 files or 50,000
directories is an error that says to narrow `path`). A walk reads no ignore rules, so a folder that is no repository shows the model every file in it:
the person picks the folder, and the app says so. The coder's `repo` (slot/repo) argument is dropped, because a
`PersonDir` is one place and the model never picks one. Their schemas and doc comments are the coder's, so the model
sees the same tool description here as on a coder run.

A host that wants its own composition registers the pieces by hand:
[`adam_engine::local_agent::tool_set`](../../crates/adam-engine/src/local_agent.rs) is the `ToolSet`, and
[`adam_engine::local_agent::plugin`](../../crates/adam-engine/src/local_agent.rs) is the asking hook. Add them to
the builder the same way you would any host tool or hook.

The example (`crates/adam-engine/examples/chat`) takes the directory as `--dir <path>`. With it, `remember to buy
milk` writes `notes.txt` (after the host's `/approve`), and `ls` runs (after the host's `/approve`); without it,
the example is the chat-only one. The embedded tree now carries `adam-code-tools`, `adam-macros` and
`adam-llm-agent`'s `schema` feature; `tools/embedded-deps/check.sh` is the gate (no binary refers to
`adam_llm_agent::__private::schemars`).
