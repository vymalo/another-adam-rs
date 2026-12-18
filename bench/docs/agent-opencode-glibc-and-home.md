# The bench: OpenCode on musl images, and its home

Part of [the agents](the-agents.md).

## A glibc binary on a musl image

The binary needs glibc (`/lib64/ld-linux-x86-64.so.2`, libstdc++, libgcc_s, the resolver modules). A **musl** task image (Alpine: the SWE-bench Pro teleport images) cannot start it: `/opt/bench/opencode: not found`, exit 127.

* In prepare the driver asks each image once whether the loader exists (`lacksLoader`, `lib/glibc.mjs`). If not, the run and export containers get the glibc runtime of the pinned coder image. `Stack.ensureGlibc` copies the loader and nine libraries once into `$BENCH_HOME/stack/glibc`. They are mounted **read-only where glibc looks** (`glibcMounts`).
* Nothing else changes: no environment variable, no hand-invoked loader (it breaks OpenCode's private server, started from its own `execPath`).

*Verified 2026-11-20* in the teleport image: the scripted task ran to the end.

When a start fails (exit 125 to 127, no events), the shell's message goes to the pipe behind `stderr.txt`. The driver keeps it as `runs/<run>-a<n>/opencode/stderr.txt` and in `prepare-stderr.txt`.

## An isolated home

`HOME` and the three XDG directories (`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`) are the run's own, under its output directory, for the run and the export. The image's global skill directories (`/.claude`, `/.opencode`) are hidden under an empty read-only mount; only skills inside the clone are read.

*Verified 2026-11-18*: with `HOME=/` every model call carried about 2.85k more tokens (the image's global skills).
