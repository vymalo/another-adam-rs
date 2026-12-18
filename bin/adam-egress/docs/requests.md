# What a request gets

![The path of a CONNECT: read the head, check, resolve, connect, tunnel. Any step can end in a refusal.](requests.svg)

| Request | Answer |
|---|---|
| `CONNECT name:port`: name listed, port in `EGRESS_PORTS`, a public IPv4 address answers | `200`, then the tunnel |
| `CONNECT` to an IP literal, or a port or name not allowed | `403` |
| name resolves to no public IPv4 address (DNS rebinding) | `403` `no public address` |
| any other method | `403` `only HTTPS through CONNECT` |
| not HTTP, or target not `name:port` | `400` |
| head over 8 KiB or 64 headers, or slow | `431` / `408` |
| name does not resolve, or no address connects | `502` |
| resolve or connect over 10 s | `504` |
| `EGRESS_MAX_CONNECTIONS` reached | `503` |
| `GET /healthz` | `200` `ok`, not logged |

Every refusal is a short plain-text body with `Connection: close`.

The name is resolved once and the proxy connects to the address it checked, so a second DNS answer cannot differ.

Back to [adam-egress](../README.md).
