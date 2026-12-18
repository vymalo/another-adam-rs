# What the cases prove

| Case | What it proves |
|---|---|
| `never_over_the_limit` | 100 asks at once against a plan's ceiling: exactly the ceiling is admitted, never one more, and the report says so |
| `a_dropped_holder_frees_its_share` | dropping a permit gives the share back at once |
| `a_cancelled_holder_frees_its_share` | a task aborted while it holds a permit gives the share back |
| `a_conversation_keeps_its_share` | one conversation never holds more than `Plan::share` of the pool while another holds its own |
| `a_snapshot_adds_up` | what `snapshot` says is held is what the permits hold, and a waiting ask is counted while it waits |
| `a_refusal_names_a_retry_after` | a full pool refuses with `Refused::Busy { retry_after: Some(..) }`, class `RateLimited`, so the caller parks the run and asks again |
| `the_token_bucket_meters_what_it_cannot_refill` | a metered bucket admits one minute's tokens and then refuses with `Refused::TokensPerMinute`, naming when to come back; a plan that meters no tokens skips it (and the test asserts that the case ran exactly when the plan metered one) |
