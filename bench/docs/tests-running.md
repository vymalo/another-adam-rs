# The bench: running the tests

Part of [tests and what is unverified](tests-and-what-is-unverified.md).

```sh
node --test "bench/test/*.test.mjs"     # about 650 tests, seconds, nothing beyond 127.0.0.1 (fixture git repositories are made in a temp directory)
```

* The real OpenCode needs the pinned binary: `BENCH_TEST_OPENCODE_BIN=/path/to/opencode node --test bench/test/opencode.test.mjs` runs the driver's command and configuration against the scripted model, with no container. It is skipped otherwise.
* Tests that need Docker skip unless `BENCH_TEST_DOCKER=1`, and fail under `BENCH_TEST_REQUIRE_DOCKER=1`. They are the dry run (`cargo xtask bench dry-run`) and `bench/test/docker.test.mjs`. The second grades a self-made task: the oracle 1, the empty patch 0. It needs `BENCH_TEST_WORKSPACE_IMAGE`, a digest-named base image.
* CI is `.github/workflows/bench.yml`, on changes under `bench/`.
