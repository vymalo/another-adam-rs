# What goes on the wire (4)

| `reasoning_effort` | `output_config.effort` (`minimal` is `low`); `none` is `thinking: {"type":"disabled"}`; with a profile whose `reasoningWire` is `thinking_budget`, `thinking: {"type":"enabled","budget_tokens":n}` (refused when `n` is not below `max_tokens`). A level replaces the extra body's `thinking`, except under `thinking_budget`: the wire overwrites only `thinking.type` and `thinking.budget_tokens` and keeps the object's other members (a gateway's `clear_thinking`); a `thinking` that is not an object is replaced |
| `prompt_cache_key` | not sent: the API has none |

**Cache order and breakpoints.** The cache prefix is tools, then system, then messages. With the
cache on, one `cache_control` is on the last tool the run started with (never a deferred tool: it
cannot carry one), one on the system block, and one on the last block of the history that is not a
thinking block (three of the four the API allows). A tool the history records as added is not "the
tool the run started with", so the breakpoint stays where it was.
