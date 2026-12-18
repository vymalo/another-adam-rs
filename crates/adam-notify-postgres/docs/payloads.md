# notify-postgres: channels and payloads

| Channel | Payload |
|---|---|
| `{prefix}events` | `{"v":1,"o":"<origin uuid>","run":"<run id>","agent":"<name>","event":{"type":"progress","message":".."}}`; `event` is a `RunEvent` |
| `{prefix}signals` | `{"v":1,"type":"runnable","run":"..","agent":".."}` or `{"v":1,"type":"finished","run":".."}` |

`o` is a random id per `PgNotify`. A process skips events it sent, having delivered them locally, so nothing is
delivered twice or re-published. Signals carry no origin: a publisher's own subscribers get them back through the
database. A payload of another `v`, or one that does not parse, is ignored (debug log).
