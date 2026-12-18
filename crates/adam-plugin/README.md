# adam-plugin

The vocabulary of the hooks around the agent loop (ADR 0050, slices H1, H1b, H5). A compiled plugin may allow, rewrite
or refuse a person's message before a model sees it, rewrite or refuse a tool call, ask a person, stop the run, or
rewrite what a tool answered. This crate is only the vocabulary: it depends on neither the loop nor the runtime.

[`adam-llm-agent`](../adam-llm-agent/README.md) wires a set in with `LlmAgentBuilder::hooks(HookSet)` or `.plugin(one)`.

- `message_received` runs in the step that takes a message in, a step of its own taken only when a set is installed.
- `before_tool` and `after_tool` run **inside** the call's journaled step `tool:<call id>` and record the verdict
  there, so a replay asks no hook again. A hook gets no `Ctx` and cannot add a step.
- A call's step records `adam_llm_agent::HookedOutput` (`output`, flattened, plus `hooks` and the rewritten `args`). A
  message's step records `MessageDecision` (`text` if rewritten, `hook` if refused). A record from before hooks is a
  bare output and still decodes.

## Pages

[Rules](docs/rules.md) · [`Plugin` and `Decision`](docs/plugin.md) · [`HookSet` and hooked values](docs/hookset.md) · [`HookAction`](docs/action.md) ·
[Custom events](docs/events.md) · [Tests](docs/tests.md) · [`Audit`](docs/audit.md)
