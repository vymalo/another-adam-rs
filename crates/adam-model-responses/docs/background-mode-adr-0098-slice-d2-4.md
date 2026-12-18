# Background mode (ADR 0098, slice D2) (4)

`failed` is classed by its error `code` as in a stream; `cancelled` is `Transient`; `incomplete` is a
finish reason. The id the provider gives is checked (`[A-Za-z0-9_-]`) before it goes in a path. `background`
and `background_options` join the members an extra body may not set. Every call (create, poll, resume,
cancel) goes through `HttpEndpoint::request`, so the credentials apply to each (the person's pair, when the run has one).

For a caller that stays, the wait is **in process**: a crash loses the poll, and a drop cancels the job.

### As jobs (slice D3)
