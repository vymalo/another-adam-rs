# Testing: the live probe

Part of [testing](../testing.md).

`cargo xtask dev live-probe` checks that each model wire still works end to end against a real model. For each target it starts
`adam-agent` on `dev/agents/probe/agent` and asks it over A2A for three turns:

| Turn | Passes when |
|---|---|
| text | the task completes with a non-empty answer |
| tool | the model calls `plan_work`, adam runs it, the model answers (two model calls) |
| image | a small PNG goes in and the task completes (only for a target that can see) |

Every turn must carry adam's `usage/v1` report with non-zero tokens. The probe checks the format, not the model. An
Anthropic-format proxy is a target too.

| Variable | Meaning | Default |
|---|---|---|
| `PROBE_ANTHROPIC_KEY` | the key; unset skips the target | none |
| `PROBE_ANTHROPIC_URL`, `PROBE_ANTHROPIC_MODEL` | endpoint and model | `https://api.anthropic.com`, `claude-haiku-5-5` |
| `PROBE_OPENAI_URL`, `PROBE_OPENAI_MODEL` | an OpenAI-compatible server with its `/v1`; either unset skips | none |
| `PROBE_OPENAI_KEY` | its `--api-key`, if any | none |
| `PROBE_OPENAI_VISION_MODEL` | model for the image turn; unset skips it | none |
| `PROBE_OPENAI_WIRE` | `chat`, `responses` or both, comma-separated; each is a run | `chat` |

Unverified (2026-12-03): the default Anthropic model id. Also unverified: that llama.cpp serves tool calls, images and `/v1/responses` as the probe sends them (so `chat` is the default wire).

More: [keys, offline and CI](live-probe-offline-and-ci.md).
