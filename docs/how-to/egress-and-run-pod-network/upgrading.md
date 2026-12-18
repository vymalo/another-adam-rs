# Egress: upgrading

Part of [the egress proxy and the network of run pods](../egress-and-run-pod-network.md).

A deployment that already has run pods rolls the coder once. Run pods made before the proxy have no proxy variables, so no way out. The idle sweep (`runPods.idleSecs`, 900 s) or the end of their run replaces them. Before you upgrade:

* add any host your builds fetched from outside the list to `extraAllow`;
* add an in-cluster gateway's host to `extraNoProxy`.

`runPods.networkPolicy.enabled` is removed, and `false` is refused. The rest:
[upgrade an adam deployment](../upgrade-an-adam-deployment.md).
