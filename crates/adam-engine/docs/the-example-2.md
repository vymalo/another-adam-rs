# The example (2)

* `main.rs` builds what the host gives: the model with `adam-model-responses` from `MODEL_BASE_URL`, `MODEL_API_KEY` (unset
  or empty sends no header; not UTF-8 is an error that names the variable) and `MODEL`, the names `adam-service` uses; a
  `MemoryStore`; and the agent, `examples/chat/agent/`, read at startup with `AgentFolder::load` from
  `CARGO_MANIFEST_DIR`, the build machine's path: the development path. An application ships its agent with
  `include_agent!` instead (a comment shows how).
* `app.rs` is the loop, `run(engine, input, out)`: a plain line is a `send` to the conversation; `/steer <text>`,
  `/answer <text>`, `/approve`, `/deny [reason]`, `/cancel`, `/list` and `/quit` (which says `[stopping: the current step finishes first]` while a
  step is in flight). At the end of the input it follows the run to its end or its question, then shuts the engine
  down, so `printf 'hi\n' | ...` prints the answer. A send that starts a new run first reads the last one's end. It prints
  the followed run's text as it streams (a piece by its `offset`, so a repeat is not printed twice), its question when
  it waits (read with `get` on a `Status`), `[behind: N events skipped]`, and how it ended; a refusal is printed with
