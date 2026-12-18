# Background mode (ADR 0098, slice D2) (5)

With `.with_background_window(..)` the client also implements `adam_model::ModelJobs` (`ModelClient::jobs()` is `Some`
only then), so a run can park on the response instead: `submit` is the create (`background: true`, **plus the header
`Idempotency-Key: <run>/model:<turn>`**) and returns the response id; `poll` is one `GET /responses/{id}` (`queued` and
`in_progress` are pending, `cancelled` is `Cancelled`, `failed` is the classed error, a `404` is `NotFound`); `cancel` is
`POST /responses/{id}/cancel`. No waiting loop, and a dropped future cancels nothing. `serves` does **not** claim a lookup
by key (`find` finds nothing), so a submit whose answer was lost may make one duplicate response; the run logs it. That
`POST /responses` honours `Idempotency-Key` is *unverified* (2026-12-03). The run's side is in
[`adam-llm-agent`](../../adam-llm-agent/README.md).
