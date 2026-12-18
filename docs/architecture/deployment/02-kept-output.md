# Kept output

The **kept output** of a long command or MCP result is a file of the run: `<root>/outputs/<run>/<id>.txt`. The coder's own process writes it, never a pod, after scrubbing the process's secrets. `read_output` reads it back. The janitor removes it with the run. Nothing of it is in the journal.

![An output that fits 16 KiB is shown whole. A longer one is kept in a file and paged. Past 4 MiB it is cut. Past the run's 64 MiB, or behind a link, only head and tail are shown.](img/kept-output.svg)

* A command's capture is the first 4 MiB and 64 KiB, and the tail. A cut capture's end is cut back at a place no secret straddles.
* The result carries head, tail and an output id. The journal holds the same bytes on a replay.
* `read_output(id, offset)` is a journaled step that returns a page and whether more follows.
* An agent that is only a folder has no volume. It keeps a long MCP result in the run's state, up to 4 MiB.
