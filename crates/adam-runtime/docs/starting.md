# Starting without stepping

Stepping a run needs the whole agent: model, credentials, sandbox. Starting needs a name and the initial state. A
front that only accepts requests registers an `AgentStarter` (`RuntimeBuilder::starter`). A worker registers the
`Agent` under the same name and steps what the front started, over the same store.

```rust
let runtime = Runtime::builder(store).starter(MyStarter).build();
let run = runtime.start("my-agent", inbound, None).await?;
// worker: Runtime::builder(store).agent(MyAgent)...run_worker(..)
```

- `start`, `start_with_id` and their continuing variants work for both kinds. An unknown name is `UnknownAgent`.
- `run_worker` claims only names registered with `.agent(..)`. A runtime with starters only warns once and claims
  nothing: the run stays `Runnable` until a worker with the agent takes it.
- The last registration of a name wins, with a warning.
- `starter.init` must return the state the agent decodes. The runtime cannot check this across processes. A mismatch
  starts the run, then fails it as permanent on the first step, naming the agent.

See `adam_llm_agent::LlmStarter` and `adam_coder::CoderStarter`.
`RuntimeBuilder::is_registered(name)` says whether a name is registered.
