# Environment variables: the model gateway

One part of the [environment variables](../environment.md) reference.

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_BASE_URL`, `MODEL_API_KEY` | OpenAI-compatible gateway (with `/v1`) and key | required by `all`, `worker` (key may be empty; not with `MODEL_AUTH=device`, `injector` or `leaf`) |
| `MODEL_WIRE` | the protocol the model gateway is spoken to in (ADR 0097): `responses` (`POST {base}/responses`), `chat` (`POST {base}/chat/completions`) or `anthropic` (the Anthropic Messages API, `POST {base}/messages`: `MODEL_BASE_URL` carries the gateway's prefix, such as `https://gw.example.com/anthropic/v1`). Details follow the table. | `responses` |
| `MODEL_AUTH` | `key` (send `MODEL_API_KEY`), `leaf` ([ADR 0109](04-a2a-features-signing-traces-and-notifications-05.md#the-processs-own-leaf-and-the-signature-of-a-model-call): the process signs each call's body with the leaf it holds in memory, from `LEAF_SOURCE`, and sends no key; a non-empty `MODEL_API_KEY` beside it is exit 78, and so is `leaf` with no `LEAF_SOURCE`) or `device`: sign in to an OAuth 2.0 issuer with the device grant and renew the token (ADR 0058, [`adam-model-oauth`](../../../crates/adam-model-oauth/README.md)). Details follow the table. | `leaf` with a leaf source, else `key` |
