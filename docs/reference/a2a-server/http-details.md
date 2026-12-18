# HTTP+JSON details

- **Errors** are the A2A error's HTTP status with a `google.rpc.Status` body ending in an `ErrorInfo`. Statuses:
  `TASK_NOT_FOUND` 404; `TASK_NOT_CANCELABLE`, `UNSUPPORTED_OPERATION`, `PUSH_NOTIFICATION_NOT_SUPPORTED`,
  `INVALID_PARAMS` 400; a backend failure 500. No token is `401` `UNAUTHENTICATED`.
- Requests are `application/json` or `application/a2a+json`; answers `application/json`. Paths of earlier drafts
  (`/message/send`, `/agent-card/extended`, …) are `404`. `GET /tasks/{id}:subscribe` still answers: the official client uses it.
- **Swagger UI** (`/docs`) covers both bindings: **Authorize**, paste a token, **Try it out**. It cannot show a stream; a
  streaming operation's description gives the `curl`.
