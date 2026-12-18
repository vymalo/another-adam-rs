# Tests (3)

The program's log holds every line it reads, so a request count counts its `event` lines, never the
hello or the shutdown. Every line the adapter writes ends with `\n`, the hello and the queued
requests alike: without it the program waits for the rest of a line that is already whole, and every
call misses its deadline.
