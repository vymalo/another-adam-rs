# Keys

The rules that decide what a lesson may hold — the scope validation, the scrub, the redaction
marker, the address check, the bounds — are `adam-memory`'s own, through
`prepare`, so this adapter and the in-process reference enforce the same rules and
the same suite proves both. Every call validates the configured scope and the audience first,
before a key is built or a connection opened: an empty one is refused, not read. A retired lesson
is kept and no longer served (decision 10): nothing is deleted.

`MEMORY_URL=redis://…` (or `rediss://…` over TLS) selects this adapter in `adam-agent` and `adam-coder`
(scope: the agent's name); `open` only parses the URL and the first call connects, so the deployment's Redis needs the
durability settings below.

## Keys

One Redis hash per `(scope, audience)`:

```text
<prefix>:<scope_len>:<scope>:<audience>     (prefix "adam-memory:v1" by default)
```
