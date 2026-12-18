# Starting without stepping

  the message, the agent's own read ids (`adam-llm-agent`) drop a repeat, and the link's id table
  drops it before the runtime is reached.

Tests: `tests/session_messages.rs` (a delivery, a repeat, a refused session, the notice, a notice
for a run that is gone) and `a_session_send_switch_round_trips_as_camel_case` in `src/session.rs`.

## Starting without stepping

Starting a run needs only a name and the initial state; stepping it needs the
whole agent, which usually holds a model, credentials and a sandbox. A process
that only accepts requests (an A2A front) registers an `AgentStarter` with
`RuntimeBuilder::starter` and holds none of those. A worker registers the
`Agent` under the same name and steps what the front started, over the same
store.
