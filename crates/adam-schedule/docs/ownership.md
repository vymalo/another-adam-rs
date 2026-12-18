# Schedules: ownership of a firing

`Owner { subject, id, person? }` in `SchedulerState`. When set, each firing starts in `owned_firing_conversation_id`
(`<subject>:schedule/<id>@<due>`) through `RunStarter::start_owned_firing`: a task of that caller (`adam-a2a-runtime`
reads `<subject>:<context>` as ownership).

`person` (`{"sub", "links"?}`) is what the agent verified when the schedule was made. Each firing adds it to the
context as `PERSON_CONTEXT_KEY` (`vymalo.verifiedPerson`), asserting nothing at fire time. `list` and `delete` leave
out a schedule made for another person.

A folder schedule has no owner and fires unowned.
