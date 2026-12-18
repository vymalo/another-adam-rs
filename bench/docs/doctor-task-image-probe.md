# The bench: the probe of each task image

Part of [doctor and the dry run](doctor-and-the-dry-run.md).

**The coder.** For each selected task image, doctor runs the coder's binary with no configuration as uid 10001 in that image. Exit 78 means it starts (it refuses an empty configuration). A loader error or another architecture means the image cannot run it, and the image is refused for both arms.

**The pin is not the static build yet.** `bench/pins.json` still names the build before the static one (ADR 0053 decision 11). In a Debian bookworm task image that build fails on glibc (`GLIBC_2.38`, `GLIBC_2.39` not found). Such images are refused until slice 6b moves the pin. The static (musl) build starts in bookworm (probed by hand: exit 78).

**OpenCode.** A second row, `opencode in task image <id>`, starts the pinned binary there (`--version`, uid 10001, no network) as a run does. An image without glibc (Alpine) gets the harness's runtime mounted, and the row says so. A binary that still does not start is a **failure**: its runs would be `Failed_infra`, found before a paid run. Without the verified binary (`$BENCH_HOME/opencode/<version>`) or the coder image the row is a warning, "not probed".
