# The thread-tools endpoint (3)

server.lists(); server.calls(); server.catalog_requests();   // what it was asked
server.authorizations(); server.refused();                 // the headers it saw, and the 401s
```

`get_ui_catalog` has the contract's input (`knownDigest?`) and output (`structuredContent` and the same JSON as text:
`{catalogId, version, digest, unchanged, catalog?}`); a name nobody owns is the protocol error `-32602`. `turn_output` is
listed only after `enable_turn_output` (so the tests written before it are unchanged): it keeps the texts it accepts,
refuses blank text (`text must not be empty`), more than 65536 bytes (`text must be at most 65536 bytes`) and, after
`end_turn`, everything (`this turn is over`), as the real tool does. `Call::meta` is the request's `_meta` without the
client library's own `progressToken` (`None` when nothing else was sent). A delayed call that the client drops (a cancel,
a timeout) stops counting in `in_flight()`.
