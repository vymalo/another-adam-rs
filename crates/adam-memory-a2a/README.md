# adam-memory-a2a

The delegating promotion pass of adam-rs: `A2aPass` is a [`PromotionPass`](../adam-memory/README.md) whose judge is
another agent that speaks A2A (ADR 0096,
slice P3). It lives here, not in `adam-memory`, so the memory port names no A2A type and no HTTP client.

## Parts

- [What a pass does](docs/what-a-pass-does.md)
- [Fail closed](docs/fail-closed.md)
- [The delegate may suggest the lesson's text](docs/the-delegate-may-suggest-the-lessons-tex.md)
- [The token, Use](docs/the-token.md)
- [The sample delegate and one pass (slice P4)](docs/the-sample-delegate-and-one-pass-slice-p.md)
- [Numbers on the wire, Tests](docs/numbers-on-the-wire.md), [more](docs/numbers-on-the-wire-2.md)
