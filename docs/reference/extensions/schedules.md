# The schedules entry

A message that activates `schedules/v1` carries `metadata[URI] = {"op": "create" | "list" | "pause" | "resume" | "delete", ...}`
and starts no run. The answer is a `completed` task with a `schedules` artifact. `create` takes one of `cron`, `at`,
`after`, plus optional `timezone` and `prompt`; `delete`, `pause` and `resume` take `id`. Details:
[pause and resume](../schedules-v1.md).

- A schedule is its authenticated caller's alone; the anonymous caller may make none.
- With `PERSON_MODE` on, a call is verified as a message is. Each firing is that caller's task in `schedule/<id>@<due>`.
- Refused with `invalid params`: a bad timetable, zone, prompt or interval, a past `at`, another caller's id.
- Refused with `unsupported operation`: the cap is reached, or the setting is off (any call).
