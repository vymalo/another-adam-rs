# adam-model-responses: background as jobs

Slice D3. With a window, the client is a `ModelJobs` (`jobs()` is `Some` only then). `submit` is the create plus header `Idempotency-Key: <run>/model:<turn>`. `poll` is one `GET` (`cancelled` is `Cancelled`, `failed` the classed error, `404` `NotFound`). `cancel` is `POST .../cancel`. There is no lookup by key, so a lost submit answer may leave one duplicate. That `POST /responses` honours `Idempotency-Key` is *unverified*. The run's side: [`adam-llm-agent`](../../adam-llm-agent/README.md).
