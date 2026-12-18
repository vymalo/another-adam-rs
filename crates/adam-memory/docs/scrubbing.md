# adam-memory: scrubbing and refusal

Every text passes through the injected `Scrubber` before it is stored. A text that still holds `REDACTION_MARKER` afterwards is refused (`MemoryError::Redacted`) and nothing is written.

## Names an address

An **agent-scoped** L1 text may not name a repository, path, URL, host or e-mail address (`NamesAddress`). A repository-scoped one may. The detector recognises:

- a scheme (`://`);
- an `@` address with a dotted domain;
- a dotted host name or `localhost`, with or without a port;
- an absolute or relative path, or a drive letter;
- a token with two or more slashes;
- a token with a code extension.

It is conservative on purpose: a false positive refuses a write, which decision 12 makes the safe side.

## L2 and evidence

An L2 lesson's text (root cause, remedy, rationale, anchors) may not name any of those shapes **whatever its audience** (decision 5). An evidence record obeys the same rules through the same helpers `prepare` uses: scrub, refuse the marker, refuse an address.

The audience is a key. It is validated and bounded, **never scrubbed**, because `recall`, `retire` and `forget` look it up by the same text. Provenance labels are scrubbed and bounded. Nothing looks them up, so they may name a tool or model.
