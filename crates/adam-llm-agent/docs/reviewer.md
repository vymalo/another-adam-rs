# adam-llm-agent: the reviewer

ADR 0096.

`ModelReviewer::new(model, alias)` is the `Reviewer` of the built-in promotion pass. The binaries give it the model that `MEMORY_PROMOTION_REVIEWER_*` configures, else the deployment's. The other judge is an A2A delegate (`MEMORY_PROMOTION=a2a`).

It makes one model call per candidate lesson, with no tool, at temperature zero. The model gets the text and counts (no id, no L1 label) as data and answers `{"decision": "approve" | "reject", "reason": "..."}`.

- No answer: `ReviewError::Unavailable`, and the pass defers the candidate.
- Another shape: `Malformed`.
- Nothing in the answer can change the lesson's text.
