# Channels and payloads

| Channel | Payload |
|---|---|
| `{prefix}events` | `{"v":1,"o":"<origin uuid>","run":"<run id>","agent":"<name>","event":{"type":"progress","message":".."}}` (`event` is a `RunEvent`) |
| `{prefix}signals` | `{"v":1,"type":"runnable","run":"..","agent":".."}` or `{"v":1,"type":"finished","run":".."}` |

`o` is a random id per `PgNotify`: a process skips the events it sent (it
delivered them locally when it emitted them), so nothing is delivered twice and
nothing is ever re-published. Signals carry no origin: a publisher's own
subscribers get them back through the database, like everyone's. A payload of
another `v`, or one that does not parse, is ignored (debug log).

`NOTIFY` rejects a payload of 8000 bytes or more, so nothing over
`MAX_PAYLOAD_BYTES` is sent:
