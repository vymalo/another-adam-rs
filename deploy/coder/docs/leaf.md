# The pod's signing leaf

The person's signature reaches the model gateway as two headers taken from the message ([the model calls](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-07.md#the-persons-signature)). The chart **refuses to render** the retired model-call signing values: `turnSigning.*`, `externalSecrets.properties.turnSigningKey` and `.turnVerifyKeys`, `image.signedRepository`, and `TURN_SIGNING_*`, `TURN_VERIFY_*`, `RUN_CERT_*` in `config.extraEnv`.

The pod can hold a leaf of its own (ADR 0109) that signs its model calls in process. Off by default; a render without it does not move.

| Value | Default | Effect |
|---|---|---|
| `leaf.enabled` | `false` | projects a service-account token, sets `LEAF_SOURCE=issuer`, readiness becomes `GET /readyz` |
| `leaf.issuerUrl` | `""` | the issuer's in-cluster `http` or `https` URL; **required** when enabled |
| `leaf.audience` | `another-idp` | the issuer's name, the token audience and `LEAF_ISSUER_AUDIENCE` |

Back to [the chart](../README.md). Next: [what it renders](leaf-render.md).
