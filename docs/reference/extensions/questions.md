# The questions entry

`questions/v1` has no `params`. Version 1 fixes the limits. A set has 1 to 8 questions and at most 64 KiB. A question has 2 to 20 options. An answer has at most 16 KiB.

An agent asks with its tool `questions { title?, intro?, questions[] }`. The tool adds `v` and `askId`, checks the set
with the crate `adam-questions`, and **refuses an invalid set to the model with the error's code**.

A valid set parks the run. Its status message holds, in order, the questions as numbered text lines and a data part of
media type `application/vnd.vymalo.questions+json` with the set.

The answer is a data part of `application/vnd.vymalo.questions-answer+json` (files it names are `file-refs/v1` parts). A
broken one is asked again with its code; a good one reaches the model as a short summary.

An option may carry `code`: up to 2 KiB of plain text, the lines it stands for. The agent sends it only when the person's latest
message has `{"optionCode": true}` in its metadata under the extension's URI. For any other client the code is in the
question's `description`.

- "Not now" (`skipped: true`) ends the call and the run goes on.
- Words typed instead of the set reach the model as they are. No words are a consent to a repository or a merge.
- `ask_user` and its `Choices` form are gone.
- An option's `explore` is dropped: the agent offers no `child-sessions/v1` helper, which the contract says to treat so.
