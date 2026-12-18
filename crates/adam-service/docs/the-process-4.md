# The process (4)

`notify` (Postgres only) is the `adam-notify-postgres` listener and publisher: live events and wake-up/cancel signals cross
processes over `LISTEN`/`NOTIFY`, so a worker takes a run another process started at once and a control plane
streams the progress of a run a worker steps. It is a latency optimisation: polling stays on and correctness
never depends on a notification. With a worker it stops after the worker, then flushes what is queued (best
effort, like any notification).
