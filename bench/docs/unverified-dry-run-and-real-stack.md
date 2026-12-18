# The bench: unverified, the dry run and the real stack

Part of [tests and what is unverified](tests-and-what-is-unverified.md).

* **What the dry run did not cover:**
  * a model key and a real endpoint (the scripted model is the only server the tests have seen);
  * a bookworm task image in a run (the probe's rule is tested on fakes; see [the probe](doctor-task-image-probe.md));
  * two slots at once with real task images;
  * `bench doctor --start` (the probe and the stack's `up` ran, not that command).

  These did run: the probe, the stack, the coder in the trixie self image, and both arms with the pinned OpenCode binary. So did the grading, the budget and kill/resume.
* **Pilot and run against a real stack.** `pilot`, `run` and `regrade` are tested on the fake container interface, the scripted model, a real meter and a real ledger (`schedule.test.mjs`, `runcli.test.mjs`). `realHarness` in `lib/run-cli.mjs` has run in the dry run. Nothing has run two slots at once on a real host runtime with real task images.
* **A real endpoint:** whether it honours `stream_options.include_usage`, reports cached and reasoning tokens as the OpenAI reference describes, and accepts `max_tokens`. The meter sets it when the agent sends no limit.
* **The meter's worst case** above every real call. If an endpoint reports more, the global stop holds the cap.
* The key-like test of the configuration is a heuristic.
