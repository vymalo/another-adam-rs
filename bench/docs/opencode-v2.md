# The bench: OpenCode V2

Part of the [bench guide](../README.md). The owner chose OpenCode V2 (`@opencode/cli` 2.x). The plan's facts were verified on 1.19.6 only. Each was checked again against **2.3.0** on 2026-11-17, with three sources. One is the pinned binary run against a local OpenAI-compatible stub (`opencode.test.mjs` repeats it with `BENCH_TEST_OPENCODE_BIN`). The others are the source at tag `v2.3.0` and its `CHANGELOG.md`.

* [Command and configuration facts](opencode-v2-command-and-config.md)
* [Output, export, tools and background jobs](opencode-v2-output-and-tools.md)
* [Background subagents](opencode-v2-subagents.md), [fairness](opencode-v2-fairness.md)

What was not run is listed in [what is unverified](tests-and-what-is-unverified.md). Where 2.3.0 differs from 1.19.x, the tables say so; nothing about 1.19.x is carried over.
