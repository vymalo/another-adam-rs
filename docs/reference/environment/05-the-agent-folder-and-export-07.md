# The agent folder and export (7)

| Variable | Meaning | Default |
|---|---|---|
| `MEMORY_PROMOTION_REVIEWER_BASE_URL` | the reviewer model's gateway, with its `/v1` prefix; required with `MEMORY_PROMOTION_REVIEWER_MODEL`, never the deployment's `MODEL_BASE_URL`. File key `memory.promotion.reviewer.base_url` | (none) |
| `MEMORY_PROMOTION_REVIEWER_API_KEY` | the reviewer model's bearer token; required with `MEMORY_PROMOTION_REVIEWER_MODEL` and may be set empty for a gateway without auth, never the deployment's `MODEL_API_KEY`. Scrubbed from run steps like any variable named `*_KEY`. File key `memory.promotion.reviewer.api_key`, a secret (a reference, never the value) | (none) |
| `MEMORY_PROMOTION_REVIEWER_WIRE` | the reviewer model's wire, `responses` or `chat`, as `MODEL_WIRE`. File key `memory.promotion.reviewer.wire` | `responses` |
