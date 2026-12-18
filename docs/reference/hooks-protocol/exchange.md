# The exchange

![hello, event and reply, shutdown](exchange.svg)

1. adam starts the program, clears its environment, and writes `hello`.
2. The program answers `hello` within **5 seconds**, naming `adam-hooks/1`. No answer, or another protocol: adam refuses to
   start (a binary exits with 78).
3. For each hook call adam writes one `event` and waits for its `reply`: **2 seconds** by default, at most 30. Replies may
   come in any order; each names the `id` it answers.
4. At the end adam writes `shutdown`. A program that does not exit is killed.

One JSON object per line, at most **256 KiB** each way. An unknown member is ignored, so a program may add its own. A line
that is not JSON is a broken program ([when it fails](failure.md)).

**The host's own deadline is separate.** `adam-hook-exec` gives a call 2 s. But the `HookSet` it is installed in has its
own deadline (1 s by default), measured after the hook returns. A host that wants the protocol's 2 s builds the set with
`HookSet::with_limits` and a deadline at least as long.
