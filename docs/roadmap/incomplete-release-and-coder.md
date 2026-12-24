# Roadmap: incomplete, release and coder

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| The Homebrew path for `adam-agent` (#495) | `v0.25.0` passed the four builds, four install jobs and the tap proposal. The tap pull request is unchecked | a `brew install` from the tap on a clean machine |
| The release gate on newer tags | `v0.26.0`: Trivy found HIGH tar CVEs in the base image (#876 moved the pin). `v0.27.0`: a runner was lost, no archives (#887). `v0.29.0`: the macOS arm64 Homebrew install job was cancelled after 19 min, the rest passed. `v0.31.0`: the gate saw `coder.yml` fail on the flaky `real_rust_analyzer` test (rust-analyzer still indexing); the re-run passed after the gate gave up. `v0.38.1`: a connection reset pulling the pushed digest. `v0.39.2`: the `coder.yml` push job sat unscheduled for 65 min and was cancelled, so the gate failed. `v0.39.4`: the compose e2e of `coder.yml` failed, so the gate failed. `v0.32.0` to `v0.38.0`, `v0.39.0`, `v0.39.1`, `v0.39.3` and `v0.40.0` to `v0.43.2` passed (read 2026-12-24). The `real_rust_analyzer` flake is fixed (#1022, #1047) | done for the gate; signatures are still not verified |
| The coder, chat to pull request (#102) | proven on a scripted model, a mock GitHub and a local git server; never on GitHub.com or a real model | a live run to a real pull request, and [the bench](../../bench/README.md) on a real model |
| Model client and credentials (#102) | proven on mocks; the nightly live test skips without secrets; device sign-in and the injector never met a real provider | the nightly job with secrets, and the human test of usage and reasoning on a real gateway |
| Run pods | chart objects run on kind; no run through a run pod on a real model | the same run on a real cluster |
| A run's signed requests (ADR 0068, 0086; #102) | turns and heads are signed. adam signs no model request (ADR 0104, 2026-12-03): the person's COSE envelope and binding go with each call | a real gateway checks the pair |
| The Helm chart (#127) | renders and goldens only; never applied with several workers; opt-in barman-cloud backups are built, unproven (`database.backup`, #972; [how to](../how-to/back-up-the-coder-database.md)); `flock` on network volumes unverified | a rollout of several workers on a real cluster |
