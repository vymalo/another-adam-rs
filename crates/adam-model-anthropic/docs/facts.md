# adam-model-anthropic: facts the wire rests on

## Verified 2026-11-29 (platform.claude.com)

Headers and versions (`2026-10-21` is newest and drops `temperature` and `top_p`). Stream events. Thinking blocks returned unmodified with their signature. `output_config.effort`, cache order and breakpoints, `defer_loading`, `tool_result`, stop reasons and error types.

## Verified 2026-12-03 (batch pages)

`stream`, `speed`, `fallbacks` and `max_tokens: 0` are unsupported in a batch. Results come in any order, matched by `custom_id`. Expiry after 24 hours. Data kept 29 days. 50% off, stacking with caching.

## Unverified

- what cancelling an ended batch answers (the client accepts a refusal if the batch then reads `ended` or `canceling`);
- that `results_url` is always `.../results` (the client builds it and never follows the given one);
- that a gateway passes the batch endpoints, or forwards `thinking`, `output_config`, `cache_control` and `defer_loading` unchanged;
- the wording of a context overflow (matched: `prompt is too long`);
- that a deferred-tool call rendered without raw blocks is accepted;
- the cache effect on the live API (slice W7 measures it).
