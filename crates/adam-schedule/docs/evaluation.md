# Schedules: evaluation

| Item | What |
|---|---|
| `ScheduleSpec::from_schedule(&Schedule)` | looks up `timezone` in the database jiff bundles, never the host's. `ScheduleError` (`agent`, `name`, `why`): none or several of `cron`, `at`, `after`; an unparsable value; an unknown zone |
| `agent()`, `name()`, `when()`, `timezone()`, `prompt()`, `is_one_shot()` | what the file says. `When`, `Cron`, `At` come from `adam-agent-fs` |
| `hash()` | `sha256:<hex>` over agent, name, `cron`, `at`, `after`, `timezone`, prompt. Any change is a new spec and a new scheduler (decision 5). The path is not in it |
| `due_after(after, anchor)` | the first due time strictly after `after`, or `None`. `anchor` is what an `after` counts from. A `cron` is searched eight years ahead (`0 0 29 2 *` across 2100) |
| `latest_due(since, now, anchor)` | `Option<Due { at, missed }>`: the latest due time in `(since, now]`, and how many before it do not fire (decision 3). `missed` stops at `MISSED_MAX` (10,000), meaning at least that many, and the latest is then found searching back from `now`. A walk stops if a due time fails to advance |
