# Where it sits

The **server-side adapter for the A2A protocol**, independent of the agent
runtime. It defines its own port, `TaskBackend`; the durable implementation is
[`adam-a2a-runtime`](../../adam-a2a-runtime/README.md), and
[`adam-coder`](../../../crates/adam-coder/README.md) mounts the result. This crate holds no
task state. JSON-RPC and HTTP+JSON parsing, ProtoJSON and SSE framing are the official SDK's
(`a2a-lf`, `a2a-server-lf`); this crate implements the SDK's `RequestHandler`
on top of `TaskBackend` instead of using its `DefaultRequestHandler`, whose
resubscribe only works inside one process, and mounts it behind both bindings.

## The procedures on `/rpc` (ADR 0108)
