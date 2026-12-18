# When it fails

| What happened | What adam does |
|---|---|
| No reply before the deadline | the call is refused transiently: the transition is retried, then the run fails |
| Three deadlines in a row | the program is killed and restarted with a backoff of 1 s, doubling to 30 s |
| A line that is not JSON, an unreadable reply | the program is killed at once and restarted with the same backoff; the call is refused |
| The program exits | its deciding points are transient until it is back; then it is restarted |
| A verdict the point does not allow | the call is refused (`Invalid`); a person's reason says which |

While a program is down, every deciding point is `Transient`: a policy that cannot decide stops calls, it never lets them
through.
