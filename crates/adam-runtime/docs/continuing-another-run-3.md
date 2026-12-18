# Continuing another run (3)

  the prior is read or `init_continuing` runs, so a repeat works when the prior is gone), and
  `Runtime::start_continuing(agent, input, conversation, prior)` is `start` for one (it delivers to the
  conversation's open run if there is one, and then does not read `prior`). The prior state is read with
  `Store::load_run` (so every store works, and no store method was added) and decoded as the registered
  `State`, which is why a front process that registered only the `AgentStarter` can do it.
* **Checked:** `prior` exists (`RuntimeError::NotFound`) and is a run of `agent` (`RuntimeError::WrongAgent`,
  class `Invalid`, so its state is this agent's; its text names the run, and `adam-a2a-runtime` never shows it
  to a client). **Not checked:** whether the caller may continue it (same owner, same conversation):
  the runtime has no owners, and `adam-a2a-runtime` checks that before it calls. Its status does not
  matter; an agent that continues an unfinished run copes with a half-done turn.
* A `prior` state that does not decode as the agent's state is not an error: the run starts as `init`
  says, and a warning says so (the decoder's kind of error, never its text, which can quote the
  conversation).
