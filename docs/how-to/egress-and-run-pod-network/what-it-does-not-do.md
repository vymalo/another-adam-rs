# Egress: what it does not do

Part of [the egress proxy and the network of run pods](../egress-and-run-pod-network.md).

* **It is inert where the network plugin does not enforce `NetworkPolicy`**: nothing forces a pod through the proxy.
  Kind's does; yours is *unverified* until you try a direct connection from a run pod.
* **It limits where a run sends bytes, not what.** A hostile prompt can bring its own credential for an allowed host:
  put no secret in a run.
* **Domain fronting and DNS** are not seen.
* **Only run pods are closed.** The coder pod's own egress (gateway, GitHub, MCP servers) is not.
* **IPv6 is denied**: no rule names a range, and the proxy connects over IPv4 only.
* **curl** is tried to read the variables; git, cargo, pip and go are documented to (*unverified*). The run image has no npm.

The rest of the pod's isolation: [run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md#run-pods).
