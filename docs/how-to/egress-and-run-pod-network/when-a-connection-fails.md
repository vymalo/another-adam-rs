# Egress: when a connection fails

Part of [the egress proxy and the network of run pods](../egress-and-run-pod-network.md).

| The run sees | It means | Do |
|---|---|---|
| a timeout | the tool ignored `HTTPS_PROXY`, or the network plugin drops the proxy's traffic | check the tool reads the variables; check the proxy pods are Ready |
| `403` `host not allowed` | not on the list | [add it](let-a-build-reach-one-more-host.md) |
| `403` `only HTTPS through CONNECT` | plain HTTP through the proxy | use `https://`, or an in-cluster rule |
| `403` `no public address` | the name resolves to a private, loopback or IPv6-only address | refused on purpose; the list cannot fix it |
| `502` or `504` | the name does not resolve, or nothing connected in 10 s | the host is down or unreachable: not a list problem |
| `503` | the proxy's connection limit | wait, or raise its replicas |
| a `403` quota message when the pod is made | not the proxy: the run pod quota is full | [stuck runs](../read-a-stuck-run/a-long-step.md) |

The proxy logs one JSON line per decision (decision, reason, host, port; never a path, query or header). Read the pods
of the Deployment named for the chart's full name and `-egress` (`coder-egress` for a release `coder`). A refusal is
`egress request refused` with the reason.
