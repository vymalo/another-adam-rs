# A message that arrives while a run finishes (2)

in the same step instead of finishing and being reopened. Neither counts a child's `adam.run.finished` notice
(*Child runs*): a run that finishes has settled its waits, and the same notice a moment later is refused, so a
notice that races a parent's timer does not cost the parent another turn (a parked run is still woken by it).
Nor does either count **a copy of a message the run has read**: a sender whose delivery was not acknowledged
delivers the same message again under the same id, and an agent that tells the transition which ids it has read
(`Ctx::read_already(&ids)`, which `adam-llm-agent` does with the ids its state remembers) is not given a turn
with nothing new to answer. The copy stays in the inbox, where the next transition drops it.
Tests: `a_done_that_asked_to_reopen_goes_on_when_a_message_arrived`,
`a_done_that_asked_to_reopen_finishes_when_nothing_arrived`, `a_done_that_did_not_ask_finishes_past_a_message`,
`a_childs_notice_that_lands_while_a_run_finishes_does_not_reopen_it` and
`a_message_beside_a_childs_notice_still_reopens_the_run`, on every store of the suite.
