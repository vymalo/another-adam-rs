# API at a glance (2)

| Item | What |
|---|---|
| `ScheduleSpec::from_schedule(&Schedule)` | a schedule, with its `timezone` looked up in the time-zone database jiff bundles, never the host's (`tzdb-bundle-always`). `ScheduleError` (`agent`, `name`, `why`) for what the loader would have refused: none or more than one of `cron`, `at` and `after`, a value that does not parse, an unknown zone |
| `agent()`, `name()`, `when()`, `timezone()`, `prompt()`, `is_one_shot()` | what the file says; `When`, `Cron` and `At` are `adam-agent-fs`'s, re-exported |
| `hash()` | `sha256:<hex>` over agent, name, `cron`, `at`, `after`, `timezone` and prompt: any change to the file is a new spec, and a new scheduler (decision 5). The path is not in it |
| `due_after(after, anchor)` | the first due time strictly after `after`, or `None`. `anchor` is what an `after` counts from (the scheduler's anchor, decision 4); the other forms ignore it. A `cron` is searched up to eight years ahead (`0 0 29 2 *` across 2100) |
