# adam-hook-exec: tests

`tests/exec.rs` runs the protocol's test program (`tests/program/main.rs`). It covers rewrites at each point, and deny, ask and stop with reasons. It covers garbage (`Invalid`), a dead program (`Transient`) and a bad start. It also covers the child's environment and a rewrite over a scrubbed span. Deadlines, restart after backoff, an observer that tries to decide and a refused configuration are covered too.

`tests/replay.rs` is the end-to-end proof: a worker dies inside a tool call and a second replays the journal. The program's log shows the recorded step asked once and the unrecorded one twice.

Two traps:

- The log holds every line the program reads. Count only `event` lines, not the hello or shutdown.
- Every line the adapter writes ends with `\n`. Without it the program waits for the rest of a whole line and every call misses its deadline.
