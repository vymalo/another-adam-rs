# Continuing another run (2)

* `Agent::init_continuing(input, prior, prior_run)` and `AgentStarter::init_continuing(..)` return the
  first state of a run that continues run `prior_run`, whose last committed state is `prior`. The default
  ignores both and returns `init(input)`, so an agent that does not override it is unchanged. **A wrapper
  that delegates `init` to another agent must delegate `init_continuing` too**, or the continuation stops
  at the wrapper.
* `pending_inbox_of(&RunRecord)` reads the messages a run holds that its agent has not consumed yet (head or whole state alike), for a reader that must see what a delivery already changed: `adam-schedule` lists a schedule as paused from a pause it has not stepped.
* `RunStarter::start_owned_firing(id, agent, input, conversation)` (from `Ctx::run_starter`) starts a root run in a conversation a person owns, `<subject>:schedule/...` only (`OWNED_FIRING_CONTEXT_PREFIX`): the firing of a schedule that person made (`adam-schedule`). `RuntimeBuilder::is_registered(name)` says whether a name is registered.
* `Runtime::start_with_id_continuing(run, agent, input, conversation, prior)` is `start_with_id` for such
  a run (idempotent: `true` if created, `false` if `run` already existed, which it finds out **first**, before
