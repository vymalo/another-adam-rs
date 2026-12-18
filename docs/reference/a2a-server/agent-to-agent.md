# An agent that calls another agent

A remote subagent (`a2a:` in a subagent file) whose card lists `COMPACT-COSE` is called on the compact signed wire with
the caller's own leaf. The call passes the person's envelope on unchanged: `user`, `binding`, and the `content`,
`forwardedProps` and `thread` the run kept (ADR 0110, decision 3).

There is **no silent fallback**. Such a card is called on that wire. The call is refused with a plain error when the process has no leaf or the round has no envelope. Standard bindings and the bearer are for an agent whose card offers only
those.

Two limits when you deploy:

- **The envelope has a validity window** (`iat` at most 300 s old). A poll or cancel of a long task after the window is
  refused. A cancel is best effort; the round still ends at its time limit.
- **The receiver must list the agent the person addressed first** in `identity.agent_names` (`IDENTITY_AGENT_NAMES`). The
  binding names that agent, not the forwarder. A receiver that lists only its own name refuses the call with
  `prompt_signature_invalid`.
