# The stronger tests (feature `stronger`) (4)

The `sixteen_writers_*` conformance cases take the same knob (`Load::smoke(16)`: 16 writers, one round, unless the two variables are set). A race case starts `ADAM_TEST_RACE_WORKERS` writers (32) behind a barrier, on two handles of one store, for
`ADAM_TEST_RACE_ROUNDS` rounds (20); build each handle with fewer connections than workers. The cases, one per invariant:
