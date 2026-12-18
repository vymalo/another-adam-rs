# `Plan`

`Plan::new(pool, limit)` sets the pool and its ceiling (at most `ASKS`, 100, so the concurrency
case can fill it); `.share(ratio)` sets the most one conversation holds; `.tokens_per_minute(n)`
meters model calls. `Plan::budget()` is the `Budget` the cases count against: that pool at its
ceiling, that share, that rate, every other pool unlimited (the identity of `Budget::lower`).
`Plan::default()` is `Pool::ToolCalls` with four, half to one conversation, no token rate.

`Plan` is `#[non_exhaustive]`: a new field does not break a caller that reads one.

## The cases as functions

`never_over_the_limit(admission, plan)` and its siblings are public, so an implementation's own
test file can call one with a plan of its own (a phone's one run, a server's twenty) beside the
macro's defaults. `fill(admission, plan)` fills a pool and returns the permits, which is what a
case needs when it wants to hold them.
