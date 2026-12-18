# adam-model-anthropic: cache and binding

## Cache order

The prefix is tools, system, messages. With the cache on, `cache_control` marks three of the four allowed places. They are the last tool the run **started with** (never a deferred one), the system block and the last non-thinking block of the history. A tool added later does not move it.

## Binding

A turn is bound to **model alias, wire and endpoint** (`anthropic:` plus a fingerprint of the base URL, not the path). One URL on two wires is two bindings. Its blocks, kept in `ProviderTurn::items`, go back only to the same binding. Elsewhere the request is rebuilt from neutral fields, so a switch loses the thinking and nothing else. A modified thinking block is a `400`, so they are never rebuilt.
