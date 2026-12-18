# Testing: the live probe offline and in CI

Part of [the live probe](live-probe.md).

Keys stay in the environment: never printed, never written, passed only to the agent. A full target costs four model
calls of a few hundred tokens: cents.

Offline: `docker compose up -d --wait mock-openai`, then
`PROBE_ANTHROPIC_URL=http://127.0.0.1:8081 PROBE_ANTHROPIC_KEY=mock PROBE_OPENAI_URL=http://127.0.0.1:8081/v1 PROBE_OPENAI_WIRE=chat,responses`
and `mock-probe` for every model variable. It is green with no key and no network.

`live-probe.yml` runs it weekly and by hand, on `main` only, from the secrets `ADAM_PROBE_ANTHROPIC_KEY` and
`ADAM_PROBE_OPENAI_KEY` and the variables `ADAM_PROBE_OPENAI_URL`, `ADAM_PROBE_OPENAI_MODEL` and
`ADAM_PROBE_OPENAI_VISION_MODEL`. A target without them is skipped, and the step summary says so. Agent page:
[commands](../../../.agents/docs/reference/commands.md#the-live-probe).
