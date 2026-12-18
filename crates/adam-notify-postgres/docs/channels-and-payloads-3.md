# Channels and payloads (3)

  that predates the variant cannot read the event and drops it (debug log), so reasoning is never taken for text in a rolling deploy;
* a `Usage` (a model call's report, `usage/v1`) holds a call id, a step and two labels of at most 128 bytes each and seven
  counts: under 4 KiB even of control characters, so it always fits and crosses whole; a process that predates the variant
  drops it, like a `ReasoningDelta`;
* any other oversize event (`Progress`, `Custom`, `Artifact`) is not sent to
  other processes (debug log). A file artifact whose bytes alone are over a payload is dropped without being serialized
  (a file is up to 4 MiB; only a tiny one fits); Artifacts still reach subscribers through the
  durable poll, which reads `RunView::artifacts`. **There is no events table**: a table would make events replayable but add a
  write, a schema, a sequence and a retention job to every event, for a
  best-effort stream whose durable half (status and artifacts) is already the
  run record. That option was considered and rejected;
* a signal is small unless the agent name is absurd, in which case it is dropped.
