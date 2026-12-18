# The `CommandWorkspace` cases

Thirteen cases, each running a command through `commands::run` with `shell::shell_spec` in the writable place.

- A command runs in the writable place; `session` reports its environment to the usage.
- A long output holding the secret is shown as head and tail and kept by `output::settle`, neither holding it;
  the kept text read back page by page has `[redacted]` and its last line. A short output is shown whole,
  scrubbed, and nothing is kept.
- `timeout_of` refuses 0, a negative timeout and one over `limits().timeout`, and gives the limit when none is asked.
- **The guard**, taken on the writable place and settled after: a look that changes nothing is `Unchanged` (or
  `Unwatched`); a look that writes is never `Unchanged`, and an undone file is gone; a make that writes keeps
  the file; a make that changes nothing is `Unchanged`; a make that adds a branch where `HEAD` exists is
  `Undone { restored: true }` with the branch gone (a place with no repository checks nothing; a `.git` git
  cannot read fails).
- `after_run`, `refusal_note` and `missing_tool_answer` hold no secret.

An output longer than what is captured reaches `kept()` unscrubbed: also run
`adam_llm_agent::kept_outputs_conformance` over the keeper.
