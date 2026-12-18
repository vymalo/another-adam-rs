# The `CodeWorkspace` cases

Six cases over a `Harness`:

- the writable place works for a read and a write, by name, over an existing directory, and its root is
  where `git` is asked;
- with no name, a tool works in the writable place;
- an unknown name is an answer for the model (an error result), never a `ToolError`;
- a read-only place is given for a read and never for a write;
- the redactor scrubs the secret (a failure reports the secret's length, never the secret);
- a write is followed by the hook: `after_write` twice on the writable place, each `Ok`, empty or starting
  with a space or line break, never holding the secret.
