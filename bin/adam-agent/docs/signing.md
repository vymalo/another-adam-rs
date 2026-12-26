# Signing

Both profiles hold a signing leaf of their own when `LEAF_SOURCE` is `issuer` or `files` (ADR 0109). The key is made in memory and never written to disk or the environment. `LEAF_SOURCE=none` (default) holds no leaf, for a local run. Settings and wire: [the signing page](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-05.md#the-processs-own-leaf-and-the-signature-of-a-model-call).

- **Readiness.** `GET /readyz` is 503 until the first leaf and again after the last one ended. `/healthz` stays liveness. With no leaf source `/readyz` is 200.
- **`MODEL_AUTH=leaf`** (default with a leaf source) signs each model call in process. A body up to 4,096 bytes is one signed message; a larger one is a signed stream with a `Stream-Header`. The claims carry the method and path and last 60 s. No key or bearer is sent. With no valid leaf the call fails with a transient error and sends nothing. `key`, `device` and `injector` remain. `leaf` without a leaf source is exit 78.
- **The person's envelope** says who pays: each call carries `Prompt-User-Signature` and `Prompt-Binding` from the message's `prompt-statement/v1` entry ([calls](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-07.md#the-persons-signature)). In a project whose owner pays, the entry's `pledge` goes as `Project-Pledge`. `X-Run-Id` and these headers pass unchanged.
- Any `TURN_*` or `RUN_CERT_*` setting (env, `signing.turn.*`, `run_cert.*`) is exit 78, named. `tests/config_table.rs` proves it on every role.

Tests: `crates/adam-service/tests/leaf_signing.rs` and `tests/leaf_config.rs`.

Back to [adam-agent](../README.md).
