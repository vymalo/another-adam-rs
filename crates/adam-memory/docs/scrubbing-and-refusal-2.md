# Scrubbing and refusal (2)

Every text passes through the injected `Scrubber` before it is stored. A text that still holds
`REDACTION_MARKER` after the scrub is refused (`MemoryError::Redacted`), not stored: the caller
sees the refusal, and nothing is written. An **agent-scoped** text may not name a repository, a
path, a URL, a host or an e-mail address (`MemoryError::NamesAddress`); a repository-scoped one
may. The detector knows these shapes: a scheme (`://`), an address with an `@` and a dotted domain,
a host with a dotted name or `localhost` (with or without a port), an absolute or relative path,
a drive letter, a token with two or more slashes, and a token with a code extension. It is
conservative: a false positive refuses a write, which decision 12 makes the safe side.

An evidence record obeys the same text rules as a lesson, through the same helpers `prepare` uses: its
root cause and remedy are scrubbed, refused with the marker (`Redacted`) and refused when they name an
address (`NamesAddress`), whatever the audience.
