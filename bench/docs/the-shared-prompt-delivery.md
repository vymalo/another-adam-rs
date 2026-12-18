# The bench: how the shared prompt reaches OpenCode

Part of [the substitutions](the-shared-prompt-substitutions.md). The text is written byte for byte to `shared-prompt.md` in the run's read-only input directory, and the run's configuration names that file in `instructions`.

The hash of the mapped text is the ledger fingerprint's `prompt` field. Changing the text, the mapping, or the pin to a revision with other sections voids a ledger.

* *Verified 2026-11-17* in the source at `v2.3.0` (`packages/core/src/v1/config/agent.ts`): the configuration has an `instructions` array of paths and URLs, sent as "Instructions from: <path>" text. **Unverified:** that the pinned binary does the same when it runs. `bench/test/opencode.test.mjs` runs it with `BENCH_TEST_OPENCODE_BIN`; run it before the first real run. If `instructions` is ignored, the fallback is the agent's `prompt`, which replaces OpenCode's own prompt: say so before choosing it.
* CI checks out all history (`fetch-depth: 0`) so the pinned revision is there. The tests that read adam's file skip without it, and fail under `CI`.
