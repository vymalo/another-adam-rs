# Cache and cost by wire

Part of the [bench guide](../README.md). ADR 0097 W7.

The meter serves `POST /r/<token>/v1/chat/completions`, `/responses` and `/messages`. A run has one wire; a request to another wire's path is a `404`. It reads each wire's own usage fields, the ones adam's wire crates read (*verified 2026-12-03*, `crates/adam-model-openai`, `-responses`, `-anthropic`):

| Wire | Cache fields |
|---|---|
| Chat | `prompt_tokens_details.cached_tokens` |
| Responses | `input_tokens_details.cached_tokens`, `cache_write_tokens` (streamed, in `response.completed`) |
| Messages | `cache_read_input_tokens`, `cache_creation_input_tokens`; input is the three added (streamed: `message_start` and `message_delta` merged) |

A number a wire does not report is `null` in the ledger and `unknown` in the report, never 0. Each call's pending record carries `wire`; an older ledger shows `not recorded`.

The report has one row per wire. A row holds runs, calls, input and cached input. It has the hit rate, which is cached over input for calls that reported it. It has cache write, output, and cost at the wire's prices, latency p50 and p95.

To decide the opt-in text-delta path, run the bench once per wire on the same tasks and read the rows side by side. A path earns its place where its hit rate holds, its cost does not rise and its pass rate does not fall. A row with an `unknown` hit rate decides nothing. Pass rates are in the section above, per agent and arm.
