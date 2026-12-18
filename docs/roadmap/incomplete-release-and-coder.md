# Roadmap: incomplete, release and coder

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| The Homebrew path for `adam-agent` (#495) | `v0.25.0` passed the four builds, four install jobs and the tap proposal. The tap pull request is unchecked | a `brew install` from the tap on a clean machine |
| The release gate on newer tags | `v0.26.0`: Trivy found HIGH tar CVEs in the base image (#876 moved the pin). `v0.27.0`: a runner was lost, no archives (#887). `v0.28.0`, `v0.30.0`, `v0.30.1` and `v0.32.0` to `v0.38.0` passed; `v0.29.0`, `v0.31.0` and `v0.38.1` failed (`v0.38.1`: "build and smoke-test the release image"). `v0.39.0` to `v0.39.3` had no result on 2026-12-18 | a passing run on the next tag |
| The coder, chat to pull request (#102) | proven on a scripted model, a mock GitHub and a local git server; never on GitHub.com or a real model | a live run to a real pull request, and [the bench](../../bench/README.md) on a real model |
| Model client and credentials (#102) | proven on mocks; the nightly live test skips without secrets; device sign-in and the injector never met a real provider | the nightly job with secrets, and the human test of usage and reasoning on a real gateway |
| Run pods | chart objects run on kind; no run through a run pod on a real model | the same run on a real cluster |
| A run's signed requests (ADR 0068, 0086; #102) | turns and heads are signed. adam signs no model request (ADR 0104, 2026-12-03): the person's COSE envelope and binding go with each call | a real gateway checks the pair |
| The Helm chart (#127) | renders and goldens only; never applied with several workers; backups are opt-in and unproven (#972); `flock` on network volumes unverified | a rollout of several workers on a real cluster |
