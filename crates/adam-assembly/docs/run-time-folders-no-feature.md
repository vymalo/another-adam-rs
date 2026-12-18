# Run-time folders (no feature)

```mermaid
stateDiagram-v2
  [*] --> Defined: from_manifest
  Defined --> Defined: var, agent_var
  Defined --> Bound: bind, tools and vars are consistent
  Defined --> Refused: bind, a mistake in the files or the tools
  Bound --> Bound: state, model_aliases, model_profiles
  Bound --> Assembled: model, every agent built
  Bound --> Refused: model, a bad alias, effort or a missing state
  Assembled --> [*]: registered on a Runtime
  Refused --> [*]: the process does not start
```

## Run-time folders (no feature)

An agent does not have to be embedded. `AgentFolder::load(path)` reads one agent's folder when the process
starts, with the same loader `build.rs` uses (lenient: a warning is returned, an error is an `Err`), so a
deployment can change the instructions, the card, the skills or the `mcp.json` of an agent by changing
a mounted folder, without a build. It is read once, and a change on disk is picked up by the next start.
