# adam-plugin: `HookAction`

What `Act` asks the loop to do as its own journaled step (ADR 0050 decision 11, H1d): `Compact`, or
`Declared { name, version }`. **Open on purpose** (`#[non_exhaustive]`). A plugin declares an action with `actions()`
(`ActionSpec { name, version, schema }`, same name rules and namespace check as a custom event). The loop runs it in
`action:<turn>:<i>` with the plugin's `perform`, recorded in the step that asked.
