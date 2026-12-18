# Tests

Offline: `cargo nextest run -p adam-egress`.

| Where | Covers |
|---|---|
| modules | address table and edges, IPv4-mapped IPv6 (`ip.rs`); allow-list (`allow.rs`); head parsing (`head.rs`); each variable and bad value (`config.rs`); status and class of each refusal (`refusal.rs`) |
| `tests/proxy.rs` | a loopback listener with an injected `Resolver` and `AddressFilter::only` (127.0.0.1 is public there only): tunnel with pipelined bytes, each refusal, a rebinding name, connection cap, idle limit, shutdown, and a log with `Proxy-Authorization` and a query |
| `tests/binary.rs` | the process: exit 78 per bad value, 71 for a taken port, the real resolver, the probe, a refusal, SIGTERM |

The subscriber is `adam_otel::init`, tested once for every binary in [`adam-otel`](../../../crates/adam-otel/README.md). The image smoke test runs the binary with no allow-list (`docker/coder/Dockerfile`). The proxy in a cluster, with the policies that make it the only way out, is the chart's.

Back to [adam-egress](../README.md).
