# Facts about the API (2)

*Verified 2026-12-03* against the [background guide](https://developers.openai.com/api/docs/guides/background):
`background: true`; `background_options.completion_window` is `soonest` (the default), `2h` or `8h`; `2h` and
`8h` omit `stream`, only the default window streams; keep polling `GET /v1/responses/{id}` while the status is
`queued` or `in_progress`; `POST /v1/responses/{id}/cancel`; a stream resumes with the last event's
`sequence_number` as `starting_after`, as `GET /v1/responses/{id}?stream=true&starting_after=42`; "Background
mode temporarily stores response data even when you set `store` to `false` or use Zero Data Retention."; a
response created without streaming cannot be streamed later. *Unverified*: that `starting_after` returns the
events strictly after that number (the guide's wording is "resume"); that the discounted windows need the
Standard service tier (ADR 0098's reading; the client sends no `service_tier`); that `cancel` takes an empty
body (the guide's `curl` sends none); the exact status of a cancelled response and the `code`s of a failed
one; that a gateway passes `background` and these paths through.
