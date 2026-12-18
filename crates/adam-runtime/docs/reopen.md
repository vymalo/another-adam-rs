# A message that arrives while a run finishes

A message delivered during a transition is not in that transition's `Ctx` inbox. The next transition reads it, and a
`Park` returned meanwhile is woken by it. A `Done` ends the run, and the message would stay unread.

An agent that must not lose a message (the `steer/v1` agents of `adam-llm-agent`) calls `Ctx::reopen_on_arrival()`
in the transition. The commit then decides, in one compare-and-set on the record, which a delivery changes:

![What the commit does with a Done](reopen.svg)

The agent promises that its next `step` reads the inbox, and that stepping again after a `Done` is harmless.

`Ctx::arrived()` is the live, not journaled, count of messages that came during the transition. Use it to answer them
in the same step.

Not counted:

- a child's `adam.run.finished` notice. A run that finishes has settled its waits, and the same notice a moment later
  is refused. A parked run is still woken by it.
- a copy of a message the run has read. A sender whose delivery was not acknowledged sends it again under the same
  id. An agent that passes its read ids to `Ctx::read_already(&ids)` (`adam-llm-agent` does) gets no empty turn.

Tests, on every store: `a_done_that_asked_to_reopen_goes_on_when_a_message_arrived`, `..._finishes_when_nothing_arrived`,
`a_done_that_did_not_ask_finishes_past_a_message`, `a_childs_notice_that_lands_while_a_run_finishes_does_not_reopen_it`,
`a_message_beside_a_childs_notice_still_reopens_the_run`.
