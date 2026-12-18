# Embed: the example

Part of [embed adam in an application](../embed-in-an-app.md).

`crates/adam-engine/examples/chat` is a terminal chat. `main.rs` builds the engine, `app.rs` is the loop (driven by
`tests/example.rs`). Its model client, `adam-model-openai`, is a dev-dependency: the engine's tree has none.

```rust
let model: DynModel = Arc::new(OpenAiCompatible::new(OpenAiConfig::new(base_url, key))?);
let folder = AgentFolder::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/chat"))?;
let store: DynStore = Arc::new(MemoryStore::new());
let engine = Engine::builder(store, folder.def, model, alias).start().await?;
app::run(engine, BufReader::new(tokio::io::stdin()), std::io::stdout()).await?;
```

To ship the agent inside the application, [compile the folder in](compile-the-agent-in.md); the line above reads it from disk (the development path).

```sh
MODEL_BASE_URL=https://gateway.example.com/v1 MODEL_API_KEY=... MODEL=my-model \
  cargo run -p adam-engine --example chat            # add: -- --dir /path/to/dir  for a local agent
```

A plain line is `send`; `/steer <text>`, `/answer <text>`, `/approve`, `/deny [reason]`, `/cancel`, `/list` and
`/quit` are the other calls. The host's tool `save_note` has a hook that asks first, so "remember to buy milk" prints
an approval. With `--dir`, writes and commands ask too; reads pass. A send while the run waits is its answer, while it
works it steers (`Turn::delivered` says which). When input ends, the example follows the run to its end or question.
