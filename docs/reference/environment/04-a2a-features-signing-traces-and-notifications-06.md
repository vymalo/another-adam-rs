# Optional a2a features, signing, traces and notifications (6)

| Variable | What it does | Default |
|---|---|---|
| `LEAF_CHAIN_FILE`, `LEAF_KEY_FILE` | with `files`: the PEM chain, leaf first, and the leaf's PKCS#8 PEM key; read again at each renewal. Without them, exit 78. Set with another source, exit 78 | unset (required with `files`) |

`none` is the default because a local run has no issuer and the issuer's address has no safe default. The chart sets
`issuer`. Where a deployment holds a leaf, the default of `MODEL_AUTH` is `leaf`.

**Readiness follows the leaf.** `GET /readyz` answers 200 while the process holds a leaf that has not ended, and 503
before the first leaf and after the last one ended (the process stops signing then). The route is public and is on the
listener of `/healthz`, which stays liveness. With `LEAF_SOURCE=none`, `/readyz` answers 200.
