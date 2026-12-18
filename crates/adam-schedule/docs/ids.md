# Schedules: ids and conversations

The name is escaped (`%`, `/`, `@` as `%25`, `%2F`, `%40`; `team/weekly` is `team%2Fweekly`), so no name can pass for
another schedule's firing (`x@<due>`) or a session (`s/<id>`).

| Item | Value |
|---|---|
| `schedule_conversation_id(agent, name)` | `adam.schedule:<agent>/<name>`: the scheduler run's conversation, one open per schedule (decision 1) |
| `fired_conversation_id(agent, name, due)` | `adam.schedule:<agent>/<name>@<due>`, due in UTC RFC 3339 as jiff writes it |
| `fired_run_id(agent, name, due)` | a UUID v8 of SHA-256 over the tag `adam-schedule/fired-run/v1` and the length-prefixed agent, name, due. The same on every replica and for every scheduler of the schedule (decision 2) |
| `trigger_of(conversation)` | `Option<Trigger { agent, name, due }>`, name unescaped. `None` for a scheduler's conversation, another spelling, or any other conversation |

A test pins `fired_run_id`: changing it would fire every due time again after an upgrade.
