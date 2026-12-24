# What `leaf.enabled` renders

Into `adam.yaml`, on every role: `LEAF_SOURCE`, `LEAF_ISSUER_URL`, `LEAF_ISSUER_AUDIENCE`, `LEAF_TOKEN_PATH` (`/var/run/secrets/another/issuer/token`). A projected volume `leaf-token` (`serviceAccountToken`, `expirationSeconds: 600`) is mounted read-only in the coder container alone; `automountServiceAccountToken` stays `false`.

The key is made in the coder's memory: no key, chain or key variable is rendered. `config.extraEnv` may not set a `LEAF_*` variable. `/readyz` is 503 until the first leaf and again after the last one ended. Liveness and startup stay on `/healthz`.

The issuer allows a leaf by ServiceAccount. Each pod that holds one runs as its own: `<release>` (with run pods, the one they already make) and, with `split`, `<release>-front`. Name those in the issuer's allow-list.

`MODEL_AUTH` is `leaf` unless `config.modelAuth` says otherwise (`key`, `device`, `injector`). `MODEL_API_KEY` must be empty: set the AWS property to an empty string. `config.modelAuth=leaf` without `leaf.enabled` is refused. `cargo xtask chart render-check` asserts all this.

Back to [the leaf](leaf.md).
