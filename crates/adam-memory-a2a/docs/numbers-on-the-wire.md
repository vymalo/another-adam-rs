# Numbers on the wire

`dev/promotion-e2e.sh` builds both, runs them and asserts the outcome (a card that declares the extension, one lesson with
the delegate's text, one rejection, a watermark that advanced, and a wrong token that fails and writes nothing). It is not
in CI. `PROMOTION_EXTENSION` is now declared in `adam-a2a` (`wire::PROMOTION_EXTENSION` re-exports it, so no path changed);
this crate depends on `adam-a2a` without its server feature.

## Numbers on the wire

A task's or a message's data crosses A2A as a protobuf `Struct`, whose only number is a double, so a count the pass sends
as `6` can reach a delegate as `6.0`. The counts and thresholds of `wire` (`successes`, `runs`, `min_runs`,
`window_seconds`, ...) read a whole double as that number. A fraction, a negative number, a value that is not finite
or one past 2^53 is refused, never rounded.

## Tests
