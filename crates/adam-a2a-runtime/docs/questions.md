# Question sets and `sessionSend`

## Question sets (`questions/v1`)

A run parked on a question set (`pending_wait.ui` with non-empty `questions`) reads as
`input-required`, with the question text and a data part `application/vnd.vymalo.questions+json`.
An inbound data part `...questions-answer+json` goes whole into payload `questionsAnswer` (over 16 KiB:
`{"oversize": true}`). A person's line that starts like an answer summary is marked `(typed) `, so only
a tool's own summary reads as an answer.

A message's `metadata[questions/v1]` `{"optionCode": true}` says that its client reads an option's `code`. It is the run's
context `vymalo.questions` until the next message, which says it again or takes it away.

## `start.config.sessionSend`

A boolean: the person's switch on a session's `session_send` tool, set at session start. `false`
refuses the send; absent or `true` allows it. Any other type is `InvalidParams`. `SessionPatch` does
not carry it, so an edit cannot change it.
