# Upgrade a deployment: signing, split topology and the settings file

Part of [what can need your hand](what-can-need-your-hand.md).

* **Signing model calls** (a turn key, `RUN_CERT_*`, or a `Prompt-Statement`) is **removed, with no replacement
  setting** (owner's decision, 2026-12-03). Every `TURN_*` and `RUN_CERT_*` setting is exit 78; the `coder-signed` image and `run-signer` sidecar
  are gone; the chart refuses `turnSigning`, `turnSigningKey` and `image.signedRepository`. A model call now carries the person's `Prompt-User-Signature` and `Prompt-Binding`, from
  the `{"user", "binding"}` entry of `prompt-statement/v1`; an entry with a `statement` member is refused. The gateway
  checks the pair. Remove the settings and point the image at `coder`
  ([model calls](../../reference/environment/04-a2a-features-signing-traces-and-notifications-07.md#the-persons-signature)).
* **`topology: split`**: one `helm upgrade` rolls the front and the worker together. For the release that added
  `child-sessions/v1`, the workers should go before the control plane; whether one upgrade meets that is *unverified*.
* **A release from before the settings became a file (ADR 0099)**: your values do not change. The pod's settings move from its environment to the `<release>-config` ConfigMap, so `kubectl describe` no longer shows them. Read them with `kubectl exec <pod> -- adam-coder config print --sources`. `config.extraEnv` still wins.
