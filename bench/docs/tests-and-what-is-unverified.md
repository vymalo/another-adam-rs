# The bench: tests and what is unverified

Part of the [bench guide](../README.md).

## Tests

```sh
node --test "bench/test/*.test.mjs"     # about 650 tests, seconds, nothing beyond 127.0.0.1 (fixture git repositories are made in a temp directory)
```

A test of the real OpenCode needs the pinned binary: `BENCH_TEST_OPENCODE_BIN=/path/to/opencode node --test bench/test/opencode.test.mjs`
runs the command and the configuration of the driver against the scripted model, with no container (skipped otherwise).

Tests that need Docker skip unless `BENCH_TEST_DOCKER=1` and fail under `BENCH_TEST_REQUIRE_DOCKER=1`: the dry run
(`bench/dry-run.sh`) and `bench/test/docker.test.mjs` (a self-made task: the oracle grades 1, the empty patch 0; it needs
`BENCH_TEST_WORKSPACE_IMAGE`, a digest-named base image). CI is `.github/workflows/bench.yml`, on changes under `bench/`.

## Unverified

* **What the dry run did not cover:** a model key and a real endpoint (the scripted model is the only server the tests
  have seen), a bookworm task image in a run (the probe's rule is tested on fakes and the static coder was probed in
  Debian 12 bookworm by hand — exit 78; the pinned, pre-static coder was probed there too and fails on
  `GLIBC_2.38`/`GLIBC_2.39` not found, which is what `bench doctor` reports until the pin moves; the dry run's images are
  built from the workspace base), two slots at once with real task
  images, and `bench doctor --start` (the probe and the stack's `up` ran, not that command). The probe, the stack, the
  coder in the trixie self image, both arms with the pinned OpenCode binary, the grading, the budget and the kill/resume
  did run.
* **Pilot and run against a real stack.** `pilot`, `run` and `regrade` are tested on the fake container interface, the scripted
  model, a real meter and a real ledger (`bench/test/schedule.test.mjs`, `runcli.test.mjs`); `lib/run-cli.mjs` `realHarness` (the
  stack, the meter, the pulls of task images, the two drivers together) has run in the dry run, and nothing has run two slots at
  once on a real host runtime with real task images.
* Behaviour against a real endpoint: whether it honours `stream_options.include_usage`, reports cached and
  reasoning tokens as the OpenAI reference describes, or accepts `max_tokens` (the meter sets it when the agent sends
  no limit). The scripted model is the only server the tests have seen.
* That the meter's worst case is above every real call. If an endpoint reports more than the worst case, the global
  stop is what holds the cap.
* The key-like test of the configuration is a heuristic.
* *Verified 2026-11-17* (`scaleapi/SWE-bench_Pro-os`, `README.md` and `v2/README.md`): the task layout above and the
  image names `ghcr.io/scaleapi/swe-bench_pro-v2:<instance_id>`. *Unverified:* where under `v2/` the task directories
  and `SHA256SUMS` are (the harness finds any directory with a `task.toml` up to two levels deep and reads
  `<upstreamDir>/SHA256SUMS`), the exact form of `SHA256SUMS`, and the form of `solution/` (the check needs a `*.patch`
  there and drops a task without one as `no-gold-patch`).
* That the miner's file classification (by path) matches your repositories' layouts.
* **The copy clone path (now the `agentPath` attribute) and the egress probe on real images.** *Verified 2026-11-19* in `scaleapi/SWE-bench_Pro-os` (NodeBB
  `04998908`): `run_script.sh` runs `cp install/package.json .`, `npm install --production=false`, `npm install lodash underscore
  async`, writes `config.json` in its working directory and runs `npx mocha`, and NodeBB's `.gitignore` ignores `node_modules/`,
  `config.json`, `/package.json` and `package-lock.json`. *Verified 2026-11-19* with npm 10.9.9 here: `npm install` in a directory
  whose `node_modules` is a link removes the link ("Removing non-directory") and installs afresh into a real directory.
  *Unverified:* that the copy makes the two NodeBB tasks (`04998908`, `05f22361`) keep on the owner's host, which NodeBB module
  made the six `test/user/emails.js` tests fail through the links, the time a copy adds per task image, and the probe in
  every task image (it needs `bash` with `/dev/tcp`; a missing one is `infra`, never a fail).
* **Verified 2026-11-17 for OpenCode 2.3.0:** the table "OpenCode V2" above. Of the plan's facts only those about 1.19.6 were
  verified before; those about 1.19.x are not carried over. **Unverified at 2.3.0:** the effect of `steps`, `small_model`,
  `autoupdate` and `share`; whether a subagent's background run ends a `run` that the time limit does not (it was not run);
  how an endpoint that answers `429` to every call ends a run (the harness stops it, so it does not matter here).
* **Unverified, even after the dry run:** the coder with no `mcp.json` and the dev settings (the plan's reading of
  `serve.rs`); the worktree's name under `/work/workspaces/<run>/<slot>`; the A2A methods `GetTask` and `CancelTask` and
  the `usage/v1` totals as the coder answers them (read from the repository's own scripts and docs); whether the coder
  makes model calls the script does not know (a title, say: the scripted model then answers in words); the gated test
  with a local OpenCode binary (`BENCH_TEST_OPENCODE_BIN`); ownership of files the containers write into the shared
  directories; the workflow.
* `shellcheck -s sh` is clean on `dry-run.sh` (*verified 2026-11-19*, `koalaman/shellcheck:stable`); it was not available
  where the slice was written, and the script had been read and checked with `sh -n` only.
* **Finding by finding of the review of slice 3, what the dry run did not prove:** that a tar made by `tar --format=posix`
  inside the coder image is what the parser reads; that the sandbox's socket under `/work/.gitbox` is made by
  `adam-git-sandbox` with a directory the harness makes (`mkdir -p` in its entrypoint); that a pusher with the work
  directory read-only can `git fetch` from a repository uid 10001 owns; that `docker ps -a --format json` has `Image` by
  digest for a container made from `name@sha256:...`, which the `no-task-container` check reads; that `docker kill
  --signal TERM` reaches OpenCode through the script's trap; that the stderr FIFO drain works in the task image's shell;
  the wording the coder uses for a failure with an external cause (`externalFailure` is a pattern, shown in the report).
