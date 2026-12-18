# Variables

Read once at startup, the file too: a change is a restart. Problems are reported together (exit 78). Same table: [environment reference](../../../docs/reference/environment/07-the-egress-proxy-git-sandbox-and-local-stack-01.md#egress-proxy-adam-egress).

| Variable | Meaning | Default |
|---|---|---|
| `EGRESS_LISTEN` | address to listen on | `0.0.0.0:3128` |
| `EGRESS_ALLOW_FILE` | allowed hosts, one per line; `#` comments | unset |
| `EGRESS_ALLOW` | allowed hosts, comma-separated, added to the file's | unset |
| `EGRESS_PORTS` | ports `CONNECT` may name | `443` |
| `EGRESS_DENY_CIDRS` | extra IPv4 ranges never dialled, e.g. `10.96.0.0/12` | unset |
| `EGRESS_IDLE_SECS` | idle tunnel closed after this long (1 to 86400) | `300` |
| `EGRESS_MAX_CONNECTIONS` | connections at once (1 to 1000000) | `1024` |
| `RUST_LOG` | log filter | `info` |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | OTLP/HTTP collector, see below | unset |
| `OTEL_SERVICE_NAME` | `service.name` of exported spans | `adam` |

At least one host must come from `EGRESS_ALLOW` or the file. An entry that is not a name or a `.name` (`*.example.com`, a URL, an IP) is exit 78, and so is an empty list.

The OTLP endpoint is an absolute URL with no user, password, query or fragment (ADR 0075); a refused value is one warning. This static musl build has no TLS provider: use plain `http` to an in-cluster collector, or the `aws-lc` feature of `adam-otel` for `https`.

Fixed: head 8 KiB in 10 s, resolve and each connect 10 s, 4 addresses tried, 25 s to drain after SIGTERM.

Back to [adam-egress](../README.md).
