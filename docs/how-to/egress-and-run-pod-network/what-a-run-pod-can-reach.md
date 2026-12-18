# Egress: what a run pod can reach

Part of [the egress proxy and the network of run pods](../egress-and-run-pod-network.md).

| To | Through | Allowed by |
|---|---|---|
| DNS | directly | the run pods' `NetworkPolicy` |
| the egress proxy, TCP 3128 | directly | the same policy |
| an allow-listed host, HTTPS | the proxy: `CONNECT host:443` | the proxy's allow-list |
| an in-cluster target (a model gateway) | directly | `runPods.networkPolicy.extraEgress`, and the host in `runPods.egressProxy.extraNoProxy` |
| anything else | nothing | no rule |

The pod's template sets `HTTPS_PROXY`, `HTTP_PROXY` and their lower-case twins to the proxy's Service, and `NO_PROXY`
to `localhost,127.0.0.1`. A run's commands inherit them. **A tool that ignores the variables gets no connection:** the
policy denies a direct one, so the failure is a timeout, never a leak.

![A run pod, the proxy and the host](a-connection.svg)

The proxy sees a host name and a port, never a path, query or header. It does not open the TLS and holds no
credential. A host that is not listed gets `403`, and nothing is connected.
