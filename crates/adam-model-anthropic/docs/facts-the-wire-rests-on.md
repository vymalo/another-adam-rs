# Facts the wire rests on

*Verified 2026-11-29* from platform.claude.com (pages in parentheses): the `x-api-key` and
`anthropic-version` headers, `2023-06-01` still accepted and `2026-10-21` the newest, which removes
`temperature` and `top_p` (versioning); the event names, the delta types and the shape of a stream
with thinking and a tool (streaming); `thinking` blocks must go back complete and unmodified with
their signature, `redacted_thinking` with `data`, `thinking.type` `adaptive`/`enabled`/`disabled`
and `display` `summarized`/`omitted` (thinking); `output_config.effort` `low`..`max` (effort); the
cache order, `cache_control` with `ttl: "1h"`, four breakpoints, the usage fields, what a changed
`tool_choice` invalidates (prompt caching, tool use with prompt caching); `defer_loading`, the tool
search tool types, that every tool is still sent and that a deferred tool cannot carry
`cache_control` (tool search); `tool_result` with `is_error`, image content, results first in one
user message (handle tool calls); the stop reasons (handling stop reasons); the error types and
statuses and the `error` event (errors, streaming).
