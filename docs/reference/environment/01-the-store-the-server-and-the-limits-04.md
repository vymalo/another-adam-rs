# The store, the server and the limits (4)

| Variable | Meaning | Default |
|---|---|---|
| `ACTIVITY_LISTEN_ADDR` | **turns on the activity listener** (every role): `GET /internal/activity` alone, on this address, behind `ACTIVITY_BEARER_TOKENS`; every other path there is a 404, and the route is gone from `LISTEN_ADDR`. It must not take the port of `LISTEN_ADDR`; anything else is exit 78 (ADR 0083) | unset: the route stays on `LISTEN_ADDR` |
| `ACTIVITY_BEARER_TOKENS` | comma-separated tokens the activity listener accepts, and the only ones: an A2A token is refused there and these are refused on the A2A listener. Required with `ACTIVITY_LISTEN_ADDR` (none, or a token also in `A2A_BEARER_TOKENS`, is exit 78: fail closed), refused without it | unset |
| `WORKERS` | runs advanced concurrently | `4` |
