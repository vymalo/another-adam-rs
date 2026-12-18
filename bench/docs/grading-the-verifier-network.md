# Grading: the verifier's network

Part of the [bench guide](../README.md).

**The verifier's network is an allow-list:**

| Value | Network |
|---|---|
| `none` | no network |
| `default` | the internal `verifier` network, shared by the gradings |
| `public` | the `egress` network, alone in its window: a route to the internet, as upstream's `network_mode = "public"` means (the agent's `no-network` is none) |
| a name in `tasks.verifierNetworks` | the local configuration's own network |

`host` and anything else is refused, when the task is read and again when the container starts.

**A `public` verifier is probed first.** Before the patch is applied, the grading container opens TCP to each of `registry.npmjs.org`, `pypi.org` and `proxy.golang.org` on 443 (`EGRESS_PROBE`, bash's `/dev/tcp`, 20 s each). A failure ends the attempt with exit 98, an infrastructure error. A network with no route out makes the grade `invalid` and a check's verdict `infra` (not recorded), never a fail or `gold-fails`.

No proxy is given to a verifier, so a host whose containers reach the internet only through a proxy cannot grade `public` tasks.
