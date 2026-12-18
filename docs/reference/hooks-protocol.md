# The `adam-hooks/1` protocol

A **hook program** is a process that decides what an adam agent may do. You choose the language: a policy in Python, a check in Go, a shell script.
It speaks one JSON object per line on stdin and stdout. It runs behind the same `Plugin` trait a compiled hook uses (ADR 0050, slice P1). This page is the contract; the Rust side is the `adam-hook-exec` crate.

A program never sees a run's context, a secret, or the environment of the process that started it. A program that cannot
answer in time never lets an action through: adam refuses the call.

- [The exchange](hooks-protocol/exchange.md)
- [The messages](hooks-protocol/messages.md)
- [The points](hooks-protocol/points.md)
- [What a program sees](hooks-protocol/sandbox.md)
- [When it fails](hooks-protocol/failure.md)
- [A first program, and how it is started](hooks-protocol/first-program.md)

For agents (invariants, tests, what is not built): [hook programs](../../.agents/docs/reference/hooks-protocol.md).
