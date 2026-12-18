# adam-memory-a2a: the delegate

## Suggested text

An `approve` may carry `remedy` and `rationale`, and echo `root_cause` and `audience`. Before any write, `adam_memory::prepare` checks the suggestion with the `LessonSettings` of the deployment's `Memory`: scrubber, redaction marker, address check, size bounds. It must keep the candidate's root cause and audience.

A suggestion that fails is **that verdict's** rejection, with reason `suggestion_refused`. The other verdicts stand, and the candidate is judged again next pass. The lesson's `provenance.review` is `delegate`, or `delegate:<pass id>` when the text is the delegate's.

## The token

`Delegate::new(url, SecretString)` is the only way in: no pass without a URL and token. The token is exposed once, to the `Authorization: Bearer` interceptor. It is in no `Debug`, error or log line (a test reads the logs). No redirect is followed. Only interfaces of the card on the configured origin are called, so the token goes only where it was configured.

## Numbers on the wire

A task's data crosses A2A as a protobuf `Struct`, whose only number is a double. A count sent as `6` may arrive as `6.0`. The counts and thresholds in `wire` (`successes`, `runs`, `min_runs`, `window_seconds`, ...) read a whole double as that number. A fraction, a negative, a non-finite value or one past 2^53 is refused, never rounded.
