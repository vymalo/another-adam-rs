# Question sets (`questions/v1`)

A run parked on a question whose interface (`pending_wait.ui`) is a question set (an object with non-empty `questions`, what `adam-ui`'s `questions` tool stores) reads as `input-required`. Its status message has two parts:

1. the question's text;
2. a data part of `application/vnd.vymalo.questions+json` holding the set. The status key and message id follow the set's digest, so another set is another status.

An inbound data part of `application/vnd.vymalo.questions-answer+json` goes, as it came, in the payload's `questionsAnswer` (`PAYLOAD_QUESTIONS_ANSWER`). Over 16 KiB it is `{"oversize": true}`; more than one part adds `answerParts`. The tool that asked reads it. A message that is only an answer is a message.

A line of the person's words that starts like an answer summary (`ANSWER_HEAD`, `The person answered your questions`) is marked `(typed) `, so only a tool's own summary reads as an answer (`answered_set(line)` reads the set a summary is for).

A2UI actions are the generic `The person used the interface: ...` line; no surface is a form's any more.
