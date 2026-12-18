# Tests (2)

`tests/exec.rs` runs the protocol's test program (`tests/program/main.rs`, the bin
`adam-hook-exec-test-program`): a rewrite of a call, of a message, of an answer, of a compaction's
context and of a model call; a deny, an ask and a stop with their reason; garbage refused as
`Invalid`; a dead program `Transient` and refused by the set; a dead program or another protocol
failing the start; the child's environment (only `SAFE_VARS` and the configured ones); a rewrite over
a scrubbed span refused; a missed deadline; three deadlines killing the program; a program that dies
restarted after its backoff; an observer that decides refused; and a configuration refused.

`tests/replay.rs` is the slice's end-to-end proof: a worker dies inside a tool call, a second worker
replays the journal, and the program's own log shows the recorded step asked once and the
unrecorded one twice. A run whose program dies at its first request fails once the step's retries
are spent, and the call never runs: every attempt asks the model again, so the mock gives each one
the same call.
