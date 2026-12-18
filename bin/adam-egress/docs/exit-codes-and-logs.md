# Exit codes and logs

| Code | When |
|---|---|
| 0 | clean shutdown on SIGTERM or Ctrl-C: no new connection, open tunnels get up to 25 s |
| 78 | configuration (the log line lists every problem) |
| 71 | `EGRESS_LISTEN` cannot be bound |

A failure is one JSON line, `adam-egress failed`, with the cause chain. Classes: `src/error.rs`. All codes: [the errors page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#exit-codes).

## Logs

JSON on stdout, one line per decision (`src/server.rs`):

```json
{"level":"WARN","fields":{"message":"egress request refused","decision":"refuse","reason":"host not allowed","status":403,"host":"evil.example","port":443,"client":"10.244.1.7:51234"}}
```

An allowed tunnel logs `egress tunnel opened` with `upstream`. `detail` adds what was found, such as the range of an address.

The log holds a valid host name (or a short IP literal) and a port. It never holds a path, query, header (so not `Proxy-Authorization`), user information or a tunnel byte. A test sends all of them and reads the log. `GET /healthz` is not logged.

With `OTEL_EXPORTER_OTLP_ENDPOINT` set, spans are exported beside these lines. A failed export is the SDK's own log line, never a connection failure.

Back to [adam-egress](../README.md).
