# Optional a2a features, signing, traces and notifications (2)

| Variable | Meaning | Default |
|---|---|---|
| `A2A_CARD_SIGNING_JKU` | the `jku` in the signature's header (where clients fetch the key set; the server serves it at `/.well-known/jwks.json`); needs the key file | unset |
| `A2A_CATALOG` | the public API catalogue at `/.well-known/api-catalog` (RFC 9727), as a JSON object (`a2a.catalog` in the file) holding `base_url`, `apis`, `catalogs` and `max_age_secs`; without it the A2A endpoint is listed at the origin of `PUBLIC_URL` | unset |
| `A2A_BINDINGS` | the A2A bindings this agent serves, a comma-separated list of `signed` (its own API: CrateStack procedures on `/rpc`, on the compact signed wire, checked against the identity provider's records, so it needs `VERIFY_REDIS_URL` and `VERIFY_IDP_KEY`) and `standard` (the standard A2A bindings for callers that are not ours: JSON-RPC at `POST /` and HTTP+JSON, behind `A2A_BEARER_TOKENS`). Either, both or none, each independent of the other; the card lists exactly the interfaces served. The aliases of earlier drafts are served in no case. Replaces `A2A_STANDARD` (ADR 0108, amended 2026-12-06), which is refused | empty: none |
| `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, both public (the calls still need a token); they document the standard bindings, so `true` needs `A2A_BINDINGS=standard` (exit 78 without) | `false` |
