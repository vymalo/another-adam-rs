# A message that arrives while a run finishes

A message delivered while a transition runs is not in the `Ctx` inbox of that transition: the next transition
reads it, and a `Park` that was returned meanwhile is woken by it. A `Done` is different: it ends the run, and
the message would stay unread in a run that is over. An agent that must not do that (the `steer/v1` agents of
`adam-llm-agent`, which promise an accepted message is never lost) calls `Ctx::reopen_on_arrival()` in the
transition. Then, **in the commit itself** (a compare-and-set on the record, which a delivery changes, so no
message can slip in between a check and the commit), a `Done` committed with a message that arrived meanwhile
is committed as a `Continue`: the run stays runnable with the state the `Done` carried, its output is dropped,
and the next transition reads the message before the agent can finish again. `Fail`, `Park` and `Continue` are
committed as always, and a transition that did not call it is committed as before. The agent promises that its
next `step` reads the inbox and that stepping it again after a `Done` is harmless. `Ctx::arrived()` is the live
(not journaled) count of the messages that came during the transition, for an agent that wants to answer them
