# Cost and latency by mechanism

Part of the [bench guide](../README.md). ADR 0098.

The report has one row per mechanism. A row holds runs, calls and tokens in and out. It has the meter's cost at the base prices and the cost at the mechanism's price. It has latency p50 and p95 per call, and the calls served more immediately than asked.

The meter writes `urgency`, `mechanism` and, on a downgrade, a `note` (`asked`, `served`, `mechanism`, `cause`, adam's shape) on each call's pending record. The source is the configuration checked against the wire. A call that streamed is `stream` whatever was configured (cause `observed`). adam's own note is not read, because `usage/v1` does not carry it. An older ledger shows `not recorded`, with an unknown cost.
